use pro_file_rules::{
    GoneFromSource, LinkPolicy, Method, Rebuildable, Rules, Why, has_library_list,
    installed_libraries,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::copy::{hash_file, mtime_ns, sample_file};
use crate::index::Record;
use crate::scan::{Entry, EntryKind, Excluded, scan};
use crate::seal::open_lock;
use crate::setup::{Environments, read_environments};
use crate::worker::{JobError, Token, Worker};
use crate::{Destination, Error, Issue, IssueKind, names};

/// FAT stores times in steps of two seconds.
const TIME_SLACK_NS: i64 = 2_000_000_000;

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Read and compare every file on both sides, whatever the rules say.
    pub full: bool,
    pub allow_mass_removal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    New,
    Size,
    Time,
    Content,
    /// The source is unchanged, but the stored copy no longer matches its hash.
    Damaged,
    /// The stored copy could not be read.
    Unreadable,
    /// Stored readable until now, encrypted from now on.
    Unsealed,
    /// A file became a folder, a link, or the other way round.
    KindChanged,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum Action {
    Same {
        #[serde(skip)]
        learned: Option<Record>,
    },
    MakeDir,
    Copy {
        reason: Reason,
    },
    /// Only the name or the folder changed: the stored copy moves along.
    Move {
        from: String,
    },
    Link,
    RecordLink,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    #[serde(flatten)]
    pub entry: Entry,
    #[serde(flatten)]
    pub action: Action,
    /// Something of another kind is in the way and moves to `versions` first.
    pub displace: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Gone {
    pub dest: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "blocked", rename_all = "kebab-case")]
pub enum Blocked {
    EmptySource { known: usize },
    MassRemoval { gone: usize, known: usize },
    NoSpace { needed: u64, free: u64 },
}

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptySource { known } => write!(
                f,
                "the source is empty, but the last backup had {known} files. Is its disk connected?"
            ),
            Self::MassRemoval { gone, known } => write!(
                f,
                "{gone} of {known} files disappeared from the source. If that is right, use --allow-mass-removal"
            ),
            Self::NoSpace { needed, free } => write!(
                f,
                "not enough space: {needed} bytes needed, {free} bytes free"
            ),
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub gone: Vec<Gone>,
    pub excluded: Vec<Excluded>,
    pub issues: Vec<Issue>,
    pub blocked: Option<Blocked>,
    /// In the backup and still in the source, but the rules now leave them out.
    /// They stay as they are.
    pub kept_despite_rules: usize,
    pub copy_files: usize,
    pub copy_bytes: u64,
    pub same_files: usize,
    pub moved_files: usize,
    /// Lists of libraries that are new or changed since the last backup.
    pub environments: Environments,
}

impl Plan {
    pub fn is_up_to_date(&self) -> bool {
        self.gone.is_empty()
            && self.environments.is_empty()
            && self
                .steps
                .iter()
                .all(|s| matches!(s.action, Action::Same { .. }))
    }
}

struct Planner<'a> {
    dest: &'a Destination,
    worker: &'a mut Worker,
    options: &'a Options,
    source: PathBuf,
    issues: Vec<Issue>,
}

pub fn plan(
    rules: &Arc<Rules>,
    dest: &Destination,
    worker: &mut Worker,
    options: &Options,
    on_progress: &mut dyn FnMut(usize, usize),
) -> Result<Plan, Error> {
    let config = rules.config();
    if !config.encrypt.patterns.is_empty() {
        open_lock(&dest.state, config.encrypt.key.as_deref())?;
    }
    let found = scan(rules, &dest.caps, worker)?;
    let mut planner = Planner {
        dest,
        worker,
        options,
        source: config.source.clone(),
        issues: found.issues,
    };
    planner.note_same_disk();

    let environments = planner.environments(&found.entries, &found.excluded)?;
    let mut out = Plan {
        environments,
        excluded: found.excluded,
        ..Plan::default()
    };
    let policy = if dest.caps.links {
        config.links.supported
    } else {
        match config.links.unsupported {
            LinkPolicy::Skip => LinkPolicy::Skip,
            _ => LinkPolicy::Record,
        }
    };
    let planned: HashSet<String> = found.entries.iter().map(|e| e.dest.clone()).collect();
    // Folders that do not exist yet or get replaced: nothing below them to compare with.
    let mut fresh: HashSet<String> = HashSet::new();
    let mut displaced: Vec<String> = Vec::new();
    let total = found.entries.len();

    for (i, entry) in found.entries.into_iter().enumerate() {
        on_progress(i, total);
        let parent = entry.dest.rsplit_once('/').map(|(p, _)| p);
        let existing = if parent.is_some_and(|p| fresh.contains(p)) {
            None
        } else {
            match planner.stat(&dest.root.join(&entry.dest)) {
                Ok(meta) => meta,
                Err(error) => {
                    planner.report(&entry.rel, error)?;
                    continue;
                }
            }
        };
        let same_kind = existing.as_ref().is_none_or(|meta| match entry.kind {
            EntryKind::Dir { .. } => meta.is_dir(),
            EntryKind::File { .. } => meta.is_file(),
            EntryKind::Link { .. } => meta.is_symlink(),
        });
        let action = match &entry.kind {
            EntryKind::Dir { mode } => {
                let record = Record::Dir { mode: *mode };
                if existing.is_some() && same_kind {
                    planner.same(&entry.dest, record)
                } else {
                    fresh.insert(entry.dest.clone());
                    Action::MakeDir
                }
            }
            EntryKind::File { size, .. } => {
                let action = match &existing {
                    None => Action::Copy {
                        reason: Reason::New,
                    },
                    Some(_) if !same_kind => Action::Copy {
                        reason: Reason::KindChanged,
                    },
                    Some(meta) => match planner.compare(&entry, meta)? {
                        Some(action) => action,
                        None => continue,
                    },
                };
                if let Action::Copy { .. } = action {
                    out.copy_files += 1;
                    out.copy_bytes += size;
                } else {
                    out.same_files += 1;
                }
                action
            }
            EntryKind::Link { target, to_dir } => match policy {
                LinkPolicy::Skip => continue,
                LinkPolicy::Record => {
                    let record = Record::Link {
                        target: target.clone(),
                        to_dir: *to_dir,
                        created: false,
                    };
                    if dest.index.records.get(&entry.dest) == Some(&record) {
                        Action::Same { learned: None }
                    } else {
                        Action::RecordLink
                    }
                }
                LinkPolicy::Keep => {
                    let current = existing
                        .as_ref()
                        .filter(|_| same_kind)
                        .and_then(|_| std::fs::read_link(dest.root.join(&entry.dest)).ok());
                    if current.is_some_and(|t| names::escape_text(t.as_os_str()) == *target) {
                        let record = Record::Link {
                            target: target.clone(),
                            to_dir: *to_dir,
                            created: true,
                        };
                        planner.same(&entry.dest, record)
                    } else {
                        Action::Link
                    }
                }
            },
        };
        let displace = !same_kind && action != Action::RecordLink;
        if displace {
            displaced.push(format!("{}/", entry.dest));
        }
        out.steps.push(Step {
            entry,
            action,
            displace,
        });
    }

    let is_file = |r: &Record| !matches!(r, Record::Dir { .. });
    let known = dest.index.records.values().filter(|r| is_file(r)).count();
    let lowercase: HashSet<String> = if dest.caps.case_sensitive {
        HashSet::new()
    } else {
        planned.iter().map(|p| p.to_lowercase()).collect()
    };
    let mut gone_files = 0;
    for (path, record) in &dest.index.records {
        // Same file under another spelling: on this disk there is only one of them.
        if planned.contains(path)
            || lowercase.contains(&path.to_lowercase())
            || displaced.iter().any(|d| path.starts_with(d.as_str()))
        {
            continue;
        }
        match planner.still_in_source(path)? {
            Some(true) => out.kept_despite_rules += usize::from(is_file(record)),
            // Unsure means not gone. A read error must never empty the backup.
            None => {}
            Some(false) => {
                gone_files += usize::from(is_file(record));
                out.gone.push(Gone {
                    dest: path.clone(),
                    is_dir: !is_file(record),
                });
            }
        }
    }

    if config.safety.gone_from_src != GoneFromSource::Leave {
        planner.find_moves(&mut out)?;
        gone_files -= out.moved_files;
    }
    if !options.allow_mass_removal && config.safety.gone_from_src != GoneFromSource::Leave {
        let has_files = out
            .steps
            .iter()
            .any(|s| !matches!(s.entry.kind, EntryKind::Dir { .. }));
        if !has_files && known > 0 {
            out.blocked = Some(Blocked::EmptySource { known });
        } else if gone_files > 20 && gone_files * 2 > known {
            out.blocked = Some(Blocked::MassRemoval {
                gone: gone_files,
                known,
            });
        }
    }
    if out.blocked.is_none() {
        let free = fs4::available_space(&dest.root).map_err(Error::io(&dest.root))?;
        if out.copy_bytes > free {
            out.blocked = Some(Blocked::NoSpace {
                needed: out.copy_bytes,
                free,
            });
        }
    }
    if config.safety.gone_from_src == GoneFromSource::Leave {
        out.gone.clear();
    }
    out.issues = planner.issues;
    Ok(out)
}

impl Planner<'_> {
    fn report(&mut self, rel: &Path, error: JobError) -> Result<(), Error> {
        let kind = match error {
            JobError::Stalled => IssueKind::Stalled,
            _ => IssueKind::Io,
        };
        self.issues.push(Issue::new(rel, kind, error));
        self.worker.check_alive(rel)
    }

    /// What is installed in environments that nobody has written down.
    fn environments(
        &mut self,
        entries: &[Entry],
        excluded: &[Excluded],
    ) -> Result<Environments, Error> {
        let stored = read_environments(&self.dest.state);
        let mut found = Environments::new();
        let kind = Rebuildable::PythonVenv;
        for item in excluded {
            if item.why != (Why::Rebuildable { kind }) {
                continue;
            }
            let project = item.rel.parent().unwrap_or(Path::new(""));
            let dest = if project.as_os_str().is_empty() {
                Some("")
            } else {
                let folder = entries.iter().find(|e| e.rel == project);
                folder.map(|e| e.dest.as_str())
            };
            // One list for each project, from its first environment.
            let Some(dest) = dest.filter(|d| !found.contains_key(*d)) else {
                continue;
            };
            let (venv, project) = (self.source.join(&item.rel), self.source.join(project));
            let list = self.worker.run(move |_| {
                let known = has_library_list(&project);
                Ok(if known {
                    None
                } else {
                    installed_libraries(&venv)
                })
            });
            self.worker.check_alive(&item.rel)?;
            if let Ok(Some(list)) = list {
                found.insert(dest.into(), list);
            }
        }
        found.retain(|project, list| stored.get(project) != Some(list));
        Ok(found)
    }

    /// Pairs new files with stored ones that are gone from the source. The
    /// content decides; size and time only save us from reading everything.
    fn find_moves(&mut self, out: &mut Plan) -> Result<(), Error> {
        let mut lost: HashMap<u64, Vec<(&str, i64, &str)>> = HashMap::new();
        for gone in &out.gone {
            if let Some(Record::File {
                size,
                mtime_ns,
                hash: Some(hash),
                ..
            }) = self.dest.index.records.get(&gone.dest)
                && *size > 0
            {
                let group = lost.entry(*size).or_default();
                group.push((&gone.dest, *mtime_ns, hash));
            }
        }
        if lost.is_empty() {
            return Ok(());
        }
        let mut moved = HashSet::new();
        for step in &mut out.steps {
            let new = Action::Copy {
                reason: Reason::New,
            };
            let EntryKind::File {
                size,
                mtime_ns,
                seal: false,
                ..
            } = step.entry.kind
            else {
                continue;
            };
            let Some(group) = lost.get_mut(&size).filter(|_| step.action == new) else {
                continue;
            };
            let same_time = |time: i64| (time - mtime_ns).abs() <= TIME_SLACK_NS;
            if !group.iter().any(|(_, time, _)| same_time(*time)) {
                continue;
            }
            let ours = self.read(self.source.join(&step.entry.rel), hash_file);
            self.worker.check_alive(&step.entry.rel)?;
            // Unreadable: the copy itself will say so.
            let Ok(ours) = ours else { continue };
            let Some(at) = group
                .iter()
                .position(|(_, time, hash)| same_time(*time) && *hash == ours)
            else {
                continue;
            };
            let (from, time, _) = group[at];
            let stored = self.stat(&self.dest.root.join(from));
            let untouched = stored.is_ok_and(|meta| {
                meta.is_some_and(|m| {
                    m.is_file() && m.len() == size && crate::copy::mtime_ns(&m) == time
                })
            });
            if untouched {
                group.swap_remove(at);
                moved.insert(from.to_owned());
                step.action = Action::Move { from: from.into() };
                out.copy_files -= 1;
                out.copy_bytes -= size;
                out.moved_files += 1;
            }
        }
        out.gone.retain(|g| !moved.contains(&g.dest));
        Ok(())
    }

    fn note_same_disk(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let device = |p: &Path| p.metadata().map(|m| m.dev()).ok();
            if device(&self.source) == device(&self.dest.root) {
                self.issues.push(Issue::new(
                    &self.dest.root,
                    IssueKind::SameDisk,
                    "source and destination are on the same disk, so this backup does not survive a disk failure",
                ));
            }
        }
    }

    fn stat(&mut self, path: &Path) -> Result<Option<std::fs::Metadata>, JobError> {
        let path = path.to_path_buf();
        self.worker.run(move |_| match path.symlink_metadata() {
            Ok(meta) => Ok(Some(meta)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        })
    }

    fn same(&self, dest: &str, record: Record) -> Action {
        let known = self.dest.index.records.get(dest);
        Action::Same {
            learned: (known != Some(&record)).then_some(record),
        }
    }

    fn read(
        &mut self,
        path: PathBuf,
        job: fn(&Path, &Token) -> std::io::Result<String>,
    ) -> Result<String, JobError> {
        self.worker.run(move |token| job(&path, token))
    }

    /// `None` means the source could not be read; the issue is already noted.
    fn compare(
        &mut self,
        entry: &Entry,
        stored: &std::fs::Metadata,
    ) -> Result<Option<Action>, Error> {
        let EntryKind::File {
            size,
            mtime_ns: time,
            mode,
            method,
            seal,
        } = entry.kind
        else {
            unreachable!("only called for files")
        };
        let copy = |reason| Ok(Some(Action::Copy { reason }));
        if seal {
            return self.compare_sealed(entry, stored).map(Some);
        }
        if stored.len() != size {
            return copy(Reason::Size);
        }
        // What the index knows counts only while the stored copy looks untouched.
        let stored_time = mtime_ns(stored);
        let (mut hash, mut sample) = (None, None);
        let mut trusted = false;
        if let Some(Record::File {
            size: s,
            mtime_ns: t,
            hash: h,
            sample: p,
            ..
        }) = self.dest.index.records.get(&entry.dest)
            && (*s, *t) == (size, stored_time)
        {
            trusted = true;
            (hash, sample) = (h.clone(), p.clone());
        }
        let method = if self.options.full || (self.dest.index.unfinished && !trusted) {
            Method::Hash
        } else {
            method
        };
        let source = self.source.join(&entry.rel);
        let target = self.dest.root.join(&entry.dest);
        match method {
            Method::Size | Method::Skip => {}
            Method::SizeMtime => {
                if (time - stored_time).abs() > TIME_SLACK_NS {
                    return copy(Reason::Time);
                }
            }
            Method::Hash | Method::Sample => {
                let (job, known) = if method == Method::Hash {
                    (hash_file as fn(&Path, &Token) -> _, &mut hash)
                } else {
                    (sample_file as fn(&Path, &Token) -> _, &mut sample)
                };
                let ours = match self.read(source, job) {
                    Ok(hash) => hash,
                    Err(error) => {
                        self.report(&entry.rel, error)?;
                        return Ok(None);
                    }
                };
                let expected = known.clone();
                if self.options.full || known.is_none() {
                    match self.read(target, job) {
                        Ok(theirs) => *known = Some(theirs),
                        Err(error) => {
                            self.report(&entry.rel, error)?;
                            return copy(Reason::Unreadable);
                        }
                    }
                }
                if known.as_ref() != Some(&ours) {
                    return copy(if expected.as_ref() == Some(&ours) {
                        Reason::Damaged
                    } else {
                        Reason::Content
                    });
                }
            }
        }
        let record = Record::File {
            size,
            mtime_ns: stored_time,
            mode,
            hash,
            sample,
            sealed: None,
        };
        Ok(Some(self.same(&entry.dest, record)))
    }

    /// The copy is unreadable by design, so what was noted about its source counts.
    fn compare_sealed(
        &mut self,
        entry: &Entry,
        stored: &std::fs::Metadata,
    ) -> Result<Action, Error> {
        let copy = |reason| Ok(Action::Copy { reason });
        let known = self.dest.index.records.get(&entry.dest).cloned();
        let EntryKind::File {
            size,
            mtime_ns: time,
            mode,
            ..
        } = entry.kind
        else {
            unreachable!("only called for files")
        };
        let Some(Record::File {
            size: stored_size,
            mtime_ns: stored_time,
            hash: Some(hash),
            sealed: Some(sealed),
            ..
        }) = known
        else {
            return copy(Reason::Unsealed);
        };
        if sealed.size != size {
            return copy(Reason::Size);
        }
        if sealed.mtime_ns != time {
            return copy(Reason::Time);
        }
        if (stored.len(), mtime_ns(stored)) != (stored_size, stored_time) {
            return copy(Reason::Damaged);
        }
        if self.options.full || self.dest.index.unfinished {
            match self.read(self.dest.root.join(&entry.dest), hash_file) {
                Ok(found) if found == hash => {}
                Ok(_) => return copy(Reason::Damaged),
                Err(error) => {
                    self.report(&entry.rel, error)?;
                    return copy(Reason::Unreadable);
                }
            }
        }
        let record = Record::File {
            size: stored_size,
            mtime_ns: stored_time,
            mode,
            hash: Some(hash),
            sample: None,
            sealed: Some(sealed),
        };
        Ok(self.same(&entry.dest, record))
    }

    fn still_in_source(&mut self, dest: &str) -> Result<Option<bool>, Error> {
        let Some(rel) = names::decode_path(dest) else {
            return Ok(None);
        };
        let path = self.source.join(&rel);
        let found = self.worker.run(move |_| match path.symlink_metadata() {
            Ok(_) => Ok(true),
            Err(e) => match e.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Ok(false),
                _ => Err(e),
            },
        });
        match found {
            Ok(found) => Ok(Some(found)),
            Err(error) => {
                self.report(&rel, error)?;
                Ok(None)
            }
        }
    }
}
