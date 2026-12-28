//! What a restored project still needs: the lists of its libraries, and the
//! commands that install them. The commands are only shown, never run.

use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::Error;

const FILE: &str = "environments.json";

/// Libraries of Python environments that have no list of their own.
/// The key is the project's folder in the backup.
pub type Environments = BTreeMap<String, String>;

pub(crate) fn read_environments(state: &Path) -> Environments {
    let text = fs::read(state.join(FILE)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

pub(crate) fn write_environments(state: &Path, all: &Environments) -> Result<(), Error> {
    let (path, part) = (state.join(FILE), state.join("tmp").join(FILE));
    let text = serde_json::to_vec_pretty(all).unwrap_or_default();
    fs::write(&part, text).map_err(Error::io(&part))?;
    fs::rename(&part, &path).map_err(Error::io(&path))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Setup {
    /// Inside the restored folder, `/`-separated; empty for the folder itself.
    pub folder: String,
    pub command: String,
}

const KNOWN: [&str; 15] = [
    "package.json",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "Cargo.toml",
    "composer.json",
    "requirements.txt",
    "pyproject.toml",
    "uv.lock",
    "poetry.lock",
    "Pipfile",
    "environment.yml",
    "environment.yaml",
];

fn node(names: &BTreeSet<&str>) -> Option<&'static str> {
    let locks = [
        ("pnpm-lock.yaml", "pnpm install"),
        ("yarn.lock", "yarn install"),
        ("bun.lock", "bun install"),
        ("bun.lockb", "bun install"),
        ("package-lock.json", "npm ci"),
    ];
    let found = locks.iter().find(|(lock, _)| names.contains(lock));
    found.map(|(_, command)| *command)
}

fn python(names: &BTreeSet<&str>) -> Option<&'static str> {
    let ways = [
        ("uv.lock", "uv sync"),
        ("poetry.lock", "poetry install"),
        ("Pipfile", "pipenv install"),
        ("environment.yml", "conda env create -f environment.yml"),
        ("environment.yaml", "conda env create -f environment.yaml"),
        (
            "requirements.txt",
            if cfg!(windows) {
                r"python -m venv .venv && .venv\Scripts\pip install -r requirements.txt"
            } else {
                "python3 -m venv .venv && .venv/bin/pip install -r requirements.txt"
            },
        ),
        (
            "pyproject.toml",
            if cfg!(windows) {
                r"python -m venv .venv && .venv\Scripts\pip install -e ."
            } else {
                "python3 -m venv .venv && .venv/bin/pip install -e ."
            },
        ),
    ];
    let found = ways.iter().find(|(file, _)| names.contains(file));
    found.map(|(_, command)| *command)
}

/// `files`: `/`-separated paths of a project tree.
pub fn setup_steps<'a>(files: impl IntoIterator<Item = &'a str>) -> Vec<Setup> {
    let mut folders: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for file in files {
        let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
        let installed = folder.split('/').any(|part| part == "node_modules");
        if KNOWN.contains(&name) && !installed {
            folders.entry(folder).or_default().insert(name);
        }
    }
    // A workspace is installed or built from its top folder.
    let covered = |folder: &str, by: &dyn Fn(&BTreeSet<&str>) -> bool| {
        folders.iter().any(|(above, names)| {
            let inside = folder.strip_prefix(above).is_some_and(|rest| {
                !rest.is_empty() && (above.is_empty() || rest.starts_with('/'))
            });
            inside && by(names)
        })
    };
    let mut steps = Vec::new();
    for (folder, names) in &folders {
        let mut step = |command: &str| {
            steps.push(Setup {
                folder: (*folder).into(),
                command: command.into(),
            });
        };
        if names.contains("package.json") {
            match node(names) {
                Some(command) => step(command),
                None if !covered(folder, &|n| node(n).is_some()) => step("npm install"),
                None => {}
            }
        }
        if let Some(command) = python(names) {
            step(command);
        }
        if names.contains("Cargo.toml") && !covered(folder, &|n| n.contains("Cargo.toml")) {
            step("cargo build");
        }
        if names.contains("composer.json") {
            step("composer install");
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_project_once_with_its_own_tool() {
        let files = [
            "web/package.json",
            "web/pnpm-lock.yaml",
            "web/packages/ui/package.json",
            "web/packages/ui/node_modules/x/package.json",
            "webshop/package.json",
            "rust/Cargo.toml",
            "rust/crates/a/Cargo.toml",
            "py/uv.lock",
            "py/pyproject.toml",
            "notes/readme.md",
        ];
        let steps = setup_steps(files);
        let found: Vec<_> = steps
            .iter()
            .map(|s| (s.folder.as_str(), s.command.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("py", "uv sync"),
                ("rust", "cargo build"),
                ("web", "pnpm install"),
                ("webshop", "npm install"),
            ]
        );
        assert_eq!(setup_steps(["Cargo.toml", "a/Cargo.toml"]).len(), 1);
    }
}
