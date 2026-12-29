//! Taking archives apart: zip, 7z, rar, tar, and single files packed with gzip,
//! bzip2, xz or zstd. What an archive says about itself is not to be trusted.

use pro_file_sync::{copy, names, time};
use std::cell::Cell;
use std::fs::{self, File};
use std::io::{self, BufReader, Cursor, ErrorKind, Read, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::error::{Code, Failure};
use crate::ops::{self, Control, Progress, free_name, rename_new};

/// Always left free on the disk, however large an archive turns out to be.
const RESERVE: u64 = 200 << 20;
/// Between two looks at the free space.
const LOOK: u64 = 64 << 20;
/// More memory than this no honest archive asks for.
const MEMORY_KB: u32 = 1 << 20;
const PROBLEMS: usize = 100;
static COUNTER: AtomicU64 = AtomicU64::new(0);

pub enum Stop {
    Cancelled,
    Failed(Failure),
}

type Step<T = ()> = Result<T, Stop>;

pub struct Unpacked {
    pub made: PathBuf,
    /// Single files that were left out.
    pub problems: Vec<Failure>,
}

/// Unpacks into `dir`. One thing at the top of the archive arrives as it is, several
/// get a folder with the name of the archive. Nothing that exists is replaced.
pub fn unpack(
    archive: &Path,
    dir: &Path,
    password: Option<&str>,
    control: &Control,
    report: &mut dyn FnMut(&Progress),
) -> Step<Unpacked> {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Everything lands here first, so a half archive never looks finished.
    let root = dir.join(format!(".pro-file-{}-{id}.part", std::process::id()));
    fs::create_dir(&root).map_err(|e| Stop::Failed(Failure::io(dir, &e)))?;
    let mut nest = Nest {
        archive,
        root: &root,
        control,
        report,
        progress: Progress::default(),
        read: None,
        reported: None,
        written: 0,
        problems: Vec::new(),
        links: Vec::new(),
    };
    // The readers of the formats are not ours, and a broken file can surprise them.
    let result = catch_unwind(AssertUnwindSafe(|| {
        nest.fill(password)?;
        nest.link();
        nest.settle(dir)
    }))
    .unwrap_or_else(|_| Err(broken(archive, "the archive is damaged")));
    let problems = std::mem::take(&mut nest.problems);
    if root.symlink_metadata().is_ok() {
        let _ = ops::remove(&root);
    }
    result.map(|made| Unpacked { made, problems })
}

fn failed(code: Code, path: &Path, detail: impl ToString) -> Stop {
    Stop::Failed(Failure::new(code, path, detail))
}

fn broken(path: &Path, detail: impl ToString) -> Stop {
    failed(Code::BadArchive, path, detail)
}

/// Endings that belong together, the longer ones first.
const ENDINGS: [&str; 22] = [
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".tbz", ".txz", ".tzst", ".tar",
    ".zip", ".jar", ".apk", ".cbz", ".rar", ".cbr", ".7z", ".cb7", ".gz", ".bz2", ".xz", ".zst",
];

/// `photos.tar.gz` and `photos.part1.rar` are both about `photos`.
fn stem(archive: &Path) -> String {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let lower = name.to_ascii_lowercase();
    let cut = |end: &&&str| lower.ends_with(**end) && lower.len() > end.len();
    let Some(end) = ENDINGS.iter().find(cut) else {
        return name.into_owned();
    };
    let rest = &name[..name.len() - end.len()];
    match rest.rsplit_once('.') {
        Some((stem, part)) if *end == ".rar" && !stem.is_empty() && part_number(part).is_some() => {
            stem.to_owned()
        }
        _ => rest.to_owned(),
    }
}

/// The digits of `part07`.
fn part_number(part: &str) -> Option<&str> {
    let digits = part.get(4..)?;
    let is_part = part.get(..4)?.eq_ignore_ascii_case("part");
    (is_part && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

/// An archive in several files is read from the first, whichever was chosen.
fn first_part(archive: &Path) -> PathBuf {
    let first = || {
        let name = archive.file_name()?.to_str()?;
        let (rest, end) = name.rsplit_once('.')?;
        let (stem, part) = rest.rsplit_once('.')?;
        let digits = part_number(part)?;
        let one = format!("{:0>width$}", 1, width = digits.len());
        let first = archive.with_file_name(format!("{stem}.{}{one}.{end}", &part[..4]));
        first.is_file().then_some(first)
    };
    first().unwrap_or_else(|| archive.into())
}

/// The path of an entry, made safe. `None` when it leads out of the folder.
fn inside(name: &Path) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in name.components() {
        match part {
            Component::Normal(part) if cfg!(windows) => path.push(names::encode(part)),
            Component::Normal(part) => path.push(part),
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some(path)
}

/// Whether a link in the folder of `at` stays inside, as far as its text says.
fn stays(at: &Path, target: &Path) -> bool {
    let mut depth = at.components().count() as i64 - 1;
    target.components().all(|part| {
        match part {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => depth -= 1,
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return false,
        }
        depth >= 0
    })
}

#[derive(Default, Clone, Copy)]
struct About {
    mode: Option<u32>,
    mtime_ns: Option<i64>,
}

/// A file that is being written, or only read past when it cannot be.
struct Out {
    file: Option<File>,
    path: PathBuf,
    about: About,
}

struct Nest<'a> {
    archive: &'a Path,
    root: &'a Path,
    control: &'a Control,
    report: &'a mut dyn FnMut(&Progress),
    progress: Progress,
    /// How far the archive itself was read, where nobody knows what it holds.
    read: Option<Rc<Cell<u64>>>,
    reported: Option<Instant>,
    written: u64,
    problems: Vec<Failure>,
    /// Made at the very end, so that no file is ever written through one.
    links: Vec<(PathBuf, PathBuf)>,
}

impl Nest<'_> {
    fn tell(&mut self) {
        if let Some(read) = &self.read {
            self.progress.bytes = read.get();
        }
        let recent = |t: Instant| t.elapsed() < Duration::from_millis(120);
        if !self.reported.is_some_and(recent) {
            self.reported = Some(Instant::now());
            (self.report)(&self.progress);
        }
    }

    fn check(&self) -> Step {
        self.control.check().map_err(|_| Stop::Cancelled)
    }

    fn problem(&mut self, code: Code, name: &Path, detail: impl ToString) {
        if self.problems.len() < PROBLEMS {
            self.problems.push(Failure::new(code, name, detail));
        }
    }

    /// The disk is the reason, so going on makes no sense; or only this file is.
    fn trouble(&mut self, path: &Path, error: &io::Error) -> Step {
        use ErrorKind::{PermissionDenied, QuotaExceeded, ReadOnlyFilesystem, StorageFull};
        let shown = path.strip_prefix(self.root).unwrap_or(path).to_path_buf();
        let failure = Failure::io(&shown, error);
        if matches!(
            error.kind(),
            StorageFull | QuotaExceeded | ReadOnlyFilesystem | PermissionDenied
        ) {
            return Err(Stop::Failed(failure));
        }
        self.problem(failure.code, &shown, failure.detail);
        Ok(())
    }

    fn room(&self, wanted: u64) -> Step {
        let free = fs4::available_space(self.root).unwrap_or(u64::MAX);
        if free < wanted.saturating_add(RESERVE) {
            return Err(failed(Code::NoSpace, self.root, "the disk is nearly full"));
        }
        Ok(())
    }

    fn folder(&mut self, name: &Path) -> Step {
        self.check()?;
        let Some(path) = inside(name) else {
            self.problem(Code::LeadsOut, name, "leads out of the folder");
            return Ok(());
        };
        let path = self.root.join(path);
        match fs::create_dir_all(&path) {
            Ok(()) => Ok(()),
            Err(e) => self.trouble(&path, &e),
        }
    }

    fn begin(&mut self, name: &Path, about: About) -> Step<Out> {
        self.check()?;
        self.progress.current = name
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.tell();
        let mut out = Out {
            file: None,
            path: PathBuf::new(),
            about,
        };
        let Some(path) = inside(name).filter(|p| !p.as_os_str().is_empty()) else {
            self.problem(Code::LeadsOut, name, "leads out of the folder");
            return Ok(out);
        };
        out.path = self.root.join(path);
        let made = out
            .path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                // Of two with one name the later counts, as in every other program.
                if out.path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    fs::remove_file(&out.path)?;
                }
                File::create_new(&out.path)
            });
        match made {
            Ok(file) => out.file = Some(file),
            Err(e) => self.trouble(&out.path, &e)?,
        }
        Ok(out)
    }

    fn write(&mut self, out: &mut Out, bytes: &[u8]) -> Step {
        self.check()?;
        if let Some(file) = &mut out.file {
            file.write_all(bytes)
                .map_err(|e| Stop::Failed(Failure::io(self.root, &e)))?;
            let before = self.written / LOOK;
            self.written += bytes.len() as u64;
            if self.written / LOOK != before {
                self.room(0)?;
            }
        }
        if self.read.is_none() {
            self.progress.bytes += bytes.len() as u64;
        }
        self.tell();
        Ok(())
    }

    fn end(&mut self, out: Out) {
        self.progress.files += 1;
        let Some(file) = out.file else { return };
        if let Some(ns) = out.about.mtime_ns {
            let _ = file.set_modified(time::from_ns(ns));
        }
        drop(file);
        // Without the bits that let a program run as somebody else.
        copy::set_mode(&out.path, out.about.mode.map(|m| (m & 0o777) | 0o600));
    }

    fn file(
        &mut self,
        name: &Path,
        about: About,
        from: &mut dyn Read,
        bad: &dyn Fn(io::Error) -> Stop,
    ) -> Step {
        let mut out = self.begin(name, about)?;
        let mut buffer = vec![0; 128 << 10];
        loop {
            match from.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => self.write(&mut out, &buffer[..n])?,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(bad(e)),
            }
        }
        self.end(out);
        Ok(())
    }

    /// Remembers a link for later.
    fn symlink(&mut self, name: &Path, target: PathBuf) {
        match inside(name).filter(|p| !p.as_os_str().is_empty()) {
            Some(at) if stays(&at, &target) => self.links.push((at, target)),
            _ => self.problem(Code::LeadsOut, name, "a link that leads out of the folder"),
        }
    }

    /// Another name for a file that came before.
    fn again(&mut self, name: &Path, first: &Path, about: About) -> Step {
        let source = inside(first).map(|p| self.root.join(p));
        let opened = source.filter(|p| p.is_file()).map(File::open);
        let Some(Ok(mut source)) = opened else {
            self.problem(Code::NotFound, name, "a link to a file that is not there");
            return Ok(());
        };
        let root = self.root;
        self.file(name, about, &mut source, &|e| {
            Stop::Failed(Failure::io(root, &e))
        })
    }

    fn link(&mut self) {
        for (at, target) in std::mem::take(&mut self.links) {
            let path = self.root.join(&at);
            let dir = path.parent().unwrap_or(self.root);
            let to_dir = dir.join(&target).is_dir();
            let made = fs::create_dir_all(dir)
                .and_then(|()| copy::make_link(target.as_os_str(), &path, to_dir));
            if let Err(e) = made {
                let failure = Failure::io(&at, &e);
                self.problem(failure.code, &at, failure.detail);
            }
        }
    }

    /// Gives the result its name.
    fn settle(&mut self, dir: &Path) -> Step<PathBuf> {
        let bad = |e: io::Error| Stop::Failed(Failure::io(dir, &e));
        let mut top = fs::read_dir(self.root).map_err(bad)?;
        let (one, more) = (top.next().transpose().map_err(bad)?, top.next().is_some());
        let (from, wanted) = match one {
            None => {
                let first = self.problems.drain(..).next();
                return Err(first.map_or_else(
                    || broken(self.archive, "there is nothing in it"),
                    Stop::Failed,
                ));
            }
            Some(one) if !more => (one.path(), dir.join(one.file_name())),
            Some(_) => (self.root.to_path_buf(), dir.join(stem(self.archive))),
        };
        loop {
            let to = free_name(&wanted);
            match rename_new(&from, &to) {
                Ok(()) => return Ok(to),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(bad(e)),
            }
        }
    }

    fn fill(&mut self, password: Option<&str>) -> Step {
        let path = first_part(self.archive);
        let bad = |e: io::Error| Stop::Failed(Failure::io(&path, &e));
        let mut file = copy::open_regular(&path).map_err(bad)?;
        let mut head = Vec::new();
        Read::by_ref(&mut file)
            .take(512)
            .read_to_end(&mut head)
            .map_err(bad)?;
        file.seek(SeekFrom::Start(0)).map_err(bad)?;
        let is = |magic: &[u8]| head.starts_with(magic);
        if is(b"PK\x03\x04") || is(b"PK\x05\x06") {
            self.zip(file, password)
        } else if is(b"7z\xBC\xAF\x27\x1C") {
            self.seven(file, password)
        } else if is(b"Rar!\x1A\x07") {
            drop(file);
            self.rar(&path, password)
        } else {
            self.progress.total_bytes = file.metadata().map_or(0, |m| m.len());
            let read = Rc::new(Cell::new(0));
            self.read = Some(read.clone());
            let file = BufReader::with_capacity(128 << 10, Counted(file, read));
            let packed: Box<dyn Read> = if is(b"\x1F\x8B") {
                Box::new(flate2::bufread::MultiGzDecoder::new(file))
            } else if is(b"BZh") {
                Box::new(bzip2::bufread::MultiBzDecoder::new(file))
            } else if is(b"\xFD7zXZ\0") {
                Box::new(lzma_rust2::XzReader::new_mem_limit(file, true, MEMORY_KB))
            } else if is(b"\x28\xB5\x2F\xFD") {
                Box::new(Zstd::new(file))
            } else if is_tar(&head) {
                return self.tar(Box::new(file));
            } else {
                return Err(failed(Code::UnknownArchive, &path, "an unknown format"));
            };
            self.stream(packed)
        }
    }

    /// A packed file, which often is a tar with all the rest.
    fn stream(&mut self, mut packed: Box<dyn Read>) -> Step {
        let archive = self.archive;
        let bad = |e: io::Error| broken(archive, e);
        let mut head = Vec::new();
        packed
            .by_ref()
            .take(512)
            .read_to_end(&mut head)
            .map_err(bad)?;
        let tar = is_tar(&head);
        let mut whole = Cursor::new(head).chain(packed);
        if tar {
            return self.tar(Box::new(whole));
        }
        let meta = archive.metadata().ok();
        let about = About {
            mode: None,
            mtime_ns: meta.as_ref().map(copy::mtime_ns),
        };
        self.file(Path::new(&stem(archive)), about, &mut whole, &bad)
    }

    fn tar(&mut self, from: Box<dyn Read + '_>) -> Step {
        use tar::EntryType;
        let archive = self.archive;
        let bad = |e: io::Error| broken(archive, e);
        let mut tar = tar::Archive::new(from);
        for entry in tar.entries().map_err(bad)? {
            let mut entry = entry.map_err(bad)?;
            let name = entry.path().map_err(bad)?.into_owned();
            let header = entry.header();
            let about = About {
                mode: header.mode().ok(),
                mtime_ns: header.mtime().ok().and_then(seconds),
            };
            let target = |entry: &tar::Entry<_>| {
                let name = entry.link_name().ok().flatten();
                name.map(|n| n.into_owned()).unwrap_or_default()
            };
            match header.entry_type() {
                EntryType::Directory => self.folder(&name)?,
                EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                    self.file(&name, about, &mut entry, &bad)?;
                }
                EntryType::Symlink => {
                    let target = target(&entry);
                    self.symlink(&name, target);
                }
                EntryType::Link => {
                    let target = target(&entry);
                    self.again(&name, &target, about)?;
                }
                // Notes for the program that unpacks, for example from Git.
                EntryType::XGlobalHeader => {}
                _ => self.problem(Code::Special, &name, "not a regular file"),
            }
        }
        // The sum over a packed file stands after the end of the tar.
        let mut rest = tar.into_inner();
        let mut buffer = vec![0; 64 << 10];
        while rest.read(&mut buffer).map_err(bad)? > 0 {
            self.check()?;
        }
        Ok(())
    }

    fn zip(&mut self, file: File, password: Option<&str>) -> Step {
        use zip::result::ZipError;
        let archive = self.archive;
        let bad = |e: ZipError| match e {
            ZipError::InvalidPassword => failed(Code::WrongPassword, archive, e),
            ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => {
                failed(Code::Locked, archive, e)
            }
            ZipError::UnsupportedArchive(_) | ZipError::CompressionMethodNotSupported(_) => {
                failed(Code::UnknownArchive, archive, e)
            }
            _ => broken(archive, e),
        };
        let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(bad)?;
        self.progress.total_files = zip.len() as u64;
        for i in 0..zip.len() {
            let entry = zip.by_index_raw(i).map_err(bad)?;
            self.progress.total_bytes = self.progress.total_bytes.saturating_add(entry.size());
        }
        self.room(self.progress.total_bytes)?;
        for i in 0..zip.len() {
            let mut entry = match password {
                Some(password) => zip.by_index_decrypt(i, password.as_bytes()),
                None => zip.by_index(i),
            }
            .map_err(bad)?;
            // Old programs wrote names in the letters of their own system.
            let name = match std::str::from_utf8(entry.name_raw()) {
                Ok(name) => name.to_owned(),
                Err(_) => entry.name().map_err(bad)?.into_owned(),
            };
            let name = name.replace('\\', "/");
            // Notes of macOS, worth nothing elsewhere.
            if name.starts_with("__MACOSX/") {
                continue;
            }
            let path = Path::new(&name);
            if name.ends_with('/') || entry.is_dir() {
                self.folder(path)?;
                continue;
            }
            let locked = entry.encrypted();
            let bad = |e: io::Error| match locked {
                // One wrong password in 256 looks right at first.
                true => failed(Code::WrongPassword, archive, e),
                false => broken(archive, e),
            };
            if entry.is_symlink() {
                let target = text(&mut entry).map_err(bad)?;
                self.symlink(path, target.into());
                continue;
            }
            let about = About {
                mode: entry.unix_mode().filter(|m| m & 0o777 != 0),
                mtime_ns: zip_time(&entry),
            };
            self.file(path, about, &mut entry, &bad)?;
        }
        Ok(())
    }

    fn seven(&mut self, file: File, password: Option<&str>) -> Step {
        use sevenz_rust2::{ArchiveReader, Error, Password};
        let archive = self.archive;
        let given = password.is_some();
        let bad = |e: Error, locked: bool| match e {
            Error::PasswordRequired => failed(Code::Locked, archive, e),
            Error::MaybeBadPassword(_) if !given => failed(Code::Locked, archive, e),
            Error::UnsupportedCompressionMethod(_)
            | Error::Unsupported(_)
            | Error::ExternalUnsupported
            | Error::MaxMemLimited { .. } => failed(Code::UnknownArchive, archive, e),
            _ if locked && given => failed(Code::WrongPassword, archive, e),
            _ if locked => failed(Code::Locked, archive, e),
            _ => broken(archive, e),
        };
        let key = password.map_or_else(Password::empty, Password::from);
        let mut seven =
            ArchiveReader::new_with_memory_limit(BufReader::new(file), key, MEMORY_KB as usize)
                // With a password given, what cannot be read is most likely the wrong one.
                .map_err(|e| bad(e, given))?;
        // The computer has other things to do as well.
        seven.set_thread_count(1);
        let files = &seven.archive().files;
        self.progress.total_files = files.len() as u64;
        self.progress.total_bytes = files.iter().fold(0, |sum, f| sum.saturating_add(f.size));
        let locked = (0..files.len()).any(|i| seven.archive().is_file_encrypted(i));
        if locked && !given {
            return Err(failed(Code::Locked, archive, "a password is needed"));
        }
        self.room(self.progress.total_bytes)?;
        let mut stop = None;
        let result = seven.for_each_entries(|entry, from| {
            let result = self.seven_entry(entry, from, &|e| bad(Error::from(e), locked));
            Ok(match result {
                Ok(()) => true,
                Err(reason) => {
                    stop = Some(reason);
                    false
                }
            })
        });
        match stop {
            Some(stop) => Err(stop),
            None => result.map_err(|e| bad(e, locked)),
        }
    }

    fn seven_entry(
        &mut self,
        entry: &sevenz_rust2::ArchiveEntry,
        from: &mut dyn Read,
        bad: &dyn Fn(io::Error) -> Stop,
    ) -> Step {
        // Tells an older copy of the same archive to delete a file.
        if entry.is_anti_item {
            return Ok(());
        }
        let name = entry.name.replace('\\', "/");
        let path = Path::new(&name);
        if entry.is_directory {
            return self.folder(path);
        }
        // Programs on Unix keep the mode in the upper half.
        let mode =
            (entry.windows_attributes & 0x8000 != 0).then_some(entry.windows_attributes >> 16);
        if mode.is_some_and(is_link) {
            let target = text(from).map_err(bad)?;
            self.symlink(path, target.into());
            return Ok(());
        }
        let time = std::time::SystemTime::from(entry.last_modified_date);
        let about = About {
            mode,
            mtime_ns: entry.has_last_modified_date.then(|| time::to_ns(time)),
        };
        self.file(path, about, from, bad)
    }

    fn rar(&mut self, path: &Path, password: Option<&str>) -> Step {
        let _turn = rar::turn();
        // First only the list: it tells the size, and whether a password is needed.
        let mut list = rar::Rar::open(path, password, false).map_err(|e| self.rar_bad(e, false))?;
        let mut locked = false;
        while let Some(entry) = list
            .next()
            .map_err(|e| self.rar_bad(e, password.is_some()))?
        {
            locked |= entry.encrypted;
            self.progress.total_files += 1;
            self.progress.total_bytes = self.progress.total_bytes.saturating_add(entry.size);
            list.skip().map_err(|e| self.rar_bad(e, false))?;
        }
        drop(list);
        if locked && password.is_none() {
            return Err(failed(Code::Locked, self.archive, "a password is needed"));
        }
        self.room(self.progress.total_bytes)?;

        let mut rar = rar::Rar::open(path, password, true).map_err(|e| self.rar_bad(e, false))?;
        while let Some(entry) = rar
            .next()
            .map_err(|e| self.rar_bad(e, password.is_some()))?
        {
            let name = Path::new(&entry.name);
            if entry.folder {
                self.folder(name)?;
                rar.skip().map_err(|e| self.rar_bad(e, false))?;
                continue;
            }
            let about = About {
                mode: entry.mode,
                mtime_ns: entry.mtime_ns,
            };
            match entry.link {
                rar::Link::None if !entry.mode.is_some_and(is_link) => {
                    let mut out = self.begin(name, about)?;
                    let mut stop = None;
                    let read = rar.read(&mut |bytes| {
                        self.write(&mut out, bytes)
                            .map_err(|e| stop = Some(e))
                            .is_ok()
                    });
                    if let Some(stop) = stop {
                        return Err(stop);
                    }
                    read.map_err(|e| self.rar_bad(e, entry.encrypted))?;
                    self.end(out);
                }
                rar::Link::None => {
                    let mut target = Vec::new();
                    rar.read(&mut |bytes| {
                        target.extend_from_slice(bytes);
                        target.len() <= 4096
                    })
                    .map_err(|e| self.rar_bad(e, entry.encrypted))?;
                    let target = String::from_utf8_lossy(&target).into_owned();
                    self.symlink(name, target.into());
                }
                rar::Link::Symbolic(target) => {
                    self.symlink(name, target.into());
                    rar.skip().map_err(|e| self.rar_bad(e, false))?;
                }
                rar::Link::Same(first) => {
                    self.again(name, Path::new(&first), about)?;
                    rar.skip().map_err(|e| self.rar_bad(e, false))?;
                }
                rar::Link::Other => {
                    self.problem(Code::Special, name, "not a regular file");
                    rar.skip().map_err(|e| self.rar_bad(e, false))?;
                }
            }
        }
        Ok(())
    }

    fn rar_bad(&self, error: rar::Bad, locked: bool) -> Stop {
        use rar::Bad;
        let code = match error {
            Bad::NeedsPassword => Code::Locked,
            Bad::WrongPassword => Code::WrongPassword,
            Bad::Damaged if locked => Code::WrongPassword,
            Bad::Damaged | Bad::Other(_) => Code::BadArchive,
            Bad::PartMissing => Code::PartMissing,
            Bad::Unknown => Code::UnknownArchive,
        };
        failed(code, self.archive, format!("{error:?}"))
    }
}

const fn is_link(mode: u32) -> bool {
    mode & 0o170_000 == 0o120_000
}

fn seconds(seconds: u64) -> Option<i64> {
    i64::try_from(seconds).ok()?.checked_mul(1_000_000_000)
}

/// Where a link leads to. That is never long.
fn text(from: &mut (impl Read + ?Sized)) -> io::Result<String> {
    let mut bytes = Vec::new();
    from.take(4096).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn is_tar(head: &[u8]) -> bool {
    if head.len() < 512 {
        return false;
    }
    // The sum over the first block, with the field of the sum itself as spaces. Very
    // old ones have no other sign.
    let field = String::from_utf8_lossy(&head[148..156]).into_owned();
    let field = field.trim_matches(|c: char| c == ' ' || c == '\0');
    let sum: u32 = (0..512)
        .map(|i| match i {
            148..156 => 32,
            _ => u32::from(head[i]),
        })
        .sum();
    head[0] != 0 && u32::from_str_radix(field, 8).is_ok_and(|said| said == sum)
}

/// The time in a zip counts from the clock on the wall. Most also have a better one.
fn zip_time<R: Read>(entry: &zip::read::ZipFile<'_, R>) -> Option<i64> {
    let extra = entry.extra_data().unwrap_or_default();
    let mut rest = &extra[..];
    while let [a, b, c, d, more @ ..] = rest {
        let (id, length) = (u16::from_le_bytes([*a, *b]), u16::from_le_bytes([*c, *d]));
        let field = more.get(..length.into())?;
        if id == 0x5455 && field.len() >= 5 && field[0] & 1 == 1 {
            let time = i32::from_le_bytes([field[1], field[2], field[3], field[4]]);
            return Some(i64::from(time) * 1_000_000_000);
        }
        rest = &more[length.into()..];
    }
    wall_clock(entry.last_modified()?)
}

#[cfg(unix)]
fn wall_clock(time: zip::DateTime) -> Option<i64> {
    // SAFETY: a `tm` of zeros is valid, and `mktime` only reads and corrects it.
    let seconds = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = i32::from(time.year()) - 1900;
        tm.tm_mon = i32::from(time.month()) - 1;
        tm.tm_mday = time.day().into();
        tm.tm_hour = time.hour().into();
        tm.tm_min = time.minute().into();
        tm.tm_sec = time.second().into();
        tm.tm_isdst = -1;
        libc::mktime(&raw mut tm)
    };
    (seconds != -1).then(|| seconds * 1_000_000_000)
}

#[cfg(not(unix))]
fn wall_clock(_: zip::DateTime) -> Option<i64> {
    None
}

struct Counted(File, Rc<Cell<u64>>);

impl Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buffer)?;
        self.1.set(self.1.get() + n as u64);
        Ok(n)
    }
}

type Source = BufReader<Counted>;
type Frame = ruzstd::decoding::StreamingDecoder<Source, ruzstd::decoding::FrameDecoder>;

/// One after the other, as `zstd` with several threads writes them.
enum Zstd {
    Between(Source),
    Inside(Box<Frame>),
    Over,
}

impl Zstd {
    const fn new(source: Source) -> Self {
        Self::Between(source)
    }
}

impl Read for Zstd {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        use io::BufRead;
        loop {
            match std::mem::replace(self, Self::Over) {
                Self::Over => return Ok(0),
                Self::Between(mut source) => {
                    if source.fill_buf()?.is_empty() {
                        return Ok(0);
                    }
                    let mut magic = [0; 4];
                    source.read_exact(&mut magic)?;
                    // Frames with notes of other programs.
                    if magic[0] & 0xF0 == 0x50 && magic[1..] == [0x2A, 0x4D, 0x18] {
                        source.read_exact(&mut magic)?;
                        let length = u32::from_le_bytes(magic).into();
                        io::copy(&mut source.by_ref().take(length), &mut io::sink())?;
                        *self = Self::Between(source);
                        continue;
                    }
                    // Only four bytes back, always still in the buffer or read again.
                    source.seek_relative(-4)?;
                    let frame = Frame::new(source).map_err(io::Error::other)?;
                    *self = Self::Inside(Box::new(frame));
                }
                Self::Inside(mut frame) => {
                    let n = frame.read(buffer)?;
                    if n > 0 || buffer.is_empty() {
                        *self = Self::Inside(frame);
                        return Ok(n);
                    }
                    *self = Self::Between(frame.into_inner());
                }
            }
        }
    }
}

impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = self.0.seek(to)?;
        self.1.set(at);
        Ok(at)
    }
}

/// The makers of RAR let others read it only with their own code, which is C++.
mod rar {
    use super::time;
    use std::ffi::{c_int, c_uint};
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard, PoisonError};
    use unrar_sys as raw;

    #[derive(Debug)]
    pub enum Bad {
        NeedsPassword,
        WrongPassword,
        PartMissing,
        Damaged,
        Unknown,
        Other(#[allow(dead_code)] c_int),
    }

    pub enum Link {
        None,
        Symbolic(String),
        /// The same contents as a file before.
        Same(String),
        Other,
    }

    pub struct Entry {
        pub name: String,
        pub folder: bool,
        pub encrypted: bool,
        pub size: u64,
        pub mode: Option<u32>,
        pub mtime_ns: Option<i64>,
        pub link: Link,
    }

    /// The library keeps some of its state in one place for all archives.
    pub fn turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(windows)]
    fn wide(text: &str) -> Vec<raw::WCHAR> {
        text.encode_utf16().chain([0]).collect()
    }

    #[cfg(not(windows))]
    fn wide(text: &str) -> Vec<raw::WCHAR> {
        text.chars().map(|c| c as raw::WCHAR).chain([0]).collect()
    }

    fn narrow(text: &[raw::WCHAR]) -> String {
        let text = text.split(|c| *c == 0).next().unwrap_or_default();
        #[cfg(windows)]
        return String::from_utf16_lossy(text);
        #[cfg(not(windows))]
        text.iter()
            .map(|c| char::from_u32(*c as u32).unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }

    /// Gets the contents in pieces, and says whether it wants more.
    type Take<'a> = dyn FnMut(&[u8]) -> bool + 'a;

    struct Talk<'a, 'b, 'c> {
        password: &'a [raw::WCHAR],
        take: Option<&'b mut Take<'c>>,
    }

    pub struct Rar {
        handle: *const raw::Handle,
        password: Vec<raw::WCHAR>,
    }

    impl Drop for Rar {
        fn drop(&mut self) {
            // SAFETY: the handle came from the library and is closed only here.
            unsafe { raw::RARCloseArchive(self.handle) };
        }
    }

    const STOP: c_int = -1;

    extern "C" fn answer(
        what: raw::UINT,
        talk: raw::LPARAM,
        first: raw::LPARAM,
        second: raw::LPARAM,
    ) -> c_int {
        // SAFETY: `talk` is what `with` gave, which waits until the library is done.
        let talk = unsafe { &mut *(talk as *mut Talk) };
        match what as c_uint {
            // A part that is not where it belongs: nobody is there to look for it.
            raw::UCM_CHANGEVOLUME | raw::UCM_CHANGEVOLUMEW if second == raw::RAR_VOL_ASK => STOP,
            raw::UCM_NEEDPASSWORDW if talk.password.len() > 1 => {
                let room = usize::try_from(second).unwrap_or(0);
                if talk.password.len() > room {
                    return STOP;
                }
                // SAFETY: the library gives a buffer with room for so many letters.
                unsafe {
                    let to = first as *mut raw::WCHAR;
                    std::ptr::copy_nonoverlapping(talk.password.as_ptr(), to, talk.password.len());
                }
                1
            }
            raw::UCM_NEEDPASSWORD | raw::UCM_NEEDPASSWORDW => STOP,
            raw::UCM_PROCESSDATA => {
                let length = usize::try_from(second).unwrap_or(0);
                if length == 0 {
                    return 1;
                }
                // SAFETY: the library gives this many bytes, valid during the call.
                let bytes = unsafe { std::slice::from_raw_parts(first as *const u8, length) };
                let go_on = talk.take.as_mut().is_none_or(|take| take(bytes));
                if go_on { 1 } else { STOP }
            }
            _ => 0,
        }
    }

    const fn check(code: c_int) -> Result<(), Bad> {
        Err(match code {
            raw::ERAR_SUCCESS => return Ok(()),
            raw::ERAR_MISSING_PASSWORD => Bad::NeedsPassword,
            raw::ERAR_BAD_PASSWORD => Bad::WrongPassword,
            raw::ERAR_BAD_DATA | raw::ERAR_BAD_ARCHIVE | raw::ERAR_EREAD => Bad::Damaged,
            raw::ERAR_EOPEN => Bad::PartMissing,
            raw::ERAR_UNKNOWN_FORMAT => Bad::Unknown,
            code => Bad::Other(code),
        })
    }

    impl Rar {
        /// `contents`: also to read the files, not only the list of them.
        pub fn open(path: &Path, password: Option<&str>, contents: bool) -> Result<Self, Bad> {
            let mode = if contents {
                raw::RAR_OM_EXTRACT
            } else {
                raw::RAR_OM_LIST
            };
            let password = password.map(wide).unwrap_or_default();
            #[cfg(target_os = "linux")]
            let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
                .map_err(|_| Bad::Unknown)?;
            #[cfg(not(target_os = "linux"))]
            let name = wide(&path.to_string_lossy());
            let mut talk = Talk {
                password: &password,
                take: None,
            };
            let mut data = raw::OpenArchiveDataEx::new(name.as_ptr(), mode);
            data.callback = Some(answer);
            data.user_data = &raw mut talk as raw::LPARAM;
            // SAFETY: name, data and talk outlive the call. The library fills in `data`.
            let handle = unsafe { raw::RAROpenArchiveEx(&raw mut data) };
            let result = check(data.open_result as c_int);
            if handle.is_null() {
                return Err(result.err().unwrap_or(Bad::Unknown));
            }
            let rar = Self { handle, password };
            result.map(|()| rar)
        }

        fn with(
            &self,
            take: Option<&mut Take>,
            run: impl FnOnce(*const raw::Handle) -> c_int,
        ) -> c_int {
            let mut talk = Talk {
                password: &self.password,
                take,
            };
            // SAFETY: `talk` lives until `run` is over, and every call sets a new one.
            unsafe {
                raw::RARSetCallback(self.handle, Some(answer), &raw mut talk as raw::LPARAM);
            }
            let code = run(self.handle);
            // SAFETY: takes back the address, which is about to be invalid.
            unsafe { raw::RARSetCallback(self.handle, None, 0) };
            code
        }

        pub fn next(&mut self) -> Result<Option<Entry>, Bad> {
            const HOST_UNIX: c_uint = 3;
            let mut target = vec![0 as raw::WCHAR; 2048];
            let mut head = Box::<raw::HeaderDataEx>::default();
            head.redir_name = target.as_mut_ptr();
            head.redir_name_size = target.len() as c_uint;
            // SAFETY: header and buffer are valid and outlive the call.
            let code = self.with(None, |handle| unsafe {
                raw::RARReadHeaderEx(handle, &raw mut *head)
            });
            if code == raw::ERAR_END_ARCHIVE {
                return Ok(None);
            }
            check(code)?;
            let join = |high: c_uint, low: c_uint| u64::from(high) << 32 | u64::from(low);
            // In steps of 100 ns since 1601.
            let since = join(head.mtime_high, head.mtime_low);
            let mtime_ns = (since > 0).then(|| {
                let ns = (i128::from(since) - 116_444_736_000_000_000) * 100;
                i64::try_from(ns).unwrap_or(0)
            });
            let target = narrow(&target).replace('\\', "/");
            Ok(Some(Entry {
                name: narrow(&head.filename_w).replace('\\', "/"),
                folder: head.flags & raw::RHDF_DIRECTORY != 0,
                encrypted: head.flags & raw::RHDF_ENCRYPTED != 0,
                size: join(head.unp_size_high, head.unp_size),
                mode: (head.host_os == HOST_UNIX).then_some(head.file_attr),
                mtime_ns: mtime_ns.filter(|ns| time::from_ns(*ns) > std::time::UNIX_EPOCH),
                link: match head.redir_type {
                    0 => Link::None,
                    1 | 2 => Link::Symbolic(target),
                    4 | 5 => Link::Same(target),
                    _ => Link::Other,
                },
            }))
        }

        fn process(&mut self, operation: c_int, take: Option<&mut Take>) -> Result<(), Bad> {
            let none = std::ptr::null();
            // SAFETY: the handle is open, and without names nothing is written.
            check(self.with(take, |handle| unsafe {
                raw::RARProcessFileW(handle, operation, none, none)
            }))
        }

        pub fn skip(&mut self) -> Result<(), Bad> {
            self.process(raw::RAR_SKIP, None)
        }

        /// Hands out the contents of the entry in pieces, and compares their sum.
        pub fn read(&mut self, take: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), Bad> {
            self.process(raw::RAR_TEST, Some(take))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Lab {
        dir: tempfile::TempDir,
    }

    type Tree = BTreeMap<String, String>;

    impl Lab {
        fn new() -> Self {
            let dir = tempfile::Builder::new()
                .prefix("بسته [1] ")
                .tempdir()
                .unwrap();
            fs::create_dir(dir.path().join("out")).unwrap();
            Self { dir }
        }

        fn put(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.dir.path().join(name);
            fs::write(&path, bytes).unwrap();
            path
        }

        fn out(&self) -> PathBuf {
            self.dir.path().join("out")
        }

        fn unpack(&self, archive: &Path, password: Option<&str>) -> Result<Unpacked, Code> {
            let done = unpack(
                archive,
                &self.out(),
                password,
                &Control::default(),
                &mut |_| (),
            );
            done.map_err(|stop| match stop {
                Stop::Cancelled => Code::Cancelled,
                Stop::Failed(failure) => failure.code,
            })
        }

        /// Everything in the folder for results, so nothing half done can hide.
        fn tree(&self) -> Tree {
            fn walk(dir: &Path, root: &Path, all: &mut Tree) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    let rel = path.strip_prefix(root).unwrap();
                    let name = rel.to_string_lossy().replace('\\', "/");
                    let meta = path.symlink_metadata().unwrap();
                    if meta.is_dir() {
                        all.insert(format!("{name}/"), String::new());
                        walk(&path, root, all);
                    } else if meta.is_symlink() {
                        let to = fs::read_link(&path).unwrap();
                        all.insert(name, format!("-> {}", to.display()));
                    } else {
                        all.insert(name, fs::read_to_string(&path).unwrap());
                    }
                }
            }
            let mut all = Tree::new();
            walk(&self.out(), &self.out(), &mut all);
            all
        }
    }

    fn tree(of: &[(&str, &str)]) -> Tree {
        of.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    fn zipped(files: &[(&str, &str)], password: Option<&str>) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in files {
            let options = zip::write::SimpleFileOptions::default();
            let options = match password {
                Some(p) => options.with_aes_encryption(zip::AesMode::Aes256, p),
                None => options,
            };
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// Names go in as they are: the usual ways refuse the bad ones.
    fn tarred(entries: &[(&str, tar::EntryType, &str)]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (name, kind, text) in entries {
            let mut head = tar::Header::new_gnu();
            head.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            head.set_entry_type(*kind);
            head.set_mode(0o4755);
            head.set_mtime(1_000_000_000);
            let is_file = *kind == tar::EntryType::Regular;
            if !is_file {
                head.as_mut_bytes()[157..157 + text.len()].copy_from_slice(text.as_bytes());
            }
            head.set_size(if is_file { text.len() as u64 } else { 0 });
            head.set_cksum();
            let body = if is_file { text.as_bytes() } else { &[] };
            tar.append(&head, body).unwrap();
        }
        tar.into_inner().unwrap()
    }

    const FILE: tar::EntryType = tar::EntryType::Regular;

    #[test]
    fn several_things_get_a_folder_and_one_stays_alone() {
        let lab = Lab::new();
        let two = lab.put(
            "عکس‌ها.zip",
            &zipped(&[("یک.txt", "1"), ("b/c.txt", "2")], None),
        );
        let one = lab.put(
            "one.zip",
            &zipped(&[("app/a", "3"), ("__MACOSX/app/._a", "x")], None),
        );
        assert_eq!(
            lab.unpack(&two, None).unwrap().made,
            lab.out().join("عکس‌ها")
        );
        assert_eq!(lab.unpack(&one, None).unwrap().made, lab.out().join("app"));
        // Again: what is there already stays as it is.
        fs::write(lab.out().join("app/a"), "mine").unwrap();
        assert_eq!(
            lab.unpack(&one, None).unwrap().made,
            lab.out().join("app (2)")
        );
        let want = [
            ("app (2)/", ""),
            ("app (2)/a", "3"),
            ("app/", ""),
            ("app/a", "mine"),
            ("عکس‌ها/", ""),
            ("عکس‌ها/b/", ""),
            ("عکس‌ها/b/c.txt", "2"),
            ("عکس‌ها/یک.txt", "1"),
        ];
        assert_eq!(lab.tree(), tree(&want));
    }

    #[test]
    fn every_way_to_pack_a_tar() {
        let tar = tarred(&[("d/a.txt", FILE, "سلام"), ("d/b.txt", FILE, "2")]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        bz.write_all(&tar).unwrap();
        let mut xz =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::default()).unwrap();
        xz.write_all(&tar).unwrap();
        let level = ruzstd::encoding::CompressionLevel::Fastest;
        // Two frames in one file, with a note between them.
        let (a, b) = tar.split_at(700);
        let mut zst = ruzstd::encoding::compress_to_vec(a, level);
        zst.extend(b"\x50\x2A\x4D\x18\x03\0\0\0abc");
        zst.extend(ruzstd::encoding::compress_to_vec(b, level));
        for (name, bytes) in [
            ("a.tar", tar),
            ("a.tar.gz", gz.finish().unwrap()),
            ("a.tbz2", bz.finish().unwrap()),
            ("a.tar.xz", xz.finish().unwrap()),
            ("a.tar.zst", zst),
        ] {
            let lab = Lab::new();
            let archive = lab.put(name, &bytes);
            let done = lab.unpack(&archive, None);
            assert!(done.is_ok_and(|d| d.problems.is_empty()), "{name}");
            let want = [("d/", ""), ("d/a.txt", "سلام"), ("d/b.txt", "2")];
            assert_eq!(lab.tree(), tree(&want), "{name}");
            let meta = lab.out().join("d/a.txt").metadata().unwrap();
            assert_eq!(copy::mtime_ns(&meta), 1_000_000_000_000_000_000, "{name}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                // It may run, but never as somebody else.
                assert_eq!(meta.mode() & 0o7777, 0o755, "{name}");
            }
        }
    }

    #[test]
    fn a_single_packed_file() {
        let lab = Lab::new();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(b"log").unwrap();
        let archive = lab.put("server.log.gz", &gz.finish().unwrap());
        lab.unpack(&archive, None).unwrap();
        assert_eq!(lab.tree(), tree(&[("server.log", "log")]));
    }

    #[test]
    fn nothing_gets_out_of_the_folder() {
        let lab = Lab::new();
        let archive = lab.put(
            "evil.tar",
            &tarred(&[
                ("good.txt", FILE, "1"),
                ("../up.txt", FILE, "bad"),
                ("a/../../up.txt", FILE, "bad"),
                ("/absolute.txt", FILE, "2"),
                ("way", tar::EntryType::Symlink, "../.."),
                ("way/up.txt", FILE, "3"),
                ("root", tar::EntryType::Symlink, "/etc"),
                ("copy", tar::EntryType::Link, "../../secret"),
                ("pipe", tar::EntryType::Fifo, ""),
            ]),
        );
        lab.put("secret", b"secret");
        let done = lab.unpack(&archive, None).unwrap();
        let codes: Vec<_> = done.problems.iter().map(|p| p.code).collect();
        assert_eq!(codes.iter().filter(|c| **c == Code::LeadsOut).count(), 4);
        assert_eq!(codes.len(), 6, "{codes:?}");
        let want = [
            ("evil/", ""),
            ("evil/absolute.txt", "2"),
            ("evil/good.txt", "1"),
            ("evil/way/", ""),
            ("evil/way/up.txt", "3"),
        ];
        assert_eq!(lab.tree(), tree(&want));
        assert!(!lab.dir.path().join("up.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_inside_are_kept() {
        let lab = Lab::new();
        let archive = lab.put(
            "links.tar",
            &tarred(&[
                ("d/lib.so", tar::EntryType::Symlink, "../v/lib.so.1"),
                ("v/lib.so.1", FILE, "code"),
                ("v/same", tar::EntryType::Link, "v/lib.so.1"),
            ]),
        );
        assert!(lab.unpack(&archive, None).unwrap().problems.is_empty());
        let want = [
            ("links/", ""),
            ("links/d/", ""),
            ("links/d/lib.so", "-> ../v/lib.so.1"),
            ("links/v/", ""),
            ("links/v/lib.so.1", "code"),
            ("links/v/same", "code"),
        ];
        assert_eq!(lab.tree(), tree(&want));
    }

    fn sevened(password: Option<&str>) -> Vec<u8> {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter, encoder_options::AesEncoderOptions};
        let mut seven = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
        if let Some(password) = password {
            seven.set_content_methods(vec![
                AesEncoderOptions::new(password.into()).into(),
                sevenz_rust2::EncoderMethod::LZMA2.into(),
            ]);
        }
        for (name, text) in [("پوشه/a.txt", "7"), ("پوشه/b.txt", "8")] {
            let entry = ArchiveEntry::new_file(name);
            seven
                .push_archive_entry(entry, Some(text.as_bytes()))
                .unwrap();
        }
        seven.finish().unwrap().into_inner()
    }

    #[test]
    fn passwords() {
        let shared = |name: &str| {
            fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/archives")
                    .join(name),
            )
            .unwrap()
        };
        let zip = zipped(&[("z.txt", "zip")], Some("رمز"));
        for (name, bytes, password) in [
            ("a.zip", zip, "رمز"),
            ("a.7z", sevened(Some("رمز")), "رمز"),
            ("a.rar", shared("locked.rar"), "unrar"),
            ("b.rar", shared("locked-list.rar"), "password"),
        ] {
            let lab = Lab::new();
            let archive = lab.put(name, &bytes);
            assert_eq!(
                lab.unpack(&archive, None).err(),
                Some(Code::Locked),
                "{name}"
            );
            let wrong = lab.unpack(&archive, Some("no")).err();
            assert_eq!(wrong, Some(Code::WrongPassword), "{name}");
            assert!(lab.tree().is_empty(), "{name}: something was left behind");
            let done = lab.unpack(&archive, Some(password));
            assert!(done.is_ok(), "{name}: {:?}", done.err());
            assert!(!lab.tree().is_empty(), "{name}");
        }
    }

    #[test]
    fn seven_and_rar() {
        let lab = Lab::new();
        let seven = lab.put("a.7z", &sevened(None));
        lab.unpack(&seven, None).unwrap();
        let rar = include_bytes!("../tests/archives/names.rar");
        lab.unpack(&lab.put("نام‌ها.rar", rar), None).unwrap();
        let got = lab.tree();
        assert_eq!(got["پوشه/b.txt"], "8");
        assert_eq!(got.len(), 4, "{got:?}");
        assert_eq!(got["unicodefilename❤️.txt"].len(), 7);
        let part = include_bytes!("../tests/archives/parts.part1.rar");
        let part = lab.put("x.part1.rar", part);
        assert_eq!(lab.unpack(&part, None).err(), Some(Code::PartMissing));
        assert_eq!(lab.tree(), got);
    }

    #[test]
    fn what_is_broken_leaves_nothing() {
        let zip = zipped(&[("a", &"text ".repeat(5000)), ("b", "2")], None);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tarred(&[("a", FILE, "1"), ("b", FILE, "2")]))
            .unwrap();
        let gz = gz.finish().unwrap();
        let mut bad_sum = zip.clone();
        bad_sum[60] ^= 0xFF;
        for (name, bytes, code) in [
            ("cut.zip", &zip[..zip.len() / 2], Code::BadArchive),
            ("sum.zip", &bad_sum[..], Code::BadArchive),
            ("cut.tar.gz", &gz[..gz.len() - 12], Code::BadArchive),
            ("cut.7z", &sevened(None)[..60], Code::BadArchive),
            (
                "cut.rar",
                &include_bytes!("../tests/archives/names.rar")[..60],
                Code::BadArchive,
            ),
            ("text.zip", b"only text", Code::UnknownArchive),
            ("empty.zip", b"", Code::UnknownArchive),
        ] {
            let lab = Lab::new();
            let archive = lab.put(name, bytes);
            assert_eq!(lab.unpack(&archive, None).err(), Some(code), "{name}");
            assert!(lab.tree().is_empty(), "{name}");
        }
    }

    #[test]
    fn cancelled_in_the_middle() {
        let lab = Lab::new();
        let archive = lab.put(
            "a.zip",
            &zipped(&[("a", "1"), ("b", "2"), ("c", "3")], None),
        );
        let control = Control::default();
        let result = unpack(&archive, &lab.out(), None, &control, &mut |_| {
            control.cancel()
        });
        assert!(matches!(result, Err(Stop::Cancelled)));
        assert!(lab.tree().is_empty());
    }

    #[test]
    fn names_of_results() {
        for (archive, name) in [
            ("a.tar.gz", "a"),
            ("a.b.zip", "a.b"),
            ("x.part01.rar", "x"),
            ("x.party.rar", "x.party"),
            (".zip", ".zip"),
            ("A.TGZ", "A"),
        ] {
            assert_eq!(stem(Path::new(archive)), name);
        }
        assert!(stays(Path::new("a/b"), Path::new("../c")));
        assert!(!stays(Path::new("a/b"), Path::new("../../c")));
    }
}
