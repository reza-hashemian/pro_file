use pro_file_rules::has_library_list;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::copy::{copy_to_temp, hash_file, make_link, set_mode};
use crate::index::Record;
use crate::seal::unseal;
use crate::setup::{Setup, read_environments, setup_steps};
use crate::worker::{JobError, Worker};
use crate::{Destination, Error, Issue, IssueKind, Key, Refusal, names};

#[derive(Debug, Default, Serialize)]
pub struct RestoreReport {
    pub files: usize,
    pub links: usize,
    /// How many lists of libraries were put back next to their projects.
    pub environments: usize,
    /// What to run to install the libraries that are not in the backup.
    pub setup: Vec<Setup>,
    pub issues: Vec<Issue>,
}

#[derive(Debug, Default, Serialize)]
pub struct VerifyReport {
    pub good: usize,
    /// Stored before their hash was known, so there is nothing to compare with.
    pub without_hash: usize,
    pub issues: Vec<Issue>,
}

fn issue(path: &str, error: &JobError) -> Issue {
    let kind = match error {
        JobError::Stalled => IssueKind::Stalled,
        JobError::Io(e) if e.kind() == io::ErrorKind::NotFound => IssueKind::Missing,
        _ => IssueKind::Io,
    };
    Issue::new(path, kind, error)
}

fn unsafe_name(path: &str) -> Issue {
    Issue::new(path, IssueKind::Io, "unsafe name, skipped")
}

fn name_taken(path: &str, rel: &Path) -> Issue {
    let message = format!(
        "restored as {}, since this disk holds its name for the same as another one",
        rel.display()
    );
    Issue::new(path, IssueKind::NameTaken, message)
}

/// Where a stored path goes. Windows keeps the safe spelling, it has no other.
fn original(path: &str) -> Option<PathBuf> {
    if path.is_empty() {
        return Some(PathBuf::new());
    }
    let decoded = names::decode_path(path)?;
    Some(if cfg!(windows) {
        path.split('/').collect()
    } else {
        decoded
    })
}

/// Decides where everything goes. Two names that the disk in front of us holds
/// for the same one, such as `README` and `Readme` on a Mac, both get a place.
struct Places<F> {
    is_taken: F,
    /// Stored folders and where they went.
    folders: HashMap<String, PathBuf>,
}

impl<F: Fn(&Path) -> bool> Places<F> {
    fn new(is_taken: F) -> Self {
        Self {
            is_taken,
            folders: HashMap::new(),
        }
    }

    /// The place below the new root, and whether the name had to change.
    /// Folders have to be asked for before what is in them.
    fn find(&mut self, stored: &str, is_dir: bool) -> Option<(PathBuf, bool)> {
        let wanted = original(stored)?;
        let above = stored.rsplit_once('/').map_or("", |(above, _)| above);
        let mut rel = match (self.folders.get(above), wanted.file_name()) {
            (Some(folder), Some(name)) => folder.join(name),
            _ => wanted,
        };
        let mut changed = false;
        if let Some(name) = rel.file_name().map(ToOwned::to_owned) {
            for variant in 1..=64 {
                if !(self.is_taken)(&rel) {
                    break;
                }
                rel.set_file_name(names::encode_variant(&name, variant));
                changed = true;
            }
        }
        if is_dir {
            self.folders.insert(stored.to_owned(), rel.clone());
        }
        Some((rel, changed))
    }
}

/// Rebuilds the source in `to`, which must be empty or missing.
pub fn restore(
    dest: &Destination,
    to: &Path,
    key: Option<Key>,
    worker: &mut Worker,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<RestoreReport, Error> {
    if key.is_none() && dest.is_locked() {
        return Err(Error::Refused(
            Refusal::Locked,
            "some files are encrypted, so the password is needed".into(),
        ));
    }
    if to.exists() && fs::read_dir(to).map_err(Error::io(to))?.next().is_some() {
        return Err(Error::Refused(
            Refusal::NotEmpty,
            format!(
                "{} is not empty. Restore into a new folder so nothing gets overwritten",
                to.display()
            ),
        ));
    }
    fs::create_dir_all(to).map_err(Error::io(to))?;
    let (inside, root) = (
        to.canonicalize().map_err(Error::io(to))?,
        dest.root.canonicalize().map_err(Error::io(&dest.root))?,
    );
    if inside.starts_with(&root) {
        return Err(Error::Refused(
            Refusal::InsideBackup,
            "cannot restore into the backup itself".into(),
        ));
    }

    let key = key.map(Arc::new);
    let mut report = RestoreReport::default();
    let mut places = Places::new(|rel: &Path| to.join(rel).symlink_metadata().is_ok());
    let total = dest.index.records.len();
    let mut dirs = Vec::new();
    // Links wait until every file is in place, so nothing is written through one.
    let mut links = Vec::new();
    for (i, (path, record)) in dest.index.records.iter().enumerate() {
        on_progress(i, total);
        if let Record::Link {
            target: points_to,
            to_dir,
            ..
        } = record
        {
            links.push((path, points_to, *to_dir));
            continue;
        }
        let is_dir = matches!(record, Record::Dir { .. });
        let Some((rel, changed)) = places.find(path, is_dir) else {
            report.issues.push(unsafe_name(path));
            continue;
        };
        if changed {
            report.issues.push(name_taken(path, &rel));
        }
        let target = to.join(rel);
        match record {
            Record::Dir { mode } => {
                fs::create_dir_all(&target).map_err(Error::io(&target))?;
                dirs.push((target, *mode));
            }
            Record::Link { .. } => {}
            Record::File {
                mode, hash, sealed, ..
            } => {
                let from = dest.root.join(path);
                let out = target.clone();
                let (key, sealed) = (key.clone(), sealed.clone());
                let done = worker.run(move |token| match (sealed, key) {
                    (Some(sealed), Some(key)) => {
                        unseal(&from, &out, &key, sealed.mtime_ns, token).map(|()| None)
                    }
                    _ => copy_to_temp(&from, &out, token).map(|copied| Some(copied.hash)),
                });
                match done {
                    Ok(found) => {
                        set_mode(&target, *mode);
                        report.files += 1;
                        // Damage in an encrypted file is an error of its own.
                        if found.is_some() && hash.is_some() && found != *hash {
                            report.issues.push(Issue::new(
                                path,
                                IssueKind::Damaged,
                                "restored, but its content differs from what was backed up",
                            ));
                        }
                    }
                    Err(error) => {
                        report.issues.push(issue(path, &error));
                        worker.check_alive(path)?;
                    }
                }
            }
        }
    }
    for (path, points_to, to_dir) in links {
        let Some((rel, changed)) = places.find(path, false) else {
            report.issues.push(unsafe_name(path));
            continue;
        };
        if changed {
            report.issues.push(name_taken(path, &rel));
        }
        let at = to.join(rel);
        let made = names::unescape_text(points_to)
            .ok_or_else(|| io::Error::other("unusable link target"))
            .and_then(|raw| make_link(&raw, &at, to_dir));
        match made {
            Ok(()) => report.links += 1,
            Err(e) => report.issues.push(Issue::new(
                path,
                IssueKind::Io,
                format!("link to \"{points_to}\" could not be created: {e}"),
            )),
        }
    }
    let mut names: Vec<String> = Vec::new();
    for (path, record) in &dest.index.records {
        if let (Record::File { .. }, Some(rel)) = (record, original(path)) {
            let parts: Vec<_> = rel.iter().map(|p| p.to_string_lossy()).collect();
            names.push(parts.join("/"));
        }
    }
    for (project, libraries) in read_environments(&dest.state) {
        let is_dir = matches!(dest.index.records.get(&project), Some(Record::Dir { .. }));
        let Some(rel) = original(&project).filter(|_| is_dir || project.is_empty()) else {
            continue;
        };
        let folder = to.join(places.folders.get(&project).unwrap_or(&rel));
        if !has_library_list(&folder) {
            let list = folder.join("requirements.txt");
            fs::write(&list, libraries).map_err(Error::io(&list))?;
            report.environments += 1;
            let parts: Vec<_> = rel.iter().map(|p| p.to_string_lossy()).collect();
            names.push(
                [&parts[..], &["requirements.txt".into()]]
                    .concat()
                    .join("/"),
            );
        }
    }
    report.setup = setup_steps(names.iter().map(String::as_str));
    // Last and deepest first: a read-only folder would refuse its own files.
    for (dir, mode) in dirs.into_iter().rev() {
        set_mode(&dir, mode);
    }
    Ok(report)
}

/// Reads the whole backup again and compares it with the recorded hashes.
pub fn verify(
    dest: &Destination,
    worker: &mut Worker,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<VerifyReport, Error> {
    let mut report = VerifyReport::default();
    let total = dest.index.records.len();
    for (i, (path, record)) in dest.index.records.iter().enumerate() {
        on_progress(i, total);
        let Record::File { hash, .. } = record else {
            continue;
        };
        let Some(expected) = hash else {
            report.without_hash += 1;
            continue;
        };
        let file = dest.root.join(path);
        match worker.run(move |token| hash_file(&file, token)) {
            Ok(found) if found == *expected => report.good += 1,
            Ok(_) => report.issues.push(Issue::new(
                path,
                IssueKind::Damaged,
                "content differs from what was backed up",
            )),
            Err(error) => {
                report.issues.push(issue(path, &error));
                worker.check_alive(path)?;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows keeps the spelling of the backup, where no two names clash.
    #[cfg(not(windows))]
    #[test]
    fn names_that_differ_in_case_both_get_a_place() {
        use std::cell::RefCell;
        use std::collections::HashSet;

        // A disk like that of a Mac.
        let disk = RefCell::new(HashSet::new());
        let fold = |p: &Path| p.to_string_lossy().to_lowercase();
        let mut places = Places::new(|p: &Path| disk.borrow().contains(&fold(p)));
        let mut put = |stored: &str, is_dir| {
            let (rel, changed) = places.find(stored, is_dir).unwrap();
            assert!(disk.borrow_mut().insert(fold(&rel)), "{stored} overwrites");
            (rel.to_string_lossy().replace('\\', "/"), changed)
        };
        // In the order of the index; a backup spells the second one with `%`.
        assert!(!put("%53rc", true).1);
        let (second, changed) = put("src", true);
        assert!(changed);
        assert_eq!(put("src/a.txt", false), (format!("{second}/a.txt"), false));
        assert_eq!(put("README", false), ("README".into(), false));
        assert!(put("Readme", false).1);
        assert!(put("readme", false).1);
    }

    /// A backup made on Linux, restored here. On a Mac the two names clash.
    #[test]
    fn both_files_come_back_on_any_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (source, root) = (dir.path().join("source"), dir.path().join("backup"));
        fs::create_dir(&source).unwrap();
        fs::create_dir(&root).unwrap();
        let text = format!(
            "name='t'\nsource='{}'\n[destination]\npath='{}'\n",
            source.display(),
            root.display()
        );
        Destination::init(&pro_file_rules::Config::parse(&text).unwrap()).unwrap();
        let mut dest = Destination::open_existing(&root).unwrap();
        for (stored, text) in [("%52eadme", "second"), ("README", "first")] {
            fs::write(root.join(stored), text).unwrap();
            let record = Record::File {
                size: text.len() as u64,
                mtime_ns: 0,
                mode: None,
                hash: None,
                sample: None,
                sealed: None,
            };
            dest.index.records.insert(stored.into(), record);
        }
        let back = dir.path().join("back");
        let mut worker = Worker::new(std::time::Duration::from_secs(5));
        let report = restore(&dest, &back, None, &mut worker, &mut |_, _| {}).unwrap();
        assert_eq!(report.files, 2, "{:?}", report.issues);
        assert!(report.issues.iter().all(|i| i.kind == IssueKind::NameTaken));
        let files = fs::read_dir(&back).unwrap().flatten();
        let mut texts: Vec<_> = files
            .map(|e| fs::read_to_string(e.path()).unwrap())
            .collect();
        texts.sort();
        assert_eq!(texts, ["first", "second"]);
    }
}
