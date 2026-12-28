use serde::Serialize;
use std::path::PathBuf;

use crate::error::{Code, Failure, Result};

/// Something in the trash, with what is needed to bring it back.
pub struct Trashed {
    /// Only read where the app itself can put things back.
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
    pub original: PathBuf,
    #[cfg(any(windows, target_os = "linux"))]
    item: trash::TrashItem,
}

#[derive(Serialize)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub from: String,
    /// Milliseconds since 1970.
    pub time: i64,
}

fn fail(path: &std::path::Path) -> impl Fn(trash::Error) -> Failure {
    let path = path.to_path_buf();
    move |e| match e {
        #[cfg(any(windows, target_os = "linux"))]
        trash::Error::RestoreCollision { path, .. } => {
            Failure::new(Code::Exists, &path, "something else is there now")
        }
        other => Failure::new(Code::NoTrash, &path, other),
    }
}

/// Moves to the trash and remembers how to undo it. The list is empty on macOS,
/// where the system does not tell where things went.
pub fn put(paths: &[PathBuf]) -> Result<Vec<Trashed>> {
    let first = paths.first().cloned().unwrap_or_default();
    #[cfg(any(windows, target_os = "linux"))]
    let before = all().map(|i| {
        i.into_iter()
            .map(|i| i.id)
            .collect::<std::collections::HashSet<_>>()
    });
    trash::delete_all(paths).map_err(fail(&first))?;
    #[cfg(any(windows, target_os = "linux"))]
    {
        let before = before?;
        return Ok(all()?
            .into_iter()
            .filter(|i| !before.contains(&i.id) && paths.contains(&i.original_path()))
            .map(|item| Trashed {
                original: item.original_path(),
                item,
            })
            .collect());
    }
    #[allow(unreachable_code)]
    Ok(Vec::new())
}

#[cfg(any(windows, target_os = "linux"))]
mod known {
    use super::*;
    use std::path::Path;

    pub fn all() -> Result<Vec<trash::TrashItem>> {
        trash::os_limited::list().map_err(fail(Path::new("")))
    }

    pub fn put_back(items: Vec<Trashed>) -> Result<Vec<PathBuf>> {
        let originals = items.iter().map(|i| i.original.clone()).collect();
        trash::os_limited::restore_all(items.into_iter().map(|i| i.item))
            .map_err(fail(Path::new("")))?;
        Ok(originals)
    }

    fn picked(ids: &[String]) -> Result<Vec<trash::TrashItem>> {
        let mut items = all()?;
        items.retain(|i| ids.iter().any(|id| *id == i.id.to_string_lossy()));
        Ok(items)
    }

    pub fn list() -> Result<Vec<Listed>> {
        let mut items: Vec<Listed> = all()?
            .into_iter()
            .map(|i| Listed {
                id: i.id.to_string_lossy().into_owned(),
                name: i.name.to_string_lossy().into_owned(),
                from: i.original_parent.to_string_lossy().into_owned(),
                time: i.time_deleted * 1000,
            })
            .collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.time));
        Ok(items)
    }

    pub fn restore(ids: &[String]) -> Result<()> {
        trash::os_limited::restore_all(picked(ids)?).map_err(fail(Path::new("")))
    }

    /// Only what the window showed: something trashed meanwhile is kept.
    pub fn purge(ids: &[String]) -> Result<()> {
        for item in picked(ids)? {
            // Large folders on NTFS need more than one round, see `copy::remove_tree`.
            let mut rounds = 0;
            while let Err(e) = trash::os_limited::purge_all([&item]) {
                rounds += 1;
                if rounds == 20 {
                    return Err(fail(&item.original_path())(e));
                }
            }
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod known {
    use super::*;

    fn no<T>() -> Result<T> {
        let path = std::path::Path::new("");
        Err(Failure::new(
            Code::CannotUndo,
            path,
            "use the system's trash",
        ))
    }
    pub fn put_back(_: Vec<Trashed>) -> Result<Vec<PathBuf>> {
        no()
    }
    pub fn list() -> Result<Vec<Listed>> {
        no()
    }
    pub fn restore(_: &[String]) -> Result<()> {
        no()
    }
    pub fn purge(_: &[String]) -> Result<()> {
        no()
    }
}

pub use known::*;
