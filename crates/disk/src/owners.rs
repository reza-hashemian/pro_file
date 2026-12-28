use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::{GoOn, Range};

const EXTENTS: usize = 128;
const FS_IOC_FIEMAP: libc::c_ulong = 0xC020_660B;
const LAST: u32 = 0x1;
/// Unknown place, not written yet, encoded, or stored inside the metadata.
const NO_PLACE: u32 = 0x2 | 0x4 | 0x8 | 0x200;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Extent {
    logical: u64,
    physical: u64,
    length: u64,
    reserved64: [u64; 2],
    flags: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct Fiemap {
    start: u64,
    length: u64,
    flags: u32,
    mapped: u32,
    count: u32,
    reserved: u32,
    extents: [Extent; EXTENTS],
}

/// Which files of a mounted volume touch these places? `places` count from the
/// start of the volume. Fails with `Unsupported` where the file system does not
/// tell (FAT, exFAT).
pub fn files_at(mount: &Path, places: &[Range], go_on: GoOn) -> io::Result<Vec<PathBuf>> {
    let device = mount.metadata()?.dev();
    let (mut found, mut queue) = (Vec::new(), vec![mount.to_path_buf()]);
    while let Some(dir) = queue.pop() {
        go_on()?;
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if meta.dev() != device {
                continue;
            }
            if meta.is_dir() {
                queue.push(path);
            } else if meta.is_file()
                && meta.len() > 0
                && let Ok(file) = pro_file_sync::copy::open_regular(&path)
                && touches(&file, places)?
            {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn touches(file: &File, places: &[Range]) -> io::Result<bool> {
    let mut start = 0;
    loop {
        let mut map = Fiemap {
            start,
            length: u64::MAX - start,
            flags: 0,
            mapped: 0,
            count: EXTENTS as u32,
            reserved: 0,
            extents: [Extent::default(); EXTENTS],
        };
        // SAFETY: `map` has room for the `count` extents it announces.
        let result = unsafe { libc::ioctl(file.as_raw_fd(), FS_IOC_FIEMAP as _, &mut map) };
        if result != 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::EOPNOTSUPP | libc::ENOTTY) => Err(io::ErrorKind::Unsupported.into()),
                _ => Ok(false),
            };
        }
        if map.mapped == 0 {
            return Ok(false);
        }
        let extents = &map.extents[..(map.mapped as usize).min(EXTENTS)];
        let hit = |e: &Extent| {
            e.flags & NO_PLACE == 0
                && places
                    .iter()
                    .any(|p| p.start < e.physical + e.length && e.physical < p.start + p.len)
        };
        if extents.iter().any(hit) {
            return Ok(true);
        }
        let last = extents[extents.len() - 1];
        if last.flags & LAST != 0 || last.logical + last.length <= start {
            return Ok(false);
        }
        start = last.logical + last.length;
    }
}
