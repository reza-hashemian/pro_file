use std::fs;
use std::path::{Path, PathBuf};

/// Folders where disks usually appear that are no disk but contain files.
/// They are left when a program wrote to a disk that was not there, and they
/// fill up the system disk unnoticed.
pub fn strays(parents: &[PathBuf], mounts: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<_> = parents
        .iter()
        .flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| entry.path())
        .filter(|path| !mounts.iter().any(|m| m.starts_with(path)) && !is_empty(path))
        .collect();
    found.sort();
    found
}

fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).map_or(true, |mut entries| entries.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_with_files_that_are_not_mounted() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["disk/file", "empty", "stray/file"] {
            fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        let mounts = [dir.path().join("disk")];
        let found = strays(&[dir.path().into(), "/not/there".into()], &mounts);
        assert_eq!(found, [dir.path().join("stray")]);
    }
}
