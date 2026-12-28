use pro_file_sync::{copy, names, time};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::error::{At, Code, Failure, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Wish {
    #[default]
    Run,
    Pause,
    Cancel,
}

/// The pause and cancel buttons of one job.
#[derive(Default)]
pub struct Control {
    wish: Mutex<Wish>,
    changed: Condvar,
}

impl Control {
    fn set(&self, wish: Wish) {
        let mut current = self.wish.lock().unwrap();
        if *current != Wish::Cancel {
            *current = wish;
        }
        self.changed.notify_all();
    }
    pub fn pause(&self) {
        self.set(Wish::Pause);
    }
    pub fn resume(&self) {
        self.set(Wish::Run);
    }
    pub fn cancel(&self) {
        self.set(Wish::Cancel);
    }
    pub fn is_paused(&self) -> bool {
        *self.wish.lock().unwrap() == Wish::Pause
    }
    pub fn is_cancelled(&self) -> bool {
        *self.wish.lock().unwrap() == Wish::Cancel
    }

    /// Waits while paused. An error means cancelled.
    pub(crate) fn check(&self) -> io::Result<()> {
        let mut wish = self.wish.lock().unwrap();
        while *wish == Wish::Pause {
            wish = self.changed.wait(wish).unwrap();
        }
        match *wish {
            Wish::Cancel => Err(ErrorKind::Interrupted.into()),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Progress {
    pub bytes: u64,
    pub total_bytes: u64,
    pub files: u64,
    pub total_files: u64,
    pub current: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnConflict {
    /// The file in the way goes to the trash, so it can come back.
    Replace,
    /// Add a number to the new name.
    Keep,
    Skip,
}

/// Exact sources and destinations. Nothing at a destination is ever overwritten.
#[derive(Debug, Clone)]
pub struct Transfer {
    pub items: Vec<(PathBuf, PathBuf)>,
    pub copy: bool,
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// Finished items, for undo.
    pub done: Vec<(PathBuf, PathBuf)>,
    pub problems: Vec<Failure>,
    pub cancelled: bool,
}

/// Renames only if nothing is at `to`.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        let (a, b) = (c(from)?, c(to)?);
        // SAFETY: both strings are valid and outlive the call.
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // Some file systems do not know this flag; check by hand below.
        if !matches!(
            error.raw_os_error(),
            Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)
        ) {
            return Err(error);
        }
    }
    if to.symlink_metadata().is_ok() && !same_file(from, to) {
        return Err(ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// True for `Readme` and `README` on a disk that ignores case: one file, and
/// renaming it from one spelling to the other is fine.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| p.symlink_metadata().map(|m| (m.dev(), m.ino(), m.nlink()));
        // Two hard links are the same file too, but renaming one would lose it.
        matches!((id(a), id(b)), (Ok(a), Ok(b)) if a == b && a.2 == 1)
    }
    #[cfg(not(unix))]
    {
        a.parent() == b.parent()
            && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    }
}

/// `photo.jpg`, then `photo (2).jpg`, and so on.
pub fn free_name(wanted: &Path) -> PathBuf {
    if wanted.symlink_metadata().is_err() {
        return wanted.into();
    }
    let name = wanted.file_name().unwrap_or_default();
    let is_dir = wanted.symlink_metadata().is_ok_and(|m| m.is_dir());
    // `backup.2024` is a folder name, not a name with an extension.
    let (stem, ext) = match (Path::new(name).file_stem(), Path::new(name).extension()) {
        (Some(stem), Some(ext)) if !is_dir => (stem, Some(ext)),
        _ => (name, None),
    };
    (2..)
        .map(|n| {
            let mut name = stem.to_os_string();
            name.push(format!(" ({n})"));
            if let Some(ext) = ext {
                name.push(".");
                name.push(ext);
            }
            wanted.with_file_name(name)
        })
        .find(|p| p.symlink_metadata().is_err())
        .expect("endless")
}

pub fn check_name(dir: &Path, name: &str) -> Result<()> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\0'])
        || (cfg!(windows) && !is_portable(name));
    if bad {
        return Err(Failure::new(Code::InvalidName, &dir.join("?"), name));
    }
    Ok(())
}

/// Whether Windows would accept this name as well.
pub fn is_portable(name: &str) -> bool {
    names::encode(OsStr::new(name)) == name
}

/// A folder cannot go into itself, whatever links the path goes through.
pub fn check_not_inside(source: &Path, dir: &Path) -> Result<()> {
    if !source.symlink_metadata().at(source)?.is_dir() {
        return Ok(());
    }
    let (real, into) = (
        source.canonicalize().at(source)?,
        dir.canonicalize().at(dir)?,
    );
    if into.starts_with(&real) {
        return Err(Failure::new(Code::IntoItself, source, "folder into itself"));
    }
    Ok(())
}

struct Copied {
    from: PathBuf,
    is_dir: bool,
    size: u64,
    mtime_ns: i64,
}

struct Mover<'a> {
    control: &'a Control,
    report: &'a mut dyn FnMut(&Progress),
    progress: Progress,
    reported: Option<Instant>,
    problems: Vec<Failure>,
    copy: bool,
}

const BUFFER: usize = 1 << 20;
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Files and bytes below a path, without following links.
pub fn measure(path: &Path, go_on: &mut dyn FnMut() -> bool) -> (u64, u64) {
    let mut stack = vec![path.to_path_buf()];
    let (mut files, mut bytes) = (0, 0);
    while let Some(path) = stack.pop() {
        if !go_on() {
            break;
        }
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if meta.is_dir() {
            stack.extend(
                fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path()),
            );
        } else {
            files += 1;
            bytes += meta.len();
        }
    }
    (files, bytes)
}

impl Transfer {
    pub fn run(&self, control: &Control, report: &mut dyn FnMut(&Progress)) -> Outcome {
        let mut outcome = Outcome::default();
        let mut mover = Mover {
            control,
            report,
            progress: Progress::default(),
            reported: None,
            problems: Vec::new(),
            copy: self.copy,
        };
        let mut slow = Vec::new();
        // Within one disk a move is only a rename, whatever the size.
        for (from, to) in &self.items {
            if self.copy {
                slow.push((from, to));
                continue;
            }
            match rename_new(from, to) {
                Ok(()) => outcome.done.push((from.clone(), to.clone())),
                Err(e) if e.kind() == ErrorKind::CrossesDevices => slow.push((from, to)),
                Err(e) => mover.problems.push(Failure::io(from, &e)),
            }
        }
        for (from, _) in &slow {
            let (files, bytes) = measure(from, &mut || !control.is_cancelled());
            mover.progress.total_files += files;
            mover.progress.total_bytes += bytes;
        }
        for (from, to) in slow {
            match mover.item(from, to) {
                Ok(true) => outcome.done.push((from.clone(), to.clone())),
                Ok(false) => {}
                Err(_) => {
                    outcome.cancelled = true;
                    break;
                }
            }
        }
        mover.tell(true);
        outcome.problems = mover.problems;
        outcome
    }
}

impl Mover<'_> {
    fn tell(&mut self, now: bool) {
        let recent = |t: Instant| t.elapsed() < Duration::from_millis(120);
        if now || !self.reported.is_some_and(recent) {
            self.reported = Some(Instant::now());
            (self.report)(&self.progress);
        }
    }

    /// `Ok(false)` when it did not work out, `Err` when cancelled.
    fn item(&mut self, from: &Path, to: &Path) -> io::Result<bool> {
        if to.symlink_metadata().is_ok() {
            self.problems
                .push(Failure::io(to, &ErrorKind::AlreadyExists.into()));
            return Ok(false);
        }
        let before = self.problems.len();
        let mut copied = Vec::new();
        let result = self.tree(from, to, &mut copied);
        if result.is_err() {
            // Cancelled. `to` did not exist before, so all of it is ours.
            let _ = remove(to);
            return Err(ErrorKind::Interrupted.into());
        }
        let clean = self.problems.len() == before;
        let exists = to.symlink_metadata().is_ok();
        if self.copy || !exists {
            return Ok(exists);
        }
        let flushed = to.parent().is_none_or(|dir| copy::flush_disk(dir).is_ok());
        if !clean || !flushed || !remove_copied(copied) {
            self.problems.push(Failure::new(
                Code::OriginalKept,
                from,
                "not everything could be moved",
            ));
            // Both exist now, so moving back would not be an undo.
            return Ok(false);
        }
        Ok(true)
    }

    fn tree(&mut self, from: &Path, to: &Path, copied: &mut Vec<Copied>) -> io::Result<()> {
        self.control.check()?;
        self.progress.current = from
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.tell(false);
        let meta = match from.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) => {
                self.problems.push(Failure::io(from, &e));
                return Ok(());
            }
        };
        let done_before = self.progress.bytes;
        let result = if meta.is_dir() {
            self.folder(from, to, &meta, copied)
        } else if meta.is_symlink() {
            let to_dir = from.metadata().is_ok_and(|m| m.is_dir());
            fs::read_link(from).and_then(|t| copy::make_link(t.as_os_str(), to, to_dir))
        } else if meta.is_file() {
            self.file(from, to)
        } else {
            self.problems
                .push(Failure::new(Code::Special, from, "not a regular file"));
            return Ok(());
        };
        if !meta.is_dir() {
            self.progress.files += 1;
            self.progress.bytes = done_before + meta.len();
        }
        match result {
            Ok(()) => copied.push(Copied {
                from: from.into(),
                is_dir: meta.is_dir(),
                size: meta.len(),
                mtime_ns: copy::mtime_ns(&meta),
            }),
            Err(e) if e.kind() == ErrorKind::Interrupted => return Err(e),
            Err(e) => self.problems.push(Failure::io(from, &e)),
        }
        Ok(())
    }

    fn folder(
        &mut self,
        from: &Path,
        to: &Path,
        meta: &fs::Metadata,
        copied: &mut Vec<Copied>,
    ) -> io::Result<()> {
        let entries: Vec<_> = fs::read_dir(from)?.collect::<io::Result<_>>()?;
        fs::create_dir(to)?;
        for entry in entries {
            self.tree(&entry.path(), &to.join(entry.file_name()), copied)?;
        }
        // Last: a read-only folder would refuse its own files.
        crate::tags::carry(from, to);
        copy::set_mode(to, copy::mode(meta));
        Ok(())
    }

    fn file(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        // Written under another name first, so a half file never looks finished.
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = to.with_file_name(format!(".pro-file-{}-{id}.part", std::process::id()));
        let result = self
            .contents(from, &tmp)
            .and_then(|()| rename_new(&tmp, to));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    fn contents(&mut self, from: &Path, tmp: &Path) -> io::Result<()> {
        let mut input = copy::open_regular(from)?;
        let meta = input.metadata()?;
        let mut output = fs::File::options().write(true).create_new(true).open(tmp)?;
        let mut buffer = vec![0; BUFFER.min(meta.len() as usize + 1)];
        loop {
            self.control.check()?;
            let n = input.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            output.write_all(&buffer[..n])?;
            self.progress.bytes += n as u64;
            self.tell(false);
        }
        output.set_modified(time::from_ns(copy::mtime_ns(&meta)))?;
        if !self.copy && !cfg!(target_os = "linux") {
            output.sync_all()?;
        }
        drop(output);
        crate::tags::carry(from, tmp);
        copy::set_mode(tmp, copy::mode(&meta));
        Ok(())
    }
}

/// Removes the originals of a move. Anything that changed or appeared after it
/// was copied stays where it is.
fn remove_copied(copied: Vec<Copied>) -> bool {
    let mut all = true;
    for item in copied {
        let unchanged = item.from.symlink_metadata().is_ok_and(|m| {
            item.is_dir || (m.len() == item.size && copy::mtime_ns(&m) == item.mtime_ns)
        });
        all &= unchanged
            && if item.is_dir {
                fs::remove_dir(&item.from).is_ok()
            } else {
                fs::remove_file(&item.from).is_ok()
            };
    }
    all
}

/// Deletes for good. Links are removed, not followed.
pub fn remove(path: &Path) -> io::Result<()> {
    if path.symlink_metadata()?.is_dir() {
        copy::remove_tree(path)
    } else {
        fs::remove_file(path)
    }
}
