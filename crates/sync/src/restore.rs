use pro_file_rules::has_library_list;
use serde::Serialize;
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
    let total = dest.index.records.len();
    let mut dirs = Vec::new();
    // Links wait until every file is in place, so nothing is written through one.
    let mut links = Vec::new();
    for (i, (path, record)) in dest.index.records.iter().enumerate() {
        on_progress(i, total);
        let Some(rel) = original(path) else {
            report
                .issues
                .push(Issue::new(path, IssueKind::Io, "unsafe name, skipped"));
            continue;
        };
        let target = to.join(rel);
        match record {
            Record::Dir { mode } => {
                fs::create_dir_all(&target).map_err(Error::io(&target))?;
                dirs.push((target, *mode));
            }
            Record::Link {
                target: points_to,
                to_dir,
                ..
            } => links.push((path, target, points_to, *to_dir)),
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
    for (path, at, points_to, to_dir) in links {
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
        let folder = to.join(&rel);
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
