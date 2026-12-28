use pro_file_rules::{GoneFromSource, Replaced, Rules};
use serde::Serialize;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::copy::{copy_to_temp, flush_disk, make_link, mtime_ns, remove_tree, set_mode};
use crate::index::Record;
use crate::plan::{Action, Plan, Step};
use crate::scan::EntryKind;
use crate::seal::{Lock, is_sealed, open_lock, seal_to_temp};
use crate::setup::{read_environments, write_environments};
use crate::worker::{JobError, Worker};
use crate::{Destination, Error, Issue, IssueKind, Refusal, names, time};

const SAVE_EVERY_FILES: usize = 500;
const SAVE_EVERY_BYTES: u64 = 256 << 20;
/// Flushing a slow USB disk can take minutes and shows no progress meanwhile.
const FLUSH_LIMIT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy)]
pub struct Event<'a> {
    pub path: &'a Path,
    pub done: usize,
    pub total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub copied: usize,
    pub copied_bytes: u64,
    /// Of `copied`, how many had an older version that was kept or overwritten.
    pub replaced: usize,
    pub links: usize,
    pub archived: usize,
    /// Renamed or moved in the source, so moved here instead of copied.
    pub moved: usize,
    pub same: usize,
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn is_complete(&self) -> bool {
        self.issues.iter().all(|i| i.kind.is_note())
    }
}

struct Run<'a> {
    dest: &'a mut Destination,
    worker: &'a mut Worker,
    /// `versions/<stamp>` and `archive/<stamp>` of this run.
    versions: PathBuf,
    archive: PathBuf,
    lock: Option<Lock>,
    /// The run before this one was cut off.
    distrust: bool,
    report: Report,
    unsaved_files: usize,
    unsaved_bytes: u64,
}

pub fn execute(
    plan: &Plan,
    rules: &Rules,
    dest: &mut Destination,
    worker: &mut Worker,
    on_event: &mut dyn FnMut(Event),
) -> Result<Report, Error> {
    if let Some(blocked) = &plan.blocked {
        return Err(Error::Refused(Refusal::Blocked, blocked.to_string()));
    }
    let safety = &rules.config().safety;
    let source = &rules.config().source;
    let (versions, archive) = new_run_folders(&dest.state);
    let distrust = dest.index.unfinished;
    let encrypt = &rules.config().encrypt;
    let lock = match encrypt.patterns.is_empty() {
        true => None,
        false => Some(open_lock(&dest.state, encrypt.key.as_deref())?),
    };
    dest.index.mark_unfinished(true)?;
    let mut run = Run {
        lock,
        distrust,
        dest,
        worker,
        versions,
        archive,
        report: Report {
            issues: plan.issues.clone(),
            ..Report::default()
        },
        unsaved_files: 0,
        unsaved_bytes: 0,
    };

    let mut failed_dirs: Vec<String> = Vec::new();
    let mut bytes_done = 0;
    for (i, step) in plan.steps.iter().enumerate() {
        on_event(Event {
            path: &step.entry.rel,
            done: i,
            total: plan.steps.len(),
            bytes_done,
            bytes_total: plan.copy_bytes,
        });
        // Its folder is not what the plan expects, maybe even a link to elsewhere.
        if failed_dirs.iter().any(|d| step.entry.dest.starts_with(d)) {
            continue;
        }
        if let Err(error) = run.step(source, step, safety.replaced) {
            if matches!(step.entry.kind, EntryKind::Dir { .. }) {
                failed_dirs.push(format!("{}/", step.entry.dest));
            }
            run.failed(&step.entry.rel, error)?;
        }
        if let (Action::Copy { .. }, EntryKind::File { size, .. }) =
            (&step.action, &step.entry.kind)
        {
            bytes_done += size;
        }
        run.save_sometimes()?;
    }

    // Deepest first, so folders are empty by the time they are removed.
    for gone in plan.gone.iter().rev() {
        if let Err(error) = run.gone(&gone.dest, safety.gone_from_src) {
            run.failed(Path::new(&gone.dest), error)?;
        }
        run.save_sometimes()?;
    }
    run.seal_old_versions(rules)?;
    if !plan.environments.is_empty() {
        let state = &run.dest.state;
        let mut all = read_environments(state);
        all.extend(plan.environments.clone());
        // A deleted environment keeps its list for as long as its project is here.
        all.retain(|p, _| p.is_empty() || run.dest.index.records.contains_key(p));
        write_environments(state, &all)?;
    }
    // An empty path: only the slow flush is left.
    on_event(Event {
        path: Path::new(""),
        done: plan.steps.len(),
        total: plan.steps.len(),
        bytes_done,
        bytes_total: plan.copy_bytes,
    });
    run.save()?;
    run.dest.index.mark_unfinished(false)?;
    if run.report.is_complete() && safety.keep_days > 0 {
        prune(&run.dest.state, safety.keep_days, SystemTime::now());
    }
    Ok(run.report)
}

fn new_run_folders(state: &Path) -> (PathBuf, PathBuf) {
    let mut now = SystemTime::now();
    loop {
        let stamp = time::stamp(now);
        let pair = (
            state.join("versions").join(&stamp),
            state.join("archive").join(&stamp),
        );
        if !pair.0.exists() && !pair.1.exists() {
            return pair;
        }
        now += Duration::from_secs(1);
    }
}

/// Moves `from` to `to`, creating the folders above it.
fn move_aside(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(from, to)
}

fn exists(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

impl Run<'_> {
    fn step(&mut self, source: &Path, step: &Step, replaced: Replaced) -> Result<(), JobError> {
        let dest_path = &step.entry.dest;
        let target = self.dest.root.join(dest_path);
        let old = self.versions.join(dest_path);
        if step.displace {
            let (target, old) = (target.clone(), old.clone());
            self.worker.run(move |_| move_aside(&target, &old))?;
            self.dest.index.remove_tree(dest_path);
        }
        match (&step.action, &step.entry.kind) {
            (Action::Same { learned }, kind) => {
                if let Some(record) = learned {
                    self.dest.index.set(dest_path, record.clone());
                }
                self.report.same += usize::from(matches!(kind, EntryKind::File { .. }));
            }
            (Action::MakeDir, EntryKind::Dir { mode }) => {
                self.worker.run(move |_| fs::create_dir(&target))?;
                self.dest.index.set(dest_path, Record::Dir { mode: *mode });
            }
            (Action::Move { from }, EntryKind::File { mode, .. }) => {
                let gone = || JobError::Io(io::Error::other("the stored copy is gone"));
                let records = &self.dest.index.records;
                let mut record = records.get(from).cloned().ok_or_else(gone)?;
                if let Record::File { mode: old, .. } = &mut record {
                    *old = *mode;
                }
                let (stored, mode) = (self.dest.root.join(from), *mode);
                self.worker.run(move |token| {
                    token.commit(|| {
                        if exists(&target)? {
                            return Err(ErrorKind::AlreadyExists.into());
                        }
                        fs::rename(&stored, &target)?;
                        set_mode(&target, mode);
                        Ok(())
                    })
                })?;
                self.dest.index.remove(from);
                self.dest.index.set(dest_path, record);
                self.report.moved += 1;
            }
            (Action::RecordLink, EntryKind::Link { target, to_dir }) => {
                let record = Record::Link {
                    target: target.clone(),
                    to_dir: *to_dir,
                    created: false,
                };
                self.dest.index.set(dest_path, record);
                self.report.links += 1;
            }
            (Action::Link, EntryKind::Link { target: to, to_dir }) => {
                let raw = names::unescape_text(to)
                    .ok_or_else(|| JobError::Io(io::Error::other("unusable link target")))?;
                let to_dir = *to_dir;
                self.worker.run(move |token| {
                    token.commit(|| {
                        if exists(&target)? {
                            move_aside(&target, &old)?;
                        }
                        make_link(&raw, &target, to_dir)
                    })
                })?;
                let record = Record::Link {
                    target: to.clone(),
                    to_dir,
                    created: true,
                };
                self.dest.index.set(dest_path, record);
                self.report.links += 1;
            }
            (Action::Copy { .. }, EntryKind::File { mode, seal, .. }) => {
                let lock = self.lock.clone().filter(|_| *seal);
                if *seal && lock.is_none() {
                    return Err(JobError::Io(io::Error::other("no key to encrypt with")));
                }
                let from = source.join(&step.entry.rel);
                let tmp = self.dest.state.join("tmp").join(format!(
                    "{}.part",
                    self.report.copied + self.report.issues.len()
                ));
                let (copied, sealed, stored_time, had_old) = self.worker.run(move |token| {
                    let (copied, sealed) = match &lock {
                        Some(lock) => {
                            let (copied, sealed) = seal_to_temp(&from, &tmp, lock, token)?;
                            (copied, Some(sealed))
                        }
                        None => (copy_to_temp(&from, &tmp, token)?, None),
                    };
                    let had_old = token.commit(|| {
                        let had_old = exists(&target)?;
                        let keep_old = had_old && replaced == Replaced::Versions;
                        if keep_old {
                            move_aside(&target, &old)?;
                        }
                        fs::rename(&tmp, &target).inspect_err(|_| {
                            let _ = fs::remove_file(&tmp);
                            if keep_old {
                                let _ = fs::rename(&old, &target);
                            }
                        })?;
                        Ok(had_old)
                    })?;
                    let time = mtime_ns(&target.symlink_metadata()?);
                    Ok((copied, sealed, time, had_old))
                })?;
                self.report.copied += 1;
                self.report.copied_bytes += copied.size;
                self.report.replaced += usize::from(had_old || step.displace);
                self.unsaved_bytes += copied.size;
                let record = Record::File {
                    size: copied.size,
                    mtime_ns: stored_time,
                    mode: *mode,
                    hash: Some(copied.hash),
                    sample: None,
                    sealed,
                };
                self.dest.index.set(dest_path, record);
            }
            (action, kind) => unreachable!("{action:?} for {kind:?}"),
        }
        self.unsaved_files += 1;
        Ok(())
    }

    fn gone(&mut self, dest_path: &str, policy: GoneFromSource) -> Result<(), JobError> {
        // It may have been below something that was displaced earlier in this run.
        let Some(record) = self.dest.index.records.get(dest_path).cloned() else {
            return Ok(());
        };
        let target = self.dest.root.join(dest_path);
        let to = self.archive.join(dest_path);
        let moved = self.worker.run(move |_| {
            if matches!(record, Record::Link { created: false, .. }) || !exists(&target)? {
                return Ok(false);
            }
            match record {
                // Fails if something we do not know is inside; then the folder stays.
                Record::Dir { .. } => {
                    let _ = fs::remove_dir(&target);
                    return Ok(false);
                }
                _ if policy == GoneFromSource::Delete => fs::remove_file(&target)?,
                _ => move_aside(&target, &to)?,
            }
            Ok(true)
        })?;
        self.report.archived += usize::from(moved);
        self.dest.index.remove(dest_path);
        self.unsaved_files += 1;
        Ok(())
    }

    /// Older copies from before the encryption would give the secrets away.
    fn seal_old_versions(&mut self, rules: &Rules) -> Result<(), Error> {
        let Some(lock) = self.lock.clone() else {
            return Ok(());
        };
        let state = self.dest.state.clone();
        let mut open = Vec::new();
        for kind in ["versions", "archive"] {
            let runs = fs::read_dir(state.join(kind)).into_iter().flatten();
            for run in runs.flatten().map(|r| r.path()) {
                let mut stack = vec![run.clone()];
                while let Some(dir) = stack.pop() {
                    for item in fs::read_dir(&dir).into_iter().flatten().flatten() {
                        let path = item.path();
                        let Ok(what) = item.file_type() else { continue };
                        if what.is_dir() {
                            stack.push(path);
                        } else if what.is_file()
                            && let Ok(rel) = path.strip_prefix(&run)
                            && let Some(rel) = names::decode_path(&rel.to_string_lossy())
                            && rules.seals(&rel)
                        {
                            open.push(path);
                        }
                    }
                }
            }
        }
        let tmp = state.join("tmp").join("old.part");
        for path in open {
            let (lock, tmp, at) = (lock.clone(), tmp.clone(), path.clone());
            let done = self.worker.run(move |token| {
                if is_sealed(&at)? {
                    return Ok(());
                }
                seal_to_temp(&at, &tmp, &lock, token)?;
                fs::rename(&tmp, &at)
            });
            if let Err(error) = done {
                self.failed(&path, error)?;
            }
        }
        Ok(())
    }

    /// Notes the problem, or ends the run if the destination itself is failing.
    fn failed(&mut self, rel: &Path, error: JobError) -> Result<(), Error> {
        if matches!(error, JobError::Cancelled) {
            // A cancel leaves nothing half done, so the next run may trust it all.
            self.save()?;
            self.dest.index.mark_unfinished(self.distrust)?;
            return Err(Error::Cancelled);
        }
        if let JobError::Io(e) = &error {
            let hopeless = matches!(
                e.kind(),
                ErrorKind::StorageFull | ErrorKind::ReadOnlyFilesystem | ErrorKind::QuotaExceeded
            );
            let missing = !self.dest.state.join("state.json").exists();
            if hopeless || missing {
                let message = e.to_string();
                if !missing {
                    // Keep what is already done; the reason to stop matters more.
                    let _ = self.save();
                }
                return Err(Error::DestinationLost(message));
            }
        }
        let kind = match &error {
            JobError::Stalled => IssueKind::Stalled,
            JobError::Io(e) if e.kind() == ErrorKind::ResourceBusy => IssueKind::Changing,
            _ => IssueKind::Io,
        };
        self.report.issues.push(Issue::new(rel, kind, error));
        self.worker.check_alive(rel)
    }

    fn save_sometimes(&mut self) -> Result<(), Error> {
        if self.unsaved_files >= SAVE_EVERY_FILES || self.unsaved_bytes >= SAVE_EVERY_BYTES {
            self.save()?;
        }
        Ok(())
    }

    /// Files first, then the index. The index never claims more than the disk holds.
    fn save(&mut self) -> Result<(), Error> {
        let root = self.dest.root.clone();
        self.worker
            .run_for(FLUSH_LIMIT, move |_| flush_disk(&root))
            .map_err(|e| Error::DestinationLost(e.to_string()))?;
        self.dest.index.save()?;
        (self.unsaved_files, self.unsaved_bytes) = (0, 0);
        Ok(())
    }
}

/// Removes versions and archives older than `days`. Only folders whose name is
/// one of our time stamps are touched.
fn prune(state: &Path, days: u32, now: SystemTime) {
    let Some(limit) = now.checked_sub(Duration::from_secs(u64::from(days) * 86_400)) else {
        return;
    };
    let limit = time::stamp(limit);
    for kind in ["versions", "archive"] {
        for item in fs::read_dir(state.join(kind))
            .into_iter()
            .flatten()
            .flatten()
        {
            let old = item
                .file_name()
                .to_str()
                .is_some_and(|name| time::is_stamp(name) && name < limit.as_str());
            if old && item.file_type().is_ok_and(|t| t.is_dir()) {
                let _ = remove_tree(&item.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_removes_only_old_stamps() {
        let dir = tempfile::tempdir().unwrap();
        let now = time::from_ns(1_798_467_780_000_000_000); // 2026-12-28
        for name in ["20261101T000000Z", "20261215T000000Z", "my-folder"] {
            fs::create_dir_all(dir.path().join("versions").join(name).join("x")).unwrap();
        }
        prune(dir.path(), 30, now);
        let left = |n: &str| dir.path().join("versions").join(n).exists();
        assert!(!left("20261101T000000Z"));
        assert!(left("20261215T000000Z") && left("my-folder"));
    }
}
