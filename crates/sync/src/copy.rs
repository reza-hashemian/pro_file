use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::time::{from_ns, to_ns};
use crate::worker::Token;

const BUFFER: usize = 1 << 20;
const SAMPLE: u64 = 1 << 20;
/// Large files are pushed to the disk in steps. Otherwise one huge flush at the
/// end looks like a stall on slow USB disks.
const FLUSH_EVERY: u64 = 16 << 20;

/// Opens a regular file for reading. Never follows a link and never waits on a FIFO.
pub fn open_regular(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("not a regular file any more"));
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file any more"));
    }
    Ok(file)
}

pub fn mtime_ns(meta: &Metadata) -> i64 {
    meta.modified().map_or(0, to_ns)
}

pub fn mode(meta: &Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.mode() & 0o777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

pub fn set_mode(path: &Path, mode: Option<u32>) {
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        // Some disks (exFAT, FAT) have no permissions. The index remembers them.
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
}

pub fn hash_file(path: &Path, token: &Token) -> io::Result<String> {
    let mut file = open_regular(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; BUFFER];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        // Never answer with the hash of half a file.
        if token.is_abandoned() {
            return Err(io::Error::other("given up"));
        }
        hasher.update(&buffer[..n]);
        token.tick();
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// Hash of the size plus the first, middle and last megabyte.
pub fn sample_file(path: &Path, token: &Token) -> io::Result<String> {
    let mut file = open_regular(path)?;
    let size = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    hasher.update(&size.to_le_bytes());
    let starts = if size <= 3 * SAMPLE {
        vec![(0, size)]
    } else {
        vec![
            (0, SAMPLE),
            (size / 2 - SAMPLE / 2, SAMPLE),
            (size - SAMPLE, SAMPLE),
        ]
    };
    for (start, len) in starts {
        file.seek(SeekFrom::Start(start))?;
        let mut part = Vec::new();
        (&mut file).take(len).read_to_end(&mut part)?;
        hasher.update(&part);
        token.tick();
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub struct Copied {
    pub size: u64,
    pub hash: String,
}

/// Copies into `tmp`, which must not exist. The caller renames it into place.
/// Fails with `ResourceBusy` if the source kept changing.
pub fn copy_to_temp(source: &Path, tmp: &Path, token: &Token) -> io::Result<Copied> {
    let result = try_copy(source, tmp, token);
    match result {
        Ok(copied) if !token.is_abandoned() => Ok(copied),
        // That file is not ours to remove.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        other => {
            let _ = std::fs::remove_file(tmp);
            other.and(Err(io::Error::other("given up")))
        }
    }
}

fn try_copy(source: &Path, tmp: &Path, token: &Token) -> io::Result<Copied> {
    let mut input = open_regular(source)?;
    let mut output = OpenOptions::new().write(true).create_new(true).open(tmp)?;
    let mut buffer = vec![0; BUFFER];
    for _ in 0..2 {
        let before = input.metadata()?;
        input.seek(SeekFrom::Start(0))?;
        output.set_len(0)?;
        output.seek(SeekFrom::Start(0))?;
        let mut hasher = blake3::Hasher::new();
        let (mut size, mut unflushed) = (0u64, 0u64);
        loop {
            let n = input.read(&mut buffer)?;
            if n == 0 || token.is_abandoned() {
                break;
            }
            output.write_all(&buffer[..n])?;
            hasher.update(&buffer[..n]);
            size += n as u64;
            token.copied(n as u64);
            unflushed += n as u64;
            if unflushed >= FLUSH_EVERY {
                output.sync_data()?;
                unflushed = 0;
            }
            token.tick();
        }
        let after = input.metadata()?;
        if size == after.len()
            && before.len() == after.len()
            && mtime_ns(&before) == mtime_ns(&after)
        {
            output.set_modified(from_ns(mtime_ns(&after)))?;
            // On Linux small files are flushed together, see `flush_disk`.
            if !cfg!(target_os = "linux") || size >= FLUSH_EVERY {
                output.sync_all()?;
            }
            drop(output);
            set_mode(tmp, mode(&after));
            return Ok(Copied {
                size,
                hash: hasher.finalize().to_hex().to_string(),
            });
        }
    }
    Err(io::Error::new(
        io::ErrorKind::ResourceBusy,
        "kept changing while it was being copied",
    ))
}

/// Deletes a folder and everything in it. Links are removed, not followed.
///
/// The Linux NTFS driver skips entries when a large folder is emptied while it
/// is being read, so "not empty" means there is another round to do.
pub fn remove_tree(dir: &Path) -> io::Result<()> {
    for _ in 0..20 {
        match std::fs::remove_dir_all(dir) {
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
            result => return result,
        }
    }
    std::fs::remove_dir_all(dir)
}

/// Makes everything written so far survive a power cut.
pub fn flush_disk(dir: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let dir = File::open(dir)?;
        // SAFETY: the descriptor is open for the whole call.
        if unsafe { libc::syncfs(dir.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // Elsewhere every file was already flushed on its own.
    #[cfg(not(target_os = "linux"))]
    let _ = dir;
    Ok(())
}

#[cfg(unix)]
pub fn make_link(target: &std::ffi::OsStr, at: &Path, _to_dir: bool) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(windows)]
pub fn make_link(target: &std::ffi::OsStr, at: &Path, to_dir: bool) -> io::Result<()> {
    if to_dir {
        std::os::windows::fs::symlink_dir(target, at)
    } else {
        std::os::windows::fs::symlink_file(target, at)
    }
}
