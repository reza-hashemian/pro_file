//! The Git page: runs the `git` of the person, with their settings and keys.
//! Nothing here runs by itself in a folder whose own settings name programs;
//! see `harmless`. The window asks first and then says `trusted`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::api::{App, answer};
use crate::error::{Code, Failure, Result};
use crate::insight::harmless;
use crate::{path_of, token_of};

const LOCAL: Duration = Duration::from_secs(60);
/// Servers can be slow, and hooks can run whole test suites.
const REMOTE: Duration = Duration::from_secs(600);
const MOST_FILES: usize = 2000;
const MOST_TEXT: usize = 400_000;

#[derive(Deserialize)]
struct Ask {
    /// Any folder inside the project.
    path: String,
    #[serde(default)]
    trusted: bool,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    name: String,
    /// Where a new branch starts.
    #[serde(default)]
    from: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    staged: bool,
    #[serde(default)]
    skip: usize,
}

#[derive(Debug, Serialize, PartialEq)]
struct Changed {
    /// As Git names it, from the top of the project.
    path: String,
    /// The same as a full path, for the window.
    at: String,
    /// What it was called before.
    from: Option<String>,
    /// One letter each, `.` for no change.
    staged: char,
    unstaged: char,
    conflict: bool,
}

#[derive(Debug, Default, Serialize, PartialEq)]
struct Status {
    branch: String,
    detached: bool,
    /// No commit was made yet.
    fresh: bool,
    upstream: Option<String>,
    ahead: usize,
    behind: usize,
    files: Vec<Changed>,
    more: usize,
}

/// `git status --porcelain=v2 --branch -z`
fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut parts = text.split('\0');
    while let Some(line) = parts.next() {
        let letters = |line: &str| {
            let mut two = line.chars().skip(2);
            (two.next().unwrap_or('.'), two.next().unwrap_or('.'))
        };
        let field = |n: usize| {
            line.splitn(n + 1, ' ')
                .nth(n)
                .unwrap_or_default()
                .to_owned()
        };
        let (staged, unstaged) = letters(line);
        let file = |path, from, conflict| Changed {
            path,
            at: String::new(),
            from,
            staged,
            unstaged,
            conflict,
        };
        let changed = match line.split(' ').next().unwrap_or_default() {
            "#" => {
                if let Some(head) = line.strip_prefix("# branch.head ") {
                    status.detached = head == "(detached)";
                    head.clone_into(&mut status.branch);
                } else if let Some(name) = line.strip_prefix("# branch.upstream ") {
                    status.upstream = Some(name.to_owned());
                } else if let Some(both) = line.strip_prefix("# branch.ab ") {
                    let mut both = both.split(' ').map(|n| n[1..].parse().unwrap_or(0));
                    status.ahead = both.next().unwrap_or(0);
                    status.behind = both.next().unwrap_or(0);
                } else if line == "# branch.oid (initial)" {
                    status.fresh = true;
                }
                continue;
            }
            "1" => file(field(8), None, false),
            "2" => file(field(9), parts.next().map(str::to_owned), false),
            "u" => file(field(10), None, true),
            "?" => Changed {
                path: line[2..].to_owned(),
                at: String::new(),
                from: None,
                staged: '.',
                unstaged: '?',
                conflict: false,
            },
            _ => continue,
        };
        if status.files.len() < MOST_FILES {
            status.files.push(changed);
        } else {
            status.more += 1;
        }
    }
    status
}

/// The project a folder belongs to.
fn top_of(folder: &Path) -> Option<PathBuf> {
    folder
        .ancestors()
        .find(|dir| dir.join(".git").symlink_metadata().is_ok())
        .map(Path::to_owned)
}

const LOOKS: [&str; 5] = [
    "git_state",
    "git_log",
    "git_branches",
    "git_show",
    "git_diff",
];

/// Programs in the project that Git runs by itself, such as before a commit.
fn has_hooks(git: &Path) -> bool {
    std::fs::read_dir(git.join("hooks")).is_ok_and(|all| {
        all.flatten()
            .any(|e| e.path().extension() != Some(OsStr::new("sample")))
    })
}

struct Git<'a> {
    top: &'a Path,
}

impl Git<'_> {
    fn run<S: AsRef<OsStr>>(&self, arguments: &[S], limit: Duration) -> Result<String> {
        let fail = |detail: String| Failure::new(Code::GitFailed, self.top, detail);
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(self.top)
            .args(["-c", "core.quotepath=false", "-c", "color.ui=false"])
            .args(arguments)
            // There is no terminal to answer in; helpers and agents still work.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("GIT_EDITOR", "true")
            .env("LC_ALL", "C.UTF-8")
            // File names are names here, never patterns.
            .env("GIT_LITERAL_PATHSPECS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        let mut child = command.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Failure::new(Code::NoGit, self.top, e),
            _ => Failure::io(self.top, &e),
        })?;
        fn collect(mut from: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = from.read_to_end(&mut bytes);
                bytes
            })
        }
        let out = collect(child.stdout.take().expect("piped"));
        let err = collect(child.stderr.take().expect("piped"));
        let end = Instant::now() + limit;
        let status = loop {
            match child.try_wait().map_err(|e| Failure::io(self.top, &e))? {
                Some(status) => break status,
                None if Instant::now() > end => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(fail("git did not answer in time".into()));
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let text = |bytes: std::thread::JoinHandle<Vec<u8>>| {
            String::from_utf8_lossy(&bytes.join().unwrap_or_default()).into_owned()
        };
        let (out, err) = (text(out), text(err));
        if status.success() {
            return Ok(out);
        }
        let said = if err.trim().is_empty() { out } else { err };
        Err(fail(said.trim().to_owned()))
    }

    fn status(&self) -> Result<Status> {
        let ask = [
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
            "-z",
        ];
        let mut status = parse_status(&self.run(&ask, LOCAL)?);
        for file in &mut status.files {
            let parts = file.path.split('/').filter(|p| !p.is_empty());
            file.at = token_of(&parts.fold(self.top.to_owned(), |at, part| at.join(part)));
        }
        Ok(status)
    }

    /// A command, then `--`, then files.
    fn on_files(&self, command: &[&str], files: &[String]) -> Result<String> {
        if files.is_empty() {
            return Err(Failure::new(Code::BadRequest, self.top, "no files"));
        }
        let mut all: Vec<&str> = command.to_vec();
        all.push("--");
        all.extend(files.iter().map(String::as_str));
        self.run(&all, LOCAL)
    }

    /// Rows of fields: every field ends with a zero, every row with a line.
    fn rows(&self, arguments: &[&str]) -> Result<Vec<Vec<String>>> {
        let text = self.run(arguments, LOCAL)?;
        let rows = text.split('\u{1e}').map(|row| row.trim_start_matches('\n'));
        Ok(rows
            .filter(|row| !row.is_empty())
            .map(|row| row.split('\0').map(str::to_owned).collect())
            .collect())
    }

    fn branches(&self) -> Result<Value> {
        let format = "--format=%(refname)%00%(HEAD)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)%00%(symref)%00%(contents:subject)%1e";
        let rows = self.rows(&[
            "for-each-ref",
            "--sort=-committerdate",
            format,
            "refs/heads",
            "refs/remotes",
        ])?;
        let count = |track: &str, word: &str| -> usize {
            let part = track.split(", ").find_map(|p| p.strip_prefix(word));
            part.and_then(|n| n.trim().parse().ok()).unwrap_or(0)
        };
        let branches: Vec<Value> = rows
            .iter()
            // `origin/HEAD` is only another name.
            .filter(|row| row.len() > 6 && row[5].is_empty())
            .filter_map(|row| {
                let local = row[0].strip_prefix("refs/heads/");
                let name = local.or_else(|| row[0].strip_prefix("refs/remotes/"))?;
                Some(json!({
                    "name": name, "remote": local.is_none(), "current": row[1] == "*",
                    "upstream": Some(&row[2]).filter(|u| !u.is_empty()), "gone": row[3] == "gone",
                    "ahead": count(&row[3], "ahead"), "behind": count(&row[3], "behind"),
                    "time": row[4].parse::<u64>().unwrap_or(0), "subject": row[6],
                }))
            })
            .collect();
        answer(branches)
    }

    fn log(&self, skip: usize) -> Result<Value> {
        // Commits that no server has yet.
        let mine = self.run(
            &[
                "rev-list",
                "--max-count=500",
                "--branches",
                "HEAD",
                "--not",
                "--remotes",
            ],
            LOCAL,
        );
        let mine = mine.unwrap_or_default();
        let mine: std::collections::HashSet<&str> = mine.lines().collect();
        let skip = format!("--skip={skip}");
        let rows = self.rows(&[
            "log",
            "--branches",
            "--remotes",
            "--tags",
            "HEAD",
            "--date-order",
            "--max-count=150",
            &skip,
            "--decorate=full",
            "--format=%H%x00%P%x00%an%x00%at%x00%D%x00%s%x1e",
        ]);
        let rows = match rows {
            Ok(rows) => rows,
            // Nothing was committed yet.
            Err(_)
                if self
                    .run(&["rev-parse", "--verify", "-q", "HEAD"], LOCAL)
                    .is_err() =>
            {
                Vec::new()
            }
            Err(e) => return Err(e),
        };
        let commits: Vec<Value> = rows
            .iter()
            .filter(|row| row.len() > 5)
            .map(|row| {
                let parents: Vec<&str> = row[1].split_whitespace().collect();
                let refs: Vec<&str> = row[4].split(", ").filter(|r| !r.is_empty()).collect();
                json!({
                    "id": row[0], "parents": parents, "author": row[2],
                    "time": row[3].parse::<u64>().unwrap_or(0), "refs": refs,
                    "subject": row[5], "local": mine.contains(row[0].as_str()),
                })
            })
            .collect();
        answer(commits)
    }

    /// The full message and the files of one commit.
    fn show(&self, id: &str) -> Result<Value> {
        self.is_commit(id)?;
        let message = self.run(&["show", "-s", "--format=%B", id], LOCAL)?;
        let list = self.run(
            &[
                "diff-tree",
                "--root",
                "--no-commit-id",
                "--name-status",
                "-r",
                "-m",
                "--first-parent",
                "-z",
                id,
            ],
            LOCAL,
        )?;
        let mut parts = list.split('\0').filter(|p| !p.is_empty());
        let mut files = Vec::new();
        while let (Some(kind), Some(path)) = (parts.next(), parts.next()) {
            if files.len() < MOST_FILES {
                files.push(json!({ "path": path, "kind": &kind[..1] }));
            }
        }
        answer(json!({ "message": message.trim(), "files": files }))
    }

    fn diff(&self, ask: &Ask) -> Result<Value> {
        let file = ask
            .files
            .first()
            .ok_or_else(|| Failure::new(Code::BadRequest, self.top, "no file"))?;
        let common = ["--no-ext-diff", "--no-textconv"];
        let text = if !ask.name.is_empty() {
            self.is_commit(&ask.name)?;
            let mut command = vec!["show", "--format=", "-m", "--first-parent"];
            command.extend(common);
            command.push(&ask.name);
            self.on_files(&command, &ask.files)?
        } else {
            let mut command = vec!["diff"];
            command.extend(common);
            if ask.staged {
                command.push("--cached");
            }
            self.on_files(&command, &ask.files)?
        };
        if text.is_empty() && ask.name.is_empty() && !ask.staged {
            // New files are not in a diff. They are shown as they are.
            let path = self.top.join(file);
            let seen = crate::preview::text(&path)?;
            return answer(json!({ "text": seen.text, "new": true, "truncated": seen.truncated }));
        }
        let mut end = text.len().min(MOST_TEXT);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        answer(json!({ "text": &text[..end], "new": false, "truncated": end < text.len() }))
    }

    fn is_commit(&self, id: &str) -> Result<()> {
        if id.len() >= 7 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(());
        }
        Err(Failure::new(Code::BadRequest, self.top, "not a commit"))
    }

    /// Also keeps a name from being read as a switch.
    fn is_name(&self, name: &str) -> Result<()> {
        let bad = || Failure::new(Code::BadBranchName, self.top, name);
        if name.starts_with('-') || name.is_empty() {
            return Err(bad());
        }
        self.run(&["check-ref-format", "--branch", name], LOCAL)
            .map(|_| ())
            .map_err(|_| bad())
    }

    fn push(&self) -> Result<()> {
        let status = self.status()?;
        if status.detached {
            return Err(Failure::new(Code::BadRequest, self.top, "no branch"));
        }
        if status.upstream.is_some() {
            return self.run(&["push"], REMOTE).map(|_| ());
        }
        let remotes = self.run(&["remote"], LOCAL)?;
        let remote = remotes
            .lines()
            .find(|r| *r == "origin")
            .or_else(|| remotes.lines().next())
            .ok_or_else(|| Failure::new(Code::NoRemote, self.top, ""))?;
        self.run(&["push", "--set-upstream", remote, &status.branch], REMOTE)
            .map(|_| ())
    }

    /// Takes changes back, but keeps them where Git can bring them back from.
    fn discard(&self, files: &[String]) -> Result<()> {
        let command = ["stash", "push", "--include-untracked", "-m", "Pro File"];
        self.on_files(&command, files).map(|_| ())
    }

    fn state(&self) -> Result<Value> {
        let status = self.status()?;
        let inside = |name: &str| {
            let path = self.run(&["rev-parse", "--git-path", name], LOCAL);
            path.is_ok_and(|p| self.top.join(p.trim_end()).exists())
        };
        let doing = if inside("MERGE_HEAD") {
            Some("merge")
        } else if inside("rebase-merge") || inside("rebase-apply") {
            Some("rebase")
        } else if inside("CHERRY_PICK_HEAD") {
            Some("cherry-pick")
        } else {
            None
        };
        let stashes: Vec<Value> = self
            .rows(&["stash", "list", "--format=%gd%x00%at%x00%gs%x1e"])
            .unwrap_or_default()
            .iter()
            .filter(|row| row.len() > 2)
            .map(|row| json!({ "name": row[0], "time": row[1].parse::<u64>().unwrap_or(0), "subject": row[2] }))
            .collect();
        let remote = self.run(&["remote"], LOCAL)?;
        let mut state =
            serde_json::to_value(status).map_err(|e| Failure::new(Code::Other, self.top, e))?;
        state["top"] = token_of(self.top).into();
        state["doing"] = json!(doing);
        state["stashes"] = stashes.into();
        state["remote"] = (!remote.trim().is_empty()).into();
        Ok(state)
    }
}

impl App {
    pub(crate) fn git_page(&self, name: &str, input: Value) -> Result<Value> {
        let ask: Ask = serde_json::from_value(input)
            .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))?;
        let folder = path_of(&ask.path)?;
        let Some(top) = top_of(&folder) else {
            if name == "git_init" {
                return Git { top: &folder }.run(&["init"], LOCAL).and_then(answer);
            }
            return Ok(Value::Null);
        };
        if name == "git_top" {
            return answer(json!({ "top": token_of(&top) }));
        }
        if !ask.trusted {
            let own = top.join(".git");
            let plain = own.symlink_metadata().is_ok_and(|m| m.is_dir()) && harmless(&own);
            // Looking runs no hooks, everything else may.
            if !plain || (!LOOKS.contains(&name) && has_hooks(&own)) {
                return answer(json!({ "top": token_of(&top), "ask": true }));
            }
        }
        let git = Git { top: &top };
        match name {
            "git_state" => return git.state(),
            "git_log" => return git.log(ask.skip),
            "git_branches" => return git.branches(),
            "git_show" => return git.show(&ask.name),
            "git_diff" => return git.diff(&ask),
            "git_stage" => {
                git.on_files(&["add", "-A"], &ask.files)?;
            }
            "git_unstage" => {
                if git.status()?.fresh {
                    git.on_files(&["rm", "--cached", "-r", "-q"], &ask.files)?;
                } else {
                    git.on_files(&["reset", "-q", "HEAD"], &ask.files)?;
                }
            }
            "git_discard" => git.discard(&ask.files)?,
            "git_commit" => {
                if ask.message.trim().is_empty() {
                    return Err(Failure::new(Code::BadRequest, &top, "no message"));
                }
                git.run(&["commit", "-m", &ask.message], REMOTE)?;
            }
            "git_switch" => {
                // A branch of the server gets one here with the same name.
                let known = git.branches()?;
                let of = |remote: bool| {
                    known.as_array().is_some_and(|all| {
                        all.iter()
                            .any(|b| b["name"] == ask.name && b["remote"] == remote)
                    })
                };
                if of(false) {
                    git.run(&["switch", &ask.name], LOCAL)?;
                } else if of(true) {
                    let short = ask.name.split_once('/').map_or("", |(_, name)| name);
                    if git.run(&["switch", "--track", &ask.name], LOCAL).is_err() {
                        git.is_name(short)?;
                        git.run(&["switch", short], LOCAL)?;
                    }
                } else {
                    return Err(Failure::new(Code::BadRequest, &top, "no such branch"));
                }
            }
            "git_branch" => {
                git.is_name(&ask.name)?;
                let mut command = vec!["switch", "--no-track", "-c", &ask.name];
                if !ask.from.is_empty() {
                    let known = git.branches()?;
                    let real = |all: &Vec<Value>| all.iter().any(|b| b["name"] == ask.from);
                    if !known.as_array().is_some_and(real) {
                        return Err(Failure::new(Code::BadRequest, &top, "no such branch"));
                    }
                    command.push(&ask.from);
                }
                git.run(&command, LOCAL)?;
            }
            "git_branch_remove" => {
                git.is_name(&ask.name)?;
                // Small `-d`: only a branch whose commits are safe elsewhere.
                git.run(&["branch", "-d", &ask.name], LOCAL)?;
            }
            "git_merge" => {
                git.is_name(&ask.name)?;
                git.run(&["merge", "--no-edit", &ask.name], LOCAL)?;
            }
            "git_abort" => {
                let doing = git.state()?["doing"].as_str().unwrap_or("").to_owned();
                if doing.is_empty() {
                    return Err(Failure::new(Code::BadRequest, &top, "nothing to stop"));
                }
                git.run(&[&doing, "--abort"], LOCAL)?;
            }
            "git_fetch" => {
                git.run(&["fetch", "--all", "--prune"], REMOTE)?;
            }
            "git_pull" => {
                // Never a surprise merge: where both sides moved on, the page offers one.
                git.run(&["pull", "--ff-only"], REMOTE)?;
            }
            "git_push" => git.push()?,
            "git_stash_back" => {
                let known = git.state()?["stashes"].clone();
                let real = |all: &Vec<Value>| all.iter().any(|s| s["name"] == ask.name);
                if !known.as_array().is_some_and(real) {
                    return Err(Failure::new(Code::BadRequest, &top, "no such stash"));
                }
                git.run(&["stash", "pop", &ask.name], LOCAL)?;
            }
            _ => {
                return Err(Failure::new(
                    Code::BadRequest,
                    Path::new(name),
                    "unknown command",
                ));
            }
        }
        git.state()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_with_spaces_renames_and_conflicts() {
        let text = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
            1 .M N... 100644 100644 100644 a b src/my file.rs\0\
            2 R. N... 100644 100644 100644 a b R100 new name\0old name\0\
            u UU N... 1 2 3 4 a b c both.txt\0? پوشه/تازه.txt\0";
        let status = parse_status(text);
        assert_eq!(
            (status.branch.as_str(), status.ahead, status.behind),
            ("main", 2, 1)
        );
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        let files: Vec<_> = status
            .files
            .iter()
            .map(|f| {
                (
                    f.path.as_str(),
                    f.from.as_deref(),
                    f.staged,
                    f.unstaged,
                    f.conflict,
                )
            })
            .collect();
        assert_eq!(
            files,
            [
                ("src/my file.rs", None, '.', 'M', false),
                ("new name", Some("old name"), 'R', '.', false),
                ("both.txt", None, 'U', 'U', true),
                ("پوشه/تازه.txt", None, '.', '?', false),
            ]
        );
        let fresh = parse_status("# branch.oid (initial)\0# branch.head main\0");
        assert!(fresh.fresh && fresh.upstream.is_none() && !fresh.detached);
        assert!(parse_status("# branch.head (detached)\0").detached);
    }
}
