use pro_file_sync::{copy, names};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{At, Code, Failure, Result};
use crate::text::sort_key;

/// Paths travel to the window and back as text. Names that are not valid UTF-8
/// are escaped, so every file on the disk can be reached.
pub fn token_of(path: &Path) -> String {
    names::escape_text(path.as_os_str())
}

pub fn path_of(token: &str) -> Result<PathBuf> {
    let bad = || Failure::new(Code::BadRequest, Path::new(token), "not a full path");
    let path = PathBuf::from(names::unescape_text(token).ok_or_else(bad)?);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(bad())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Dir,
    File,
    /// FIFO, socket or device. Shown, but never opened.
    Special,
    /// A link whose target does not exist.
    Broken,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub path: String,
    pub name: String,
    /// For links, the kind of what they point to.
    pub kind: ItemKind,
    pub link: Option<String>,
    pub size: u64,
    /// Milliseconds since 1970, which is what JavaScript wants.
    pub time: i64,
    pub hidden: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<&'static str>,
}

impl Item {
    pub fn read(path: &Path) -> std::io::Result<Self> {
        let meta = path.symlink_metadata()?;
        let name = path.file_name().unwrap_or(path.as_os_str());
        let link = meta
            .is_symlink()
            .then(|| fs::read_link(path).unwrap_or_default());
        let target = if link.is_some() {
            path.metadata().ok()
        } else {
            Some(meta.clone())
        };
        let kind = match &target {
            None => ItemKind::Broken,
            Some(m) if m.is_dir() => ItemKind::Dir,
            Some(m) if m.is_file() => ItemKind::File,
            Some(_) => ItemKind::Special,
        };
        let tags = match link {
            Some(_) => Vec::new(),
            None => crate::tags::of(path),
        };
        Ok(Self {
            tags,
            path: token_of(path),
            name: name.to_string_lossy().into_owned(),
            kind,
            link: link.map(|l| l.to_string_lossy().into_owned()),
            size: target.filter(|m| m.is_file()).map_or(0, |m| m.len()),
            time: copy::mtime_ns(&meta) / 1_000_000,
            hidden: is_hidden(name.as_encoded_bytes(), &meta),
        })
    }
}

fn is_hidden(name: &[u8], meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN: u32 = 2;
        if meta.file_attributes() & HIDDEN != 0 {
            return true;
        }
    }
    let _ = meta;
    name.starts_with(b".")
}

/// Everything in a folder, sorted by name.
pub fn list(dir: &Path) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(dir).at(dir)? {
        let path = entry.at(dir)?.path();
        // A file can disappear while we look; then it is simply not there.
        if let Ok(item) = Item::read(&path) {
            items.push(item);
        }
    }
    items.sort_by_cached_key(|item| (sort_key(&item.name), item.name.clone()));
    Ok(items)
}
