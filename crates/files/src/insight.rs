//! What fills a disk, what can go, what exists twice, and what Git has not seen yet.

use pro_file_rules::{Rebuildable, detect, has_library_list, installed_libraries};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::api::{App, answer};
use crate::error::{At, Code, Failure, Result};
use crate::{Item, path_of, token_of};

#[derive(Deserialize)]
pub struct Ask {
    path: String,
    /// Chosen by the window. A newer number stops the older work.
    id: u64,
}

#[derive(Deserialize)]
pub struct Chosen {
    paths: Vec<String>,
}

/// Space on the disk, which is what gets free again, not the length of the file.
fn taken(meta: &Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.blocks() * 512
    }
    #[cfg(not(unix))]
    meta.len()
}

/// Tells files with several names apart from copies.
#[cfg(unix)]
fn identity(meta: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    (meta.nlink() > 1).then(|| (meta.dev(), meta.ino()))
}
#[cfg(not(unix))]
fn identity(_: &Metadata) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn disk_of(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.dev()
}
#[cfg(not(unix))]
fn disk_of(_: &Metadata) -> u64 {
    0
}

/// Goes through folders without following links or leaving the disk.
struct Walk<'a> {
    disk: u64,
    seen: HashSet<(u64, u64)>,
    files: u64,
    bytes: u64,
    closed: u64,
    go_on: &'a dyn Fn() -> bool,
    tell: &'a dyn Fn(u64, u64),
    told: Instant,
}

impl<'a> Walk<'a> {
    fn new(root: &Path, go_on: &'a dyn Fn() -> bool, tell: &'a dyn Fn(u64, u64)) -> Result<Self> {
        Ok(Self {
            disk: disk_of(&root.symlink_metadata().at(root)?),
            seen: HashSet::new(),
            files: 0,
            bytes: 0,
            closed: 0,
            go_on,
            tell,
            told: Instant::now(),
        })
    }

    fn children(&mut self, dir: &Path) -> Vec<(PathBuf, Metadata)> {
        let Ok(items) = fs::read_dir(dir) else {
            self.closed += 1;
            return Vec::new();
        };
        let all = items.flatten().filter_map(|e| {
            let path = e.path();
            let meta = path.symlink_metadata().ok()?;
            Some((path, meta))
        });
        all.filter(|(_, m)| !m.is_dir() || disk_of(m) == self.disk)
            .collect()
    }

    /// Counts a file once, whatever number of names it has.
    fn count(&mut self, meta: &Metadata) -> u64 {
        if identity(meta).is_some_and(|id| !self.seen.insert(id)) {
            return 0;
        }
        self.files += 1;
        let bytes = taken(meta);
        self.bytes += bytes;
        if self.told.elapsed() > Duration::from_millis(150) {
            self.told = Instant::now();
            (self.tell)(self.files, self.bytes);
        }
        bytes
    }

    /// Bytes and files below a folder.
    fn sum(&mut self, dir: &Path) -> (u64, u64) {
        let (mut bytes, mut files) = (0, 0);
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for (path, meta) in self.children(&dir) {
                if !(self.go_on)() {
                    return (bytes, files);
                }
                if meta.is_dir() {
                    stack.push(path);
                } else {
                    bytes += self.count(&meta);
                    files += 1;
                }
            }
        }
        (bytes, files)
    }
}

#[derive(Serialize)]
struct Leftover {
    path: String,
    /// The project it belongs to.
    project: String,
    kind: Rebuildable,
    bytes: u64,
    /// When the project's own files last changed, in milliseconds.
    used: i64,
    /// A Python environment nobody has written down.
    unlisted: bool,
}

fn millis(meta: &Metadata) -> i64 {
    pro_file_sync::copy::mtime_ns(meta) / 1_000_000
}

/// Finds rebuildable folders. Returns when something here was last changed by hand.
fn leftovers(walk: &mut Walk, dir: &Path, found: &mut Vec<Leftover>) -> i64 {
    let mut newest = 0;
    let first = found.len();
    for (path, meta) in walk.children(dir) {
        if !(walk.go_on)() {
            break;
        }
        if !meta.is_dir() {
            newest = newest.max(millis(&meta));
            continue;
        }
        let name = path.file_name().unwrap_or_default();
        if name == ".git" {
            continue;
        }
        if let Some(kind) = detect(&path, name, &Rebuildable::ALL) {
            let bytes = walk.sum(&path).0;
            found.push(Leftover {
                path: token_of(&path),
                project: token_of(dir),
                kind,
                bytes,
                used: 0,
                unlisted: kind == Rebuildable::PythonVenv && !has_library_list(dir),
            });
        } else {
            newest = newest.max(leftovers(walk, &path, found));
        }
    }
    let here = token_of(dir);
    for item in &mut found[first..] {
        if item.project == here {
            item.used = newest;
        }
    }
    newest
}

fn hash(path: &Path, whole: bool, go_on: &dyn Fn() -> bool) -> Option<blake3::Hash> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; 256 << 10];
    if whole {
        loop {
            let n = file.read(&mut buffer).ok()?;
            if n == 0 {
                return Some(hasher.finalize());
            }
            if !go_on() {
                return None;
            }
            hasher.update(&buffer[..n]);
        }
    }
    // Start, middle and end are enough to tell most files apart.
    for start in [0, size / 2, size.saturating_sub(16 << 10)] {
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut part = Vec::new();
        (&mut file).take(16 << 10).read_to_end(&mut part).ok()?;
        hasher.update(&part);
    }
    Some(hasher.finalize())
}

/// Files with the same content. Every byte was compared by hash, not only a sample.
fn twins(walk: &mut Walk, root: &Path) -> Vec<(u64, Vec<PathBuf>)> {
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for (path, meta) in walk.children(&dir) {
            if !(walk.go_on)() {
                return Vec::new();
            }
            let name = path.file_name().unwrap_or_default();
            if meta.is_dir() {
                if name != ".git" && detect(&path, name, &Rebuildable::ALL).is_none() {
                    stack.push(path);
                }
            } else if meta.is_file() && meta.len() > 0 && walk.count(&meta) > 0 {
                by_size.entry(meta.len()).or_default().push(path);
            }
        }
    }
    let mut groups: Vec<_> = by_size.into_iter().filter(|(_, g)| g.len() > 1).collect();
    // The most to gain first, so stopping early still helps.
    groups.sort_by_key(|(size, g)| std::cmp::Reverse(size * (g.len() as u64 - 1)));
    for whole in [false, true] {
        let mut next = Vec::new();
        for (size, group) in groups {
            let mut same: HashMap<blake3::Hash, Vec<PathBuf>> = HashMap::new();
            for path in group {
                if !(walk.go_on)() {
                    return Vec::new();
                }
                if let Some(hash) = hash(&path, whole, walk.go_on) {
                    same.entry(hash).or_default().push(path);
                }
            }
            next.extend(
                same.into_values()
                    .filter(|g| g.len() > 1)
                    .map(|g| (size, g)),
            );
        }
        groups = next;
    }
    groups.sort_by_key(|(size, g)| std::cmp::Reverse(size * (g.len() as u64 - 1)));
    for (_, group) in &mut groups {
        group.sort();
    }
    groups
}

/// Git runs programs named in a repository's own settings. A folder from a
/// stranger must not get that chance only because someone opened it.
pub(crate) fn harmless(git: &Path) -> bool {
    let Ok(text) = fs::read_to_string(git.join("config")) else {
        return false;
    };
    let known = [
        "core",
        "remote",
        "branch",
        "user",
        "init",
        "pull",
        "push",
        "submodule",
        "lfs",
        "gc",
    ];
    let mut section = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(head) = line.strip_prefix('[') {
            // Settings on the same line as the section are rare; do not try to read them.
            let Some(head) = head.strip_suffix(']') else {
                return false;
            };
            section = head.split([' ', '.']).next().unwrap_or("").to_lowercase();
            if !known.contains(&section.as_str()) {
                return false;
            }
        } else if section == "remote" {
            // Programs that run at this end when the server is a folder here.
            let key = line.split('=').next().unwrap_or("").trim().to_lowercase();
            if ["uploadpack", "receivepack", "vcs"].contains(&key.as_str()) {
                return false;
            }
        } else if section == "core" && !line.is_empty() && !line.starts_with(['#', ';']) {
            let key = line.split('=').next().unwrap_or("").trim().to_lowercase();
            let plain = [
                "repositoryformatversion",
                "filemode",
                "bare",
                "logallrefupdates",
                "ignorecase",
                "precomposeunicode",
                "symlinks",
                "autocrlf",
                "eol",
                "longpaths",
            ];
            if !plain.contains(&key.as_str()) {
                return false;
            }
        }
    }
    true
}

#[derive(Debug, Serialize, PartialEq)]
struct GitState {
    branch: String,
    /// Files changed, added or not known to Git yet.
    changed: usize,
    /// Commits the server does not have. `None`: the branch has no server.
    ahead: Option<usize>,
}

fn parse_git(text: &str) -> GitState {
    let mut state = GitState {
        branch: String::new(),
        changed: 0,
        ahead: None,
    };
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            head.clone_into(&mut state.branch);
        } else if let Some(ab) = line.strip_prefix("# branch.ab +") {
            state.ahead = ab.split(' ').next().and_then(|n| n.parse().ok());
        } else if !line.starts_with('#') {
            state.changed += 1;
        }
    }
    state
}

fn git_state(project: &Path) -> Option<GitState> {
    let git = project.join(".git");
    if !git.symlink_metadata().is_ok_and(|m| m.is_dir()) || !harmless(&git) {
        return None;
    }
    let mut command = Command::new("git");
    command
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(project)
        .args([
            "status",
            "--porcelain=v2",
            "--branch",
            "--ignore-submodules=all",
        ])
        // Only looking: never write to the index.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        out.read_to_end(&mut text).map(|_| text)
    });
    let end = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if Instant::now() > end => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let text = reader.join().ok()?.ok()?;
    status
        .success()
        .then(|| parse_git(&String::from_utf8_lossy(&text)))
}

impl App {
    pub(crate) fn insight(&self, name: &str, input: Value) -> Result<Value> {
        fn args<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
            serde_json::from_value(value)
                .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))
        }
        match name {
            "look_remove" => return remove_leftovers(&args::<Chosen>(input)?.paths),
            "look_git" => {
                #[derive(Deserialize)]
                struct At {
                    path: String,
                }
                return self.git(&path_of(&args::<At>(input)?.path)?);
            }
            _ => {}
        }
        let ask: Ask = args(input)?;
        let looks = self.looks();
        if name == "look_stop" {
            looks.lock().unwrap().remove(&ask.id);
            return Ok(Value::Null);
        }
        let root = path_of(&ask.path)?;
        looks.lock().unwrap().insert(ask.id);
        let go_on = || looks.lock().unwrap().contains(&ask.id);
        let tell = |files: u64, bytes: u64| {
            self.send(json!({ "type": "look", "id": ask.id, "files": files, "bytes": bytes }));
        };
        let mut walk = Walk::new(&root, &go_on, &tell)?;
        let result = match name {
            "look_space" => {
                let mut items = Vec::new();
                fs::read_dir(&root).at(&root)?;
                for (path, meta) in walk.children(&root) {
                    let (bytes, files) = if meta.is_dir() {
                        walk.sum(&path)
                    } else {
                        (walk.count(&meta), 1)
                    };
                    if let Ok(item) = Item::read(&path) {
                        items.push(json!({ "item": item, "bytes": bytes, "files": files }));
                    }
                }
                items.sort_by_key(|i| std::cmp::Reverse(i["bytes"].as_u64()));
                json!({ "items": items })
            }
            "look_leftovers" => {
                let mut found = Vec::new();
                leftovers(&mut walk, &root, &mut found);
                found.sort_by_key(|l| std::cmp::Reverse(l.bytes));
                json!({ "items": found })
            }
            "look_twins" => {
                let groups = twins(&mut walk, &root);
                let shown = groups.iter().take(500).map(|(size, group)| {
                    let items: Vec<Item> =
                        group.iter().filter_map(|p| Item::read(p).ok()).collect();
                    json!({ "bytes": size, "items": items })
                });
                json!({ "groups": shown.collect::<Vec<_>>(), "count": groups.len() })
            }
            _ => {
                let what = "unknown command";
                return Err(Failure::new(Code::BadRequest, Path::new(name), what));
            }
        };
        let mut result = result;
        result["bytes"] = walk.bytes.into();
        result["files"] = walk.files.into();
        result["closed"] = walk.closed.into();
        result["complete"] = looks.lock().unwrap().remove(&ask.id).into();
        Ok(result)
    }

    /// The projects directly in a folder, and the folder itself.
    fn git(&self, dir: &Path) -> Result<Value> {
        let mut states = serde_json::Map::new();
        let mine = self.git_turn().fetch_add(1, Ordering::SeqCst) + 1;
        let inside = fs::read_dir(dir).at(dir)?.flatten().map(|e| e.path());
        for path in inside {
            // The person went on to another folder.
            if self.git_turn().load(Ordering::SeqCst) != mine {
                break;
            }
            if let Some(state) = git_state(&path) {
                states.insert(
                    token_of(&path),
                    serde_json::to_value(state).unwrap_or_default(),
                );
            }
        }
        answer(states)
    }
}

/// Deletes for good, since the trash would not free any space. So each folder is
/// checked once more: only what a tool can rebuild may go.
fn remove_leftovers(tokens: &[String]) -> Result<Value> {
    let mut saved = Vec::new();
    for token in tokens {
        let path = path_of(token)?;
        let name = path.file_name().unwrap_or(OsStr::new(""));
        let real = path.symlink_metadata().at(&path)?.is_dir();
        let Some(kind) = detect(&path, name, &Rebuildable::ALL).filter(|_| real) else {
            return Err(Failure::new(Code::BadRequest, &path, "not rebuildable"));
        };
        let project = path.parent().unwrap_or(&path);
        if kind == Rebuildable::PythonVenv
            && !has_library_list(project)
            && let Some(list) = installed_libraries(&path)
        {
            let file = crate::free_name(&project.join("requirements.txt"));
            fs::write(&file, list).at(&file)?;
            saved.push(token_of(&file));
        }
        pro_file_sync::copy::remove_tree(&path).at(&path)?;
    }
    answer(json!({ "saved": saved }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_answers_are_counted() {
        let text = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 a b src/x.rs\n? new file\n";
        let state = parse_git(text);
        assert_eq!(
            (state.branch.as_str(), state.changed, state.ahead),
            ("main", 2, Some(2))
        );
    }

    #[test]
    fn a_repository_that_names_programs_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let check = |text: &str| {
            fs::write(dir.path().join("config"), text).unwrap();
            harmless(dir.path())
        };
        let plain = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n[remote \"origin\"]\n\turl = x\n";
        assert!(check(plain));
        for evil in [
            "[core]\n\tfsmonitor = ./evil.sh\n",
            "[core] fsmonitor = ./evil.sh\n",
            "[filter \"x\"]\n\tclean = ./evil.sh\n",
            "[include]\n\tpath = evil\n",
            "[core]\n\tHooksPath = evil\n",
            "[extensions]\n\tworktreeConfig = true\n",
            "[remote \"x\"]\n\tuploadpack = ./evil\n",
        ] {
            assert!(!check(&format!("{plain}{evil}")), "{evil}");
        }
    }
}
