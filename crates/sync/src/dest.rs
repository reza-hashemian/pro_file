use pro_file_rules::{Config, STATE_DIR};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use crate::index::Index;
use crate::{Error, Key, Record, Refusal, copy, seal};

#[derive(Serialize, Deserialize)]
struct State {
    format: u32,
    name: String,
}

const FORMAT: u32 = 1;
/// With encrypted files. Programs that do not know them must keep out.
const FORMAT_SEALED: u32 = 2;

/// What the destination disk can do, found by trying.
#[derive(Debug, Clone, Serialize)]
pub struct Caps {
    pub links: bool,
    pub case_sensitive: bool,
    /// Counts name length in UTF-16 units (NTFS, exFAT) instead of bytes (ext4).
    /// Persian letters take two bytes, so this halves the longest Persian name.
    pub utf16_names: bool,
}

impl Caps {
    pub fn fits(&self, name: &str) -> bool {
        if self.utf16_names {
            name.encode_utf16().count() <= 255
        } else {
            name.len() <= 255
        }
    }

    fn probe(tmp: &Path) -> Result<Self, Error> {
        let (file, link, long) = (
            tmp.join("case-a"),
            tmp.join("link"),
            tmp.join("ب".repeat(200)),
        );
        fs::write(&file, "").map_err(Error::io(tmp))?;
        let caps = Self {
            links: copy::make_link(OsStr::new("case-a"), &link, false).is_ok(),
            case_sensitive: tmp.join("CASE-A").symlink_metadata().is_err(),
            utf16_names: fs::write(&long, "").is_ok(),
        };
        for probe in [link, file, long] {
            let _ = fs::remove_file(probe);
        }
        Ok(caps)
    }
}

pub struct Destination {
    pub root: PathBuf,
    pub state: PathBuf,
    pub caps: Caps,
    pub(crate) index: Index,
    // Held until dropped, so two backups never write to one place.
    _lock: File,
}

fn refuse<T>(why: Refusal, message: String) -> Result<T, Error> {
    Err(Error::Refused(why, message))
}

/// Finds the destination folder without creating anything.
fn locate(config: &Config) -> Result<PathBuf, Error> {
    let path = &config.destination.path;
    let root = match &config.destination.disk {
        Some(disk) => mount_of(disk.trim_start_matches("uuid:"))?.join(path),
        None => path.clone(),
    };
    if let Some(mount) = stray_mount(&root) {
        return refuse(
            Refusal::NoDisk,
            format!(
                "no disk is mounted at {}. Writing there would fill the system disk instead",
                mount.display()
            ),
        );
    }
    Ok(root)
}

fn check_overlap(config: &Config, root: &Path) -> Result<(), Error> {
    let source = config
        .source
        .canonicalize()
        .map_err(Error::io(&config.source))?;
    let root = root.canonicalize().map_err(Error::io(root))?;
    if source.starts_with(&root) || root.starts_with(&source) {
        return refuse(
            Refusal::Overlap,
            format!(
                "source and destination overlap: {} and {}",
                source.display(),
                root.display()
            ),
        );
    }
    Ok(())
}

fn read_state(state: &Path) -> Result<State, Error> {
    let path = state.join("state.json");
    let text = fs::read_to_string(&path).map_err(Error::io(&path))?;
    let parsed: State = serde_json::from_str(&text)
        .map_err(|e| Error::Refused(Refusal::Unknown, format!("{}: {e}", path.display())))?;
    if ![FORMAT, FORMAT_SEALED].contains(&parsed.format) {
        return refuse(
            Refusal::Unknown,
            format!(
                "this backup uses format {}, but this program knows format {FORMAT_SEALED}",
                parsed.format
            ),
        );
    }
    Ok(parsed)
}

impl Destination {
    /// Like `init`, but also creates the folder. For a person who just said so:
    /// a missing folder can also mean that a disk is missing.
    pub fn create(config: &Config) -> Result<PathBuf, Error> {
        let root = locate(config)?;
        fs::create_dir_all(&root).map_err(Error::io(&root))?;
        Self::init(config)
    }

    /// Where the backup goes, and whether that place is set up.
    pub fn look(config: &Config) -> Result<(PathBuf, bool), Error> {
        let root = locate(config)?;
        let ready = root.join(STATE_DIR).join("state.json").is_file();
        Ok((root, ready))
    }

    /// Marks a folder as the home of this backup. Files already there stay.
    pub fn init(config: &Config) -> Result<PathBuf, Error> {
        let root = locate(config)?;
        if config.destination.disk.is_some() {
            fs::create_dir_all(&root).map_err(Error::io(&root))?;
        } else if !root.is_dir() {
            return refuse(
                Refusal::NoFolder,
                format!(
                    "{} does not exist. Create it first, so a missing disk is never mistaken for an empty one",
                    root.display()
                ),
            );
        }
        check_overlap(config, &root)?;
        let state = root.join(STATE_DIR);
        if state.join("state.json").exists() {
            Self::check_name(config, &root, &read_state(&state)?)?;
            return Ok(root);
        }
        fs::create_dir_all(&state).map_err(Error::io(&state))?;
        let content = State {
            format: FORMAT,
            name: config.name.clone(),
        };
        let text = serde_json::to_string_pretty(&content).expect("plain data");
        fs::write(state.join("state.json"), text).map_err(Error::io(&state))?;
        Ok(root)
    }

    fn check_name(config: &Config, root: &Path, state: &State) -> Result<(), Error> {
        if state.name != config.name {
            return refuse(
                Refusal::OtherBackup,
                format!(
                    "{} belongs to the backup \"{}\", not \"{}\"",
                    root.display(),
                    state.name,
                    config.name
                ),
            );
        }
        Ok(())
    }

    pub fn open(config: &Config) -> Result<Self, Error> {
        let root = locate(config)?;
        if !root.join(STATE_DIR).join("state.json").is_file() {
            return refuse(
                Refusal::NotReady,
                format!(
                    "{} is not set up as a backup destination. If the right disk is connected, run `init` once",
                    root.display()
                ),
            );
        }
        check_overlap(config, &root)?;
        Self::check_name(config, &root, &read_state(&root.join(STATE_DIR))?)?;
        Self::open_existing(&root)
    }

    /// For restore and verify, which need only the backup itself.
    pub fn open_existing(root: &Path) -> Result<Self, Error> {
        let state = root.join(STATE_DIR);
        read_state(&state)?;
        let lock_path = state.join("lock");
        let lock = File::create(&lock_path).map_err(Error::io(&lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return refuse(
                    Refusal::InUse,
                    format!("another backup is already using {}", root.display()),
                );
            }
            Err(fs::TryLockError::Error(e)) => return Err(Error::io(lock_path)(e)),
        }
        // Left over from a run that was cut off.
        let tmp = state.join("tmp");
        if tmp.symlink_metadata().is_ok() {
            copy::remove_tree(&tmp).map_err(Error::io(&tmp))?;
        }
        fs::create_dir(&tmp).map_err(Error::io(&tmp))?;
        Ok(Self {
            caps: Caps::probe(&tmp)?,
            index: Index::open(&state.join("index.redb"))?,
            root: root.into(),
            state,
            _lock: lock,
        })
    }

    /// Gives this backup a key locked with `password`, or checks the password of
    /// the key it has. Returns the name of the key, for the rules file.
    pub fn set_password(&self, password: &str) -> Result<String, Error> {
        let key = seal::make_key(&self.state, password)?;
        let state = State {
            format: FORMAT_SEALED,
            ..read_state(&self.state)?
        };
        let text = serde_json::to_vec_pretty(&state).expect("plain data");
        seal::write_whole(&self.state, "state.json", &text)?;
        Ok(key)
    }

    pub fn unlock(&self, password: &str) -> Result<Key, Error> {
        seal::open_key(&self.state, password)
    }

    /// Whether a restore needs the password.
    pub fn is_locked(&self) -> bool {
        let sealed = |r: &Record| matches!(r, Record::File { sealed, .. } if sealed.is_some());
        self.index.records.values().any(sealed)
    }

    pub fn records(&self) -> impl Iterator<Item = (&str, &crate::Record)> {
        self.index.records.iter().map(|(k, v)| (k.as_str(), v))
    }
}

#[cfg(target_os = "linux")]
struct Mount {
    device: String,
    at: PathBuf,
}

#[cfg(target_os = "linux")]
fn parse_mounts(text: &str) -> Vec<Mount> {
    use std::os::unix::ffi::OsStringExt;
    // The kernel writes spaces and the like as \040.
    let unescape = |field: &str| {
        let b = field.as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < b.len() {
            let octal = (b[i] == b'\\')
                .then(|| field.get(i + 1..i + 4))
                .flatten()
                .and_then(|o| u8::from_str_radix(o, 8).ok());
            out.push(octal.unwrap_or(b[i]));
            i += if octal.is_some() { 4 } else { 1 };
        }
        std::ffi::OsString::from_vec(out)
    };
    text.lines()
        .filter_map(|line| {
            let (left, right) = line.split_once(" - ")?;
            let at = PathBuf::from(unescape(left.split(' ').nth(4)?));
            let device = unescape(right.split(' ').nth(1)?).into_string().ok()?;
            Some(Mount { device, at })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn mounts() -> Vec<Mount> {
    parse_mounts(&fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
}

#[cfg(target_os = "linux")]
fn mount_of(uuid: &str) -> Result<PathBuf, Error> {
    let not_connected = || {
        Error::Refused(
            Refusal::NoDisk,
            format!("the disk with id {uuid} is not connected"),
        )
    };
    let device =
        fs::canonicalize(Path::new("/dev/disk/by-uuid").join(uuid)).map_err(|_| not_connected())?;
    mounts()
        .into_iter()
        .find(|m| Path::new(&m.device) == device)
        .map(|m| m.at)
        .ok_or_else(|| {
            Error::Refused(
                Refusal::NoDisk,
                format!("the disk {} is connected but not mounted", device.display()),
            )
        })
}

#[cfg(not(target_os = "linux"))]
fn mount_of(_uuid: &str) -> Result<PathBuf, Error> {
    refuse(
        Refusal::NoDisk,
        "finding a disk by id works only on Linux for now; use a full `path` instead".into(),
    )
}

/// Folders below /media, /mnt and so on are mount points. If the disk is absent
/// the folder can remain, and anything written there lands on the system disk.
#[cfg(target_os = "linux")]
fn stray_mount(root: &Path) -> Option<PathBuf> {
    let removable = ["/media", "/run/media", "/mnt"];
    let base = removable.iter().find(|b| root.starts_with(b))?;
    let holder = mounts()
        .into_iter()
        .map(|m| m.at)
        .filter(|at| root.starts_with(at))
        .max_by_key(|at| at.as_os_str().len())?;
    (!holder.starts_with(base)).then(|| root.to_path_buf())
}

#[cfg(not(target_os = "linux"))]
fn stray_mount(_root: &Path) -> Option<PathBuf> {
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn mount_names_with_spaces() {
        let text =
            "98 29 8:33 / /media/me/New\\040Volume2 rw,relatime shared:1 - ntfs3 /dev/sdc1 rw\n";
        let mounts = parse_mounts(text);
        assert_eq!(mounts[0].at, Path::new("/media/me/New Volume2"));
        assert_eq!(mounts[0].device, "/dev/sdc1");
    }

    #[test]
    fn a_folder_where_no_disk_is_mounted() {
        assert!(stray_mount(Path::new("/media/nobody/Missing Disk/x")).is_some());
        assert!(stray_mount(Path::new("/home/me/backup")).is_none());
    }
}
