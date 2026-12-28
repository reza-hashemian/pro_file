//! Colour tags. They are written on the file itself, so they follow it when it
//! is renamed or moved, also by other programs. On Linux this is the attribute
//! that KDE uses too. A list of tagged paths only helps to find them again.

use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::{At, Code, Failure, Result};
use crate::{Item, path_of};

pub const COLORS: [&str; 7] = ["red", "orange", "yellow", "green", "blue", "purple", "gray"];

#[cfg(unix)]
fn load(path: &Path) -> io::Result<Vec<u8>> {
    // `xattr::get` does not follow links.
    Ok(xattr::get(path, "user.xdg.tags")?.unwrap_or_default())
}

#[cfg(unix)]
fn store(path: &Path, text: &str) -> io::Result<()> {
    if text.is_empty() {
        return match load(path)?.is_empty() {
            true => Ok(()),
            false => xattr::remove(path, "user.xdg.tags"),
        };
    }
    xattr::set(path, "user.xdg.tags", text.as_bytes())
}

/// NTFS keeps extra streams next to the content of a file.
#[cfg(windows)]
fn stream(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":pro-file.tags");
    name.into()
}

#[cfg(windows)]
fn load(path: &Path) -> io::Result<Vec<u8>> {
    match fs::read(stream(path)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        other => other,
    }
}

#[cfg(windows)]
fn store(path: &Path, text: &str) -> io::Result<()> {
    // Writing a stream must not look like a change of the file.
    let time = path.symlink_metadata()?.modified();
    if !text.is_empty() {
        fs::write(stream(path), text)?;
    } else if !load(path)?.is_empty() {
        fs::remove_file(stream(path))?;
    }
    if let (Ok(time), Ok(file)) = (time, fs::File::options().write(true).open(path)) {
        let _ = file.set_modified(time);
    }
    Ok(())
}

fn words(path: &Path) -> Vec<String> {
    let text = load(path).unwrap_or_default();
    if text.is_empty() {
        return Vec::new(); // Nearly every file, and folders can be large.
    }
    let text = String::from_utf8_lossy(&text).into_owned();
    let words = text.split(',').map(str::trim).filter(|w| !w.is_empty());
    words.map(str::to_owned).collect()
}

/// The colours of a file. Other tags it may have are left alone.
pub fn of(path: &Path) -> Vec<&'static str> {
    let words = words(path);
    if words.is_empty() {
        return Vec::new();
    }
    let has = |color: &&str| words.iter().any(|w| w.eq_ignore_ascii_case(color));
    COLORS.into_iter().filter(has).collect()
}

/// Copies carry the tags of the original, where the disk can hold them.
pub fn carry(from: &Path, to: &Path) {
    let words = words(from);
    if !words.is_empty() {
        let _ = store(to, &words.join(","));
    }
}

static INDEX: Mutex<()> = Mutex::new(());

fn index_file() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("pro-file").join("tags.json"))
}

fn read_index() -> BTreeSet<String> {
    let text = index_file().and_then(|file| fs::read(file).ok());
    serde_json::from_slice(&text.unwrap_or_default()).unwrap_or_default()
}

fn write_index(all: &BTreeSet<String>) -> io::Result<()> {
    let file = index_file().ok_or_else(|| io::Error::other("no settings folder"))?;
    fs::create_dir_all(file.parent().unwrap_or(&file))?;
    let part = file.with_extension("part");
    fs::write(&part, serde_json::to_vec(all).unwrap_or_default())?;
    fs::rename(part, file)
}

/// Tagged files that were moved or came from elsewhere are found by looking at them.
pub fn note(items: &[Item]) {
    let tagged: Vec<&Item> = items.iter().filter(|i| !i.tags.is_empty()).collect();
    if tagged.is_empty() {
        return;
    }
    let _one = INDEX.lock().unwrap();
    let mut all = read_index();
    let before = all.len();
    all.extend(tagged.iter().map(|i| i.path.clone()));
    if all.len() != before {
        let _ = write_index(&all);
    }
}

pub fn set(tokens: &[String], color: &str, on: bool) -> Result<Value> {
    if !COLORS.contains(&color) {
        return Err(Failure::new(
            Code::BadRequest,
            Path::new(color),
            "no colour",
        ));
    }
    let _one = INDEX.lock().unwrap();
    let mut all = read_index();
    let mut result = Ok(Value::Null);
    for token in tokens {
        let path = path_of(token)?;
        let mut words = words(&path);
        words.retain(|w| !w.eq_ignore_ascii_case(color));
        if on {
            words.push(color.into());
        }
        if let Err(error) = store(&path, &words.join(",")) {
            let code = match error.kind() {
                io::ErrorKind::NotFound => Code::NotFound,
                io::ErrorKind::ReadOnlyFilesystem => Code::ReadOnly,
                io::ErrorKind::PermissionDenied if !path.is_symlink() => Code::Denied,
                _ => Code::NoTags,
            };
            result = Err(Failure::new(code, &path, error));
            break;
        }
        if of(&path).is_empty() {
            all.remove(token);
        } else {
            all.insert(token.clone());
        }
    }
    let file = index_file().unwrap_or_default();
    write_index(&all).at(&file)?;
    result
}

/// Everything with this colour that is still where it was last seen.
pub fn find(color: &str) -> Vec<Item> {
    let _one = INDEX.lock().unwrap();
    let mut all = read_index();
    let before = all.len();
    let mut found = Vec::new();
    all.retain(|token| {
        let Ok(path) = path_of(token) else {
            return false;
        };
        match Item::read(&path) {
            Ok(item) => {
                let keep = !item.tags.is_empty();
                if item.tags.contains(&color) {
                    found.push(item);
                }
                keep
            }
            // A missing folder can be a disk that is not connected right now.
            Err(_) => !path.parent().is_some_and(Path::is_dir),
        }
    });
    if all.len() != before {
        let _ = write_index(&all);
    }
    found.sort_by_cached_key(|i| crate::text::sort_key(&i.name));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_foreign_tags_live_together() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "x").unwrap();
        if store(&file, "Holiday, Red").is_err() {
            return; // This disk has no attributes.
        }
        let time = file.metadata().unwrap().modified().unwrap();
        assert_eq!(of(&file), ["red"]);
        let copy = dir.path().join("b.txt");
        fs::copy(&file, &copy).unwrap();
        store(&copy, "").unwrap();
        carry(&file, &copy);
        assert_eq!(words(&copy), ["Holiday", "Red"]);
        assert_eq!(file.metadata().unwrap().modified().unwrap(), time);
    }
}
