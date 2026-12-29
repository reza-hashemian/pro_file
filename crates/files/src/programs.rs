//! Opening files with a program of the person's choice.

use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Program {
    pub id: String,
    pub name: String,
    /// Opens such files without being asked.
    pub usual: bool,
}

#[derive(Debug, Serialize)]
pub struct Offer {
    /// The system has a window of its own to choose in.
    pub native: bool,
    pub programs: Vec<Program>,
}

/// The programs that say they can open this file.
pub fn offer(path: &Path, persian: bool) -> Offer {
    system::offer(path, persian)
}

/// Every program that can open files at all, by name.
pub fn all(persian: bool) -> Vec<Program> {
    system::all(persian)
}

/// Without `id` the system asks which one.
pub fn open(paths: &[PathBuf], id: Option<&str>, always: bool) -> Result<()> {
    system::open(paths, id, always)
}

#[cfg(target_os = "linux")]
mod system {
    use super::{Offer, Program};
    use crate::error::{At, Code, Failure, Result};
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    #[derive(Debug, PartialEq)]
    pub(super) struct Entry {
        pub name: String,
        pub ours: bool,
        /// It wants to be chosen from a list, and it takes files.
        pub listed: bool,
    }

    /// `None` for what is not a program or was deleted by the person.
    pub(super) fn read(text: &str, persian: bool) -> Option<Entry> {
        let mut lines = text.lines().map(str::trim);
        lines.find(|line| *line == "[Desktop Entry]")?;
        let fields: HashMap<&str, &str> = lines
            .take_while(|line| !line.starts_with('['))
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.trim(), value.trim()))
            .collect();
        let yes = |key| fields.get(key) == Some(&"true");
        if fields.get("Type") != Some(&"Application") || yes("Hidden") {
            return None;
        }
        let plain = *fields.get("Name")?;
        let own = persian.then(|| fields.get("Name[fa]")).flatten();
        let exec = fields.get("Exec").copied().unwrap_or_default();
        let takes = ["%f", "%F", "%u", "%U"].iter().any(|c| exec.contains(c));
        Some(Entry {
            name: own.copied().unwrap_or(plain).to_owned(),
            ours: plain == "Pro File",
            listed: takes && !yes("NoDisplay"),
        })
    }

    /// The folders with the entries of programs, the person's own first.
    fn folders() -> Vec<PathBuf> {
        let system = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
        let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        dirs::data_dir()
            .into_iter()
            .chain(std::env::split_paths(&system))
            .map(|dir| dir.join("applications"))
            .collect()
    }

    /// Every entry by its name. `kde/x.desktop` is known as `kde-x.desktop`.
    fn entries() -> HashMap<String, PathBuf> {
        fn walk(dir: &Path, before: &str, depth: u8, found: &mut HashMap<String, PathBuf>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let (path, name) = (entry.path(), entry.file_name());
                let id = format!("{before}{}", name.to_string_lossy());
                if id.ends_with(".desktop") {
                    // The first counts: the person's own replaces that of the system.
                    found.entry(id).or_insert(path);
                } else if depth < 3 && path.is_dir() {
                    walk(&path, &format!("{id}-"), depth + 1, found);
                }
            }
        }
        let mut found = HashMap::new();
        for dir in folders() {
            walk(&dir, "", 0, &mut found);
        }
        found
    }

    fn entry(path: &Path, persian: bool) -> Option<Entry> {
        read(&String::from_utf8_lossy(&fs::read(path).ok()?), persian)
    }

    /// What `gio` says, in words that are always the same.
    fn gio(args: &[&std::ffi::OsStr]) -> Result<String> {
        let program = Path::new("gio");
        let output = Command::new(program)
            .args(args)
            .env("LC_ALL", "C.UTF-8")
            .env_remove("LANGUAGE")
            .output()
            .at(program)?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(Failure::new(Code::Other, program, said.trim()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn kind(path: &Path) -> Result<String> {
        const WHAT: &str = "standard::content-type";
        let said = gio(&["info".as_ref(), "-a".as_ref(), WHAT.as_ref(), path.as_ref()])?;
        said.lines()
            .find_map(|line| line.trim().strip_prefix(WHAT)?.strip_prefix(':'))
            .map(|kind| kind.trim().to_owned())
            .ok_or_else(|| Failure::new(Code::Other, path, "nobody knows what kind of file it is"))
    }

    /// The entries in the answer of `gio mime`, the usual one first.
    pub(super) fn known(said: &str) -> (Option<String>, Vec<String>) {
        let first = said.lines().next().unwrap_or_default();
        let usual = first
            .rsplit_once(": ")
            .filter(|(before, id)| before.starts_with("Default") && id.ends_with(".desktop"))
            .map(|(_, id)| id.trim().to_owned());
        let mut ids: Vec<String> = usual.iter().cloned().collect();
        for line in said.lines().filter(|line| line.starts_with('\t')) {
            let id = line.trim().to_owned();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        (usual, ids)
    }

    pub fn offer(path: &Path, persian: bool) -> Offer {
        let said = kind(path).and_then(|kind| gio(&["mime".as_ref(), kind.as_ref()]));
        let (usual, ids) = known(&said.unwrap_or_default());
        let entries = entries();
        let programs = ids
            .into_iter()
            .filter_map(|id| {
                let entry = entry(entries.get(&id)?, persian).filter(|e| !e.ours)?;
                Some(Program {
                    usual: usual.as_ref() == Some(&id),
                    name: entry.name,
                    id,
                })
            })
            .collect();
        Offer {
            native: false,
            programs,
        }
    }

    pub fn all(persian: bool) -> Vec<Program> {
        let mut all: Vec<Program> = entries()
            .into_iter()
            .filter_map(|(id, path)| {
                let entry = entry(&path, persian).filter(|e| e.listed && !e.ours)?;
                Some(Program {
                    id,
                    name: entry.name,
                    usual: false,
                })
            })
            .collect();
        all.sort_by_cached_key(|p| (p.name.to_lowercase(), p.id.clone()));
        all
    }

    pub fn open(paths: &[PathBuf], id: Option<&str>, always: bool) -> Result<()> {
        let id = id.unwrap_or_default();
        let gone = || Failure::new(Code::NotFound, Path::new(id), "no such program");
        // Only what is in the list can be started, whatever the window asks for.
        let entry = entries().remove(id).ok_or_else(gone)?;
        let run = |program: &str, first: &std::ffi::OsStr| {
            // The program goes on with these, so nobody may wait for their end.
            Command::new(program)
                .args((program == "gio").then_some("launch"))
                .arg(first)
                .args(paths)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        if !run("gio", entry.as_ref()) && !run("gtk-launch", id.as_ref()) {
            return Err(Failure::new(
                Code::Other,
                Path::new(id),
                "the program did not start",
            ));
        }
        if always && let Some(path) = paths.first() {
            gio(&["mime".as_ref(), kind(path)?.as_ref(), id.as_ref()])?;
        }
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::{Offer, Program};
    use crate::error::{At, Result};
    use std::path::PathBuf;

    pub fn offer(_: &std::path::Path, _: bool) -> Offer {
        Offer {
            native: true,
            programs: Vec::new(),
        }
    }

    pub fn all(_: bool) -> Vec<Program> {
        Vec::new()
    }

    /// The window of Windows also has the box for "always".
    #[cfg(windows)]
    pub fn open(paths: &[PathBuf], _: Option<&str>, _: bool) -> Result<()> {
        use std::os::windows::process::CommandExt;
        for path in paths {
            let mut line = std::ffi::OsString::from("shell32.dll,OpenAs_RunDLL ");
            // It takes the rest of the line as the path, without quotes.
            line.push(path);
            std::process::Command::new("rundll32")
                .raw_arg(line)
                .spawn()
                .at(path)?;
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn open(paths: &[PathBuf], _: Option<&str>, _: bool) -> Result<()> {
        use std::process::Command;
        let Some(first) = paths.first() else {
            return Ok(());
        };
        let chosen = Command::new("osascript")
            .args(["-e", "POSIX path of (choose application as alias)"])
            .output()
            .at(first)?;
        let program = String::from_utf8_lossy(&chosen.stdout).trim().to_owned();
        // Nothing comes back when the person changed their mind.
        if chosen.status.success() && !program.is_empty() {
            let open = Command::new("open")
                .args(["-a", &program])
                .args(paths)
                .status();
            open.at(first)?;
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::system::{known, read};

    #[test]
    fn programs_from_their_entries() {
        let text = "[Desktop Entry]\nType=Application\nName=Editor\nName[fa]=ویرایشگر\n\
                    Exec=edit %U\n\n[Desktop Action new]\nName=New window\nHidden=true\n";
        let entry = read(text, true).unwrap();
        assert!(entry.listed && !entry.ours);
        assert_eq!(entry.name, "ویرایشگر");
        assert_eq!(read(text, false).unwrap().name, "Editor");
        assert!(!read(&text.replace(" %U", ""), false).unwrap().listed);
        assert!(
            !read(&text.replace("Exec", "NoDisplay=true\nExec"), false)
                .unwrap()
                .listed
        );
        assert_eq!(
            read(&text.replace("Exec", "Hidden=true\nExec"), false),
            None
        );
        assert_eq!(read(&text.replace("Application", "Link"), false), None);
    }

    #[test]
    fn programs_for_a_kind() {
        let said = "Default application for “a/b”: y.desktop\nRegistered applications:\n\
                    \tx.desktop\n\ty.desktop\nRecommended applications:\n\tx.desktop\n";
        let (usual, all) = known(said);
        assert_eq!(usual.as_deref(), Some("y.desktop"));
        assert_eq!(all, ["y.desktop", "x.desktop"]);
        let none = "No default applications for “a/b”\nNo registered applications\n";
        assert_eq!(known(none), (None, vec![]));
    }
}
