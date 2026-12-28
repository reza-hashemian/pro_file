use pro_file_rules::{Decision, Folder, FolderDecision, Method, Rules, Why, lossy};
use serde::Serialize;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::copy::{mode, mtime_ns};
use crate::worker::{JobError, Token, Worker};
use crate::{Caps, Error, Issue, IssueKind, Refusal, names};

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum EntryKind {
    Dir {
        mode: Option<u32>,
    },
    File {
        size: u64,
        mtime_ns: i64,
        mode: Option<u32>,
        method: Method,
        /// Stored encrypted.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        seal: bool,
    },
    /// `target` is stored in the escaped form of [`names::encode`]'s `%XX`.
    Link {
        target: String,
        to_dir: bool,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    #[serde(serialize_with = "lossy")]
    pub rel: PathBuf,
    /// Path in the destination, `/`-separated, with safe names.
    pub dest: String,
    #[serde(flatten)]
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct Excluded {
    #[serde(serialize_with = "lossy")]
    pub rel: PathBuf,
    pub is_dir: bool,
    pub why: Why,
}

#[derive(Default)]
pub struct Scan {
    pub entries: Vec<Entry>,
    pub excluded: Vec<Excluded>,
    pub issues: Vec<Issue>,
}

enum Child {
    Dir(FolderDecision, Option<u32>),
    File(u64, i64, Option<u32>, Decision),
    Link(OsString, bool, Decision),
    Special,
}

type Listing = Vec<(OsString, io::Result<Child>)>;

fn list(rules: &Rules, folder: &Folder, token: &Token) -> io::Result<Listing> {
    let mut children = Vec::new();
    for item in std::fs::read_dir(folder.abs())? {
        let name = item?.file_name();
        token.tick();
        // Half a listing would look like files that were removed.
        if token.is_abandoned() {
            return Err(io::Error::other("given up"));
        }
        let child = look_at(rules, folder, &name);
        children.push((name, child));
    }
    // A fixed order makes runs repeatable, including which twin gets the escaped name.
    children.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(children)
}

fn look_at(rules: &Rules, folder: &Folder, name: &OsStr) -> io::Result<Child> {
    let path = folder.abs().join(name);
    let meta = path.symlink_metadata()?;
    let kind = meta.file_type();
    Ok(if kind.is_symlink() {
        let target = std::fs::read_link(&path)?;
        // Absolute targets may point at anything, even a dead network disk, so
        // they are not looked at.
        let to_dir = target.is_relative() && path.metadata().is_ok_and(|m| m.is_dir());
        Child::Link(target.into_os_string(), to_dir, rules.file(folder, name))
    } else if kind.is_dir() {
        Child::Dir(rules.folder(folder, name), mode(&meta))
    } else if kind.is_file() {
        Child::File(
            meta.len(),
            mtime_ns(&meta),
            mode(&meta),
            rules.file(folder, name),
        )
    } else {
        Child::Special
    })
}

struct Scanner<'a> {
    rules: Arc<Rules>,
    worker: &'a mut Worker,
    caps: &'a Caps,
    out: Scan,
    /// Ignored folders we are inside of. They appear in the backup only if
    /// something below them is kept.
    waiting: Vec<Entry>,
}

pub fn scan(rules: &Arc<Rules>, caps: &Caps, worker: &mut Worker) -> Result<Scan, Error> {
    let source = &rules.config().source;
    let meta = source.symlink_metadata().map_err(Error::io(source))?;
    if !meta.is_dir() {
        return Err(Error::Refused(
            Refusal::NoFolder,
            format!("{} is not a folder", source.display()),
        ));
    }
    let mut scanner = Scanner {
        rules: rules.clone(),
        worker,
        caps,
        out: Scan::default(),
        waiting: Vec::new(),
    };
    let root = {
        let rules = rules.clone();
        scanner.worker.run(move |_| Ok(rules.root()))
    };
    let hopeless = |e| match e {
        JobError::Cancelled => Error::Cancelled,
        JobError::Io(e) => Error::io(source)(e),
        e => Error::io(source)(io::Error::other(e.to_string())),
    };
    let root = root.map_err(hopeless)?;
    let listing = scanner.list(&root).map_err(hopeless)?;
    scanner.walk(&root, "", listing)?;
    Ok(scanner.out)
}

impl Scanner<'_> {
    fn list(&mut self, folder: &Folder) -> Result<Listing, JobError> {
        let (rules, folder) = (self.rules.clone(), folder.clone());
        self.worker.run(move |token| list(&rules, &folder, token))
    }

    fn issue(&mut self, path: &Path, kind: IssueKind, message: impl std::fmt::Display) {
        self.out.issues.push(Issue::new(path, kind, message));
    }

    fn push(&mut self, entry: Entry) {
        self.out.entries.append(&mut self.waiting);
        self.out.entries.push(entry);
    }

    fn walk(&mut self, folder: &Folder, dest: &str, listing: Listing) -> Result<(), Error> {
        for warning in &folder.warnings {
            self.issue(folder.rel(), IssueKind::Rules, warning);
        }
        let mut taken: HashSet<String> = HashSet::with_capacity(listing.len());
        for (name, child) in listing {
            let rel = folder.rel().join(&name);
            let mut safe = names::encode(&name);
            for variant in 1.. {
                if taken.insert(safe.to_lowercase()) || variant > 64 {
                    break;
                }
                safe = names::encode_variant(&name, variant);
            }
            let child = match child {
                Ok(child) => child,
                // Deleted between listing and looking: nothing to back up.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    self.issue(&rel, IssueKind::Io, e);
                    continue;
                }
            };
            let fits = self.caps.fits(&safe);
            let entry = |kind| Entry {
                rel: rel.clone(),
                dest: if dest.is_empty() {
                    safe.clone()
                } else {
                    format!("{dest}/{safe}")
                },
                kind,
            };
            let (kind, decision) = match child {
                Child::Special => {
                    if !folder.is_ignored() {
                        self.issue(&rel, IssueKind::Special, "FIFO, socket or device, skipped");
                    }
                    continue;
                }
                Child::Dir(FolderDecision::Exclude(why), _) => {
                    self.exclude(folder, rel, true, why);
                    continue;
                }
                Child::Dir(FolderDecision::Enter(next), mode) => {
                    if !fits {
                        self.too_long(&rel);
                        continue;
                    }
                    self.enter(folder, &next, entry(EntryKind::Dir { mode }))?;
                    continue;
                }
                Child::File(size, mtime_ns, mode, decision) => {
                    let method = match decision {
                        Decision::Include { method, .. } => method,
                        _ => Method::Skip,
                    };
                    let kind = EntryKind::File {
                        size,
                        mtime_ns,
                        mode,
                        method,
                        seal: self.rules.seals(&rel),
                    };
                    (kind, decision)
                }
                Child::Link(target, to_dir, decision) => {
                    let target = names::escape_text(&target);
                    (EntryKind::Link { target, to_dir }, decision)
                }
            };
            match decision {
                Decision::Exclude { why } => {
                    if matches!(why, Why::IgnoreFile { .. }) && looks_unique(&name) {
                        self.issue(
                            &rel,
                            IssueKind::IgnoredButUnique,
                            "left out by an ignore file, but it cannot be rebuilt; add it to `always_keep` if you need it",
                        );
                    }
                    self.exclude(folder, rel, false, why);
                }
                Decision::Ask { .. } => self.issue(
                    &rel,
                    IssueKind::NeedsDecision,
                    "virtual machine image, not copied; set `vm_images` to \"copy\" or \"skip\"",
                ),
                Decision::Include { .. } if !fits => self.too_long(&rel),
                Decision::Include { .. } => {
                    let entry = entry(kind);
                    self.push(entry);
                }
            }
        }
        Ok(())
    }

    fn enter(&mut self, parent: &Folder, next: &Folder, entry: Entry) -> Result<(), Error> {
        let dest = entry.dest.clone();
        if next.is_ignored() {
            self.waiting.push(entry);
        } else {
            self.push(entry);
        }
        match self.list(next) {
            Ok(listing) => self.walk(next, &dest, listing)?,
            Err(error) => {
                let kind = match error {
                    JobError::Stalled => IssueKind::Stalled,
                    _ => IssueKind::Io,
                };
                self.issue(next.rel(), kind, error);
                self.worker.check_alive(next.rel())?;
            }
        }
        if next.is_ignored() && self.waiting.last().is_some_and(|e| e.dest == dest) {
            self.waiting.pop();
            if let Decision::Exclude { why } = self.rules.explain(next.rel()) {
                self.exclude(parent, next.rel().into(), true, why);
            }
        }
        Ok(())
    }

    /// Inside an ignored folder only the folder itself is listed, not its contents.
    fn exclude(&mut self, folder: &Folder, rel: PathBuf, is_dir: bool, why: Why) {
        if !folder.is_ignored() {
            self.out.excluded.push(Excluded { rel, is_dir, why });
        }
    }

    fn too_long(&mut self, rel: &Path) {
        self.issue(
            rel,
            IssueKind::NameTooLong,
            "the name is too long for the destination disk",
        );
    }
}

fn looks_unique(name: &OsStr) -> bool {
    const KINDS: [&str; 12] = [
        "db", "sqlite", "sqlite3", "sql", "dump", "pem", "key", "p12", "pfx", "jks", "kdbx",
        "keystore",
    ];
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
}
