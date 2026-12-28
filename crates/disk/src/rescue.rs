use pro_file_sync::{copy, time};
use serde::Serialize;
use std::fs::{self, File, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::GoOn;

const CHUNK: usize = 1 << 20;
const PIECE: usize = 64 << 10;
const BLOCK: usize = 4 << 10;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Damaged {
    pub path: PathBuf,
    /// Bytes that could not be read; zeros take their place.
    pub missing: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Rescued {
    pub files: u64,
    pub total_files: u64,
    pub bytes: u64,
    pub total_bytes: u64,
    pub current: String,
    pub damaged: Vec<Damaged>,
    /// Nothing of these could be saved, with the reason.
    pub lost: Vec<(PathBuf, String)>,
}

pub trait ReadFile {
    /// Like `pread`: 0 means the end.
    fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<usize>;
}

impl ReadFile for File {
    fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_at(self, buffer, offset);
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_read(self, buffer, offset);
    }
}

type Open<'a> = &'a dyn Fn(&Path) -> io::Result<Box<dyn ReadFile>>;

/// Copies everything readable from a dying disk into `to`. Whole files come
/// first, because every try at a bad place may be the disk's last. Damaged
/// files are read block by block after that and saved as `name.damaged.ext`.
/// Can be started again: what was saved before is skipped.
pub fn rescue(
    from: &Path,
    to: &Path,
    go_on: GoOn,
    tell: &mut dyn FnMut(&Rescued),
) -> io::Result<Rescued> {
    let open = |path: &Path| Ok(Box::new(copy::open_regular(path)?) as Box<dyn ReadFile>);
    rescue_with(from, to, &open, go_on, tell)
}

struct Work {
    from: PathBuf,
    to: PathBuf,
    meta: Metadata,
}

pub fn rescue_with(
    from: &Path,
    to: &Path,
    open: Open,
    go_on: GoOn,
    tell: &mut dyn FnMut(&Rescued),
) -> io::Result<Rescued> {
    if to.starts_with(from) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the destination is on the disk itself",
        ));
    }
    let mut state = Rescued::default();
    let mut files = Vec::new();
    collect(from, to, go_on, &mut state, &mut files)?;
    state.total_files = files.len() as u64;
    state.total_bytes = files.iter().map(|f| f.meta.len()).sum();

    let mut hard = Vec::new();
    for work in files {
        go_on()?;
        state.current = work.from.to_string_lossy().into_owned();
        tell(&state);
        if saved(&work.to, &work.meta) || saved(&damaged_name(&work.to), &work.meta) {
            state.files += 1;
            state.bytes += work.meta.len();
            continue;
        }
        let before = state.bytes;
        match save(&work, &work.to, open, go_on, false, &mut state, tell)? {
            Some(_) => state.files += 1,
            None => {
                state.bytes = before;
                hard.push(work);
            }
        }
    }
    for work in hard {
        state.current = work.from.to_string_lossy().into_owned();
        let to = damaged_name(&work.to);
        match save(&work, &to, open, go_on, true, &mut state, tell)? {
            // The second try worked.
            Some(0) => {
                fs::rename(&to, &work.to)?;
                state.files += 1;
            }
            Some(missing) => {
                state.files += 1;
                state.damaged.push(Damaged { path: to, missing });
            }
            None => state.lost.push((work.from, "cannot be read at all".into())),
        }
        tell(&state);
    }
    Ok(state)
}

fn saved(to: &Path, meta: &Metadata) -> bool {
    to.symlink_metadata().is_ok_and(|old| {
        old.len() == meta.len()
            // FAT keeps only every second second.
            && copy::mtime_ns(&old).abs_diff(copy::mtime_ns(meta)) < 2_000_000_000
    })
}

/// `photo.jpg` becomes `photo.damaged.jpg`, so it still opens.
fn damaged_name(path: &Path) -> PathBuf {
    let mut name = path.file_stem().unwrap_or_default().to_os_string();
    name.push(".damaged");
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

fn collect(
    from: &Path,
    to: &Path,
    go_on: GoOn,
    state: &mut Rescued,
    files: &mut Vec<Work>,
) -> io::Result<()> {
    go_on()?;
    fs::create_dir_all(to)?;
    let entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        Err(e) => {
            state.lost.push((from.into(), e.to_string()));
            return Ok(());
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                state.lost.push((from.into(), e.to_string()));
                // A broken folder can repeat the same error without end.
                break;
            }
        };
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) => {
                state.lost.push((path, e.to_string()));
                continue;
            }
        };
        if meta.is_dir() {
            if same_disk(from, &meta) {
                collect(&path, &to, go_on, state, files)?;
            }
        } else if meta.is_file() {
            files.push(Work {
                from: path,
                to,
                meta,
            });
        } else if meta.is_symlink()
            && to.symlink_metadata().is_err()
            && let Ok(target) = fs::read_link(&path)
        {
            let to_dir = path.metadata().is_ok_and(|m| m.is_dir());
            if let Err(e) = copy::make_link(target.as_os_str(), &to, to_dir) {
                state.lost.push((path, e.to_string()));
            }
        }
    }
    Ok(())
}

/// Other disks that are mounted inside this one are left alone.
fn same_disk(parent: &Path, child: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        parent.metadata().is_ok_and(|p| p.dev() == child.dev())
    }
    #[cfg(not(unix))]
    {
        let _ = (parent, child);
        true
    }
}

/// Returns the number of missing bytes, or `None` when reading failed. Errors
/// are about the destination, which ends the whole rescue.
fn save(
    work: &Work,
    to: &Path,
    open: Open,
    go_on: GoOn,
    patient: bool,
    state: &mut Rescued,
    tell: &mut dyn FnMut(&Rescued),
) -> io::Result<Option<u64>> {
    let Ok(mut input) = open(&work.from) else {
        return Ok(None);
    };
    let mut tmp = to.as_os_str().to_os_string();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    let result = contents(&mut *input, &tmp, work, go_on, patient, state, tell);
    let keep = matches!(result, Ok(Some(missing)) if missing < work.meta.len().max(1));
    if !keep {
        let _ = fs::remove_file(&tmp);
        return result.map(|_| None);
    }
    copy::set_mode(&tmp, copy::mode(&work.meta));
    fs::rename(&tmp, to)?;
    result
}

fn contents(
    input: &mut dyn ReadFile,
    tmp: &Path,
    work: &Work,
    go_on: GoOn,
    patient: bool,
    state: &mut Rescued,
    tell: &mut dyn FnMut(&Rescued),
) -> io::Result<Option<u64>> {
    let mut output = File::create(tmp)?;
    let size = work.meta.len();
    let mut buffer = vec![0; CHUNK.min(size as usize + 1)];
    let (mut at, mut missing) = (0, 0);
    // How much to try at once. Only shrinks around a bad place.
    let mut step = CHUNK;
    while at < size {
        go_on()?;
        let want = step.min((size - at) as usize).min(buffer.len());
        let got = match input.read_at(at, &mut buffer[..want]) {
            // Shorter than it says.
            Ok(0) => {
                missing += size - at;
                break;
            }
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) if !patient => return Ok(None),
            Err(_) if step > PIECE => {
                step = PIECE;
                continue;
            }
            Err(_) if step > BLOCK => {
                step = BLOCK;
                continue;
            }
            Err(_) => {
                buffer[..want].fill(0);
                missing += want as u64;
                want
            }
        };
        output.write_all(&buffer[..got])?;
        at += got as u64;
        state.bytes += got as u64;
        if step < CHUNK && at.is_multiple_of(CHUNK as u64) {
            step = CHUNK;
        }
        tell(state);
    }
    output.set_len(size)?;
    output.set_modified(time::from_ns(copy::mtime_ns(&work.meta)))?;
    output.sync_all()?;
    Ok(Some(missing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Sick(File, u64);

    impl ReadFile for Sick {
        fn read_at(&mut self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
            if (offset..offset + buffer.len() as u64).contains(&self.1) {
                return Err(io::Error::other("bad sector"));
            }
            ReadFile::read_at(&mut self.0, offset, buffer)
        }
    }

    fn lab() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("sick"), dir.path().join("saved"));
        fs::create_dir_all(from.join("پوشه")).unwrap();
        fs::write(from.join("a sick.bin"), vec![7; 3_000_000]).unwrap();
        fs::write(from.join("پوشه/z.txt"), "fine").unwrap();
        fs::write(from.join("empty"), "").unwrap();
        fs::write(from.join("dead.txt"), "x").unwrap();
        (dir, from, to)
    }

    #[test]
    fn healthy_files_first_then_what_is_left_of_the_others() {
        let (_dir, from, to) = lab();
        let order = RefCell::new(Vec::new());
        let open = |path: &Path| -> io::Result<Box<dyn ReadFile>> {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            order.borrow_mut().push(name.clone());
            let bad = match name.as_str() {
                "a sick.bin" => 2_000_000,
                "dead.txt" => 0,
                _ => u64::MAX,
            };
            Ok(Box::new(Sick(File::open(path)?, bad)))
        };
        let result = rescue_with(&from, &to, &open, &|| Ok(()), &mut |_| {}).unwrap();
        assert_eq!((result.files, result.total_files), (3, 4));
        let damaged = to.join("a sick.damaged.bin");
        let missing = 4096;
        assert_eq!(
            result.damaged,
            [Damaged {
                path: damaged.clone(),
                missing
            }]
        );
        assert_eq!(result.lost[0].0, from.join("dead.txt"));
        let bytes = fs::read(&damaged).unwrap();
        assert_eq!(bytes.len(), 3_000_000);
        assert_eq!(bytes.iter().filter(|b| **b == 0).count(), 4096);
        assert_eq!(bytes[2_000_000], 0);
        assert_eq!(fs::read_to_string(to.join("پوشه/z.txt")).unwrap(), "fine");
        assert_eq!(fs::read(to.join("empty")).unwrap().len(), 0);
        assert!(!to.join("a sick.bin").exists() && !to.join("dead.damaged.txt").exists());

        // The sick files are opened again only after all others.
        let order = order.into_inner();
        assert_eq!(order.len(), 6);
        assert!(
            order[4..]
                .iter()
                .all(|n| n == "a sick.bin" || n == "dead.txt")
        );
    }

    #[test]
    fn starting_again_only_tries_what_is_missing() {
        let (_dir, from, to) = lab();
        let stop_after = RefCell::new(4);
        let go_on = || {
            *stop_after.borrow_mut() -= 1;
            let stop = *stop_after.borrow() < 0;
            if stop {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        };
        assert!(rescue(&from, &to, &go_on, &mut |_| {}).is_err());
        let count = |dir: &Path| fs::read_dir(dir).unwrap().flatten();
        assert!(!count(&to).any(|e| e.path().extension().is_some_and(|x| x == "part")));
        let result = rescue(&from, &to, &|| Ok(()), &mut |_| {}).unwrap();
        assert_eq!((result.files, result.bytes), (4, 3_000_005));
        let never = |_: &Path| -> io::Result<Box<dyn ReadFile>> { panic!("read again") };
        let again = rescue_with(&from, &to, &never, &|| Ok(()), &mut |_| {}).unwrap();
        assert_eq!(again.files, 4);
    }

    #[test]
    fn never_into_the_sick_disk_itself() {
        let (_dir, from, _) = lab();
        assert!(rescue(&from, &from.join("x"), &|| Ok(()), &mut |_| {}).is_err());
        assert!(!from.join("x").exists());
    }
}
