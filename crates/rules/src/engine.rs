use globset::{GlobBuilder, GlobMatcher};
use ignore::{
    Match,
    gitignore::{Gitignore, GitignoreBuilder},
};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{Config, ConfigError, Method, Rebuildable, VmImages, detect};

/// Folder in the destination that holds versions, the index and temporary files.
pub const STATE_DIR: &str = ".backup-state";

const VM_IMAGES: [&str; 6] = ["vdi", "vmdk", "qcow2", "vhd", "vhdx", "hdd"];

/// The rule that decided. Kept structured so the UI can translate it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "rule", rename_all = "kebab-case")]
pub enum Why {
    Rebuildable {
        kind: Rebuildable,
    },
    AlwaysKeep {
        pattern: String,
    },
    NotNeeded {
        pattern: String,
    },
    IgnoreFile {
        #[serde(serialize_with = "lossy")]
        file: PathBuf,
        pattern: String,
    },
    CompareGroup {
        number: usize,
        pattern: String,
    },
    VmImage,
    Default,
    StateFolder,
    /// What systems keep at the top of a disk for themselves, such as its trash.
    SystemFolder,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "decision", rename_all = "kebab-case")]
pub enum Decision {
    Include {
        method: Method,
        why: Why,
    },
    Exclude {
        why: Why,
    },
    /// The rules ask for a human answer; the file is not copied until then.
    Ask {
        why: Why,
    },
}

/// Paths that are not valid UTF-8 must not break the JSON output.
pub fn lossy<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&path.to_string_lossy())
}

struct Pattern {
    raw: String,
    matcher: GlobMatcher,
    whole_path: bool,
    /// `a/b/**` names everything in `a/b`, so also the folder itself.
    folder: Option<GlobMatcher>,
}

impl Pattern {
    fn new(raw: &str) -> Result<Self, ConfigError> {
        let compile = |text: &str| {
            GlobBuilder::new(text)
                .literal_separator(true)
                .case_insensitive(true)
                .build()
                .map(|glob| glob.compile_matcher())
                .map_err(|e| ConfigError::Invalid(format!("pattern \"{raw}\": {e}")))
        };
        let text = raw.trim_start_matches('/');
        let folder = text.strip_suffix("/**").filter(|f| !f.is_empty());
        Ok(Self {
            raw: raw.into(),
            matcher: compile(text)?,
            whole_path: raw.contains('/'),
            folder: folder.map(compile).transpose()?,
        })
    }

    fn covers(&self, dir: &Path) -> bool {
        self.folder.as_ref().is_some_and(|f| f.is_match(dir))
    }

    fn matches(&self, rel: &Path, name: &OsStr) -> bool {
        let subject = if self.whole_path {
            rel
        } else {
            Path::new(name)
        };
        self.matcher.is_match(subject)
    }
}

pub struct Rules {
    config: Config,
    always_keep: Vec<Pattern>,
    not_needed: Vec<Pattern>,
    encrypt: Vec<Pattern>,
    compare: Vec<(usize, Pattern, Method)>,
}

/// What the rules know while standing in one folder.
#[derive(Clone, Debug)]
pub struct Folder {
    abs: PathBuf,
    rel: PathBuf,
    /// One stack per kind of ignore file, the user's own files first.
    layers: Vec<Vec<Arc<Gitignore>>>,
    /// Set when the folder itself is ignored. We still look inside for `always_keep`.
    ignored: Option<Why>,
    pub warnings: Vec<String>,
}

impl Folder {
    pub fn abs(&self) -> &Path {
        &self.abs
    }
    pub fn rel(&self) -> &Path {
        &self.rel
    }
    pub fn is_ignored(&self) -> bool {
        self.ignored.is_some()
    }
}

pub enum FolderDecision {
    Enter(Folder),
    Exclude(Why),
}

impl Rules {
    pub fn new(config: Config) -> Result<Self, ConfigError> {
        let patterns = |list: &[String]| list.iter().map(|p| Pattern::new(p)).collect();
        let always_keep: Result<_, _> = patterns(&config.ignore.always_keep);
        let not_needed: Result<_, _> = patterns(&config.ignore.not_needed);
        let encrypt: Result<_, _> = patterns(&config.encrypt.patterns);
        let mut compare = Vec::new();
        for (i, group) in config.compare.iter().enumerate() {
            for raw in &group.patterns {
                compare.push((i + 1, Pattern::new(raw)?, group.by));
            }
        }
        Ok(Self {
            config,
            always_keep: always_keep?,
            not_needed: not_needed?,
            encrypt: encrypt?,
            compare,
        })
    }

    /// Whether this file is stored encrypted.
    pub fn seals(&self, rel: &Path) -> bool {
        let name = rel.file_name().unwrap_or_default();
        self.encrypt.iter().any(|p| p.matches(rel, name))
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    fn ignore_file_names(&self) -> impl Iterator<Item = &str> {
        let own = self.config.ignore.ignore_files.iter().map(String::as_str);
        own.chain(self.config.ignore.gitignore.then_some(".gitignore"))
    }

    pub fn root(&self) -> Folder {
        let mut folder = Folder {
            abs: self.config.source.clone(),
            rel: PathBuf::new(),
            layers: self.ignore_file_names().map(|_| Vec::new()).collect(),
            ignored: None,
            warnings: Vec::new(),
        };
        self.load_ignore_files(&mut folder);
        folder
    }

    fn load_ignore_files(&self, folder: &mut Folder) {
        for (i, name) in self.ignore_file_names().enumerate() {
            let file = folder.abs.join(name);
            // Like git, only regular files count. This also avoids blocking on a FIFO.
            if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
                continue;
            }
            let mut builder = GitignoreBuilder::new(&folder.abs);
            if let Some(error) = builder.add(&file) {
                folder.warnings.push(error.to_string());
            }
            match builder.build() {
                Ok(rules) => folder.layers[i].push(Arc::new(rules)),
                Err(error) => folder.warnings.push(format!("{}: {error}", file.display())),
            }
            folder.warnings.extend(bracket_warnings(&file, &folder.abs));
        }
    }

    fn ignored_by(&self, folder: &Folder, name: &OsStr, is_dir: bool) -> Option<Why> {
        if folder.ignored.is_some() {
            return folder.ignored.clone();
        }
        let path = folder.abs.join(name);
        for layer in &folder.layers {
            for rules in layer.iter().rev() {
                match rules.matched(&path, is_dir) {
                    Match::Ignore(glob) => {
                        return Some(Why::IgnoreFile {
                            file: glob.from().map(Into::into).unwrap_or_default(),
                            pattern: glob.original().into(),
                        });
                    }
                    // `!pattern` in the user's own file also wins over .gitignore.
                    Match::Whitelist(_) => return None,
                    Match::None => {}
                }
            }
        }
        None
    }

    pub fn folder(&self, parent: &Folder, name: &OsStr) -> FolderDecision {
        if parent.rel.as_os_str().is_empty() && name == STATE_DIR {
            return FolderDecision::Exclude(Why::StateFolder);
        }
        if parent.rel.as_os_str().is_empty() && is_system_folder(name) {
            return FolderDecision::Exclude(Why::SystemFolder);
        }
        let abs = parent.abs.join(name);
        if let Some(kind) = detect(&abs, name, &self.config.ignore.rebuildable) {
            return FolderDecision::Exclude(Why::Rebuildable { kind });
        }
        let rel = parent.rel.join(name);
        let unneeded = self.not_needed.iter().find(|p| p.covers(&rel));
        let ignored = match unneeded {
            Some(p) if parent.ignored.is_none() => Some(Why::NotNeeded {
                pattern: p.raw.clone(),
            }),
            _ => self.ignored_by(parent, name, true),
        };
        if let Some(why) = &ignored
            && self.always_keep.is_empty()
        {
            return FolderDecision::Exclude(why.clone());
        }
        let mut folder = Folder {
            abs,
            rel,
            layers: parent.layers.clone(),
            ignored,
            warnings: Vec::new(),
        };
        if folder.ignored.is_none() {
            self.load_ignore_files(&mut folder);
        }
        FolderDecision::Enter(folder)
    }

    /// For regular files and symbolic links.
    pub fn file(&self, folder: &Folder, name: &OsStr) -> Decision {
        let rel = folder.rel.join(name);
        let (method, compare_why) = self
            .compare
            .iter()
            .find(|(_, p, _)| p.matches(&rel, name))
            .map(|(number, p, method)| {
                let why = Why::CompareGroup {
                    number: *number,
                    pattern: p.raw.clone(),
                };
                (*method, why)
            })
            .unwrap_or((Method::SizeMtime, Why::Default));

        if let Some(p) = self.always_keep.iter().find(|p| p.matches(&rel, name)) {
            let why = Why::AlwaysKeep {
                pattern: p.raw.clone(),
            };
            return Decision::Include {
                method: Method::Hash,
                why,
            };
        }
        if let Some(p) = self.not_needed.iter().find(|p| p.matches(&rel, name)) {
            let pattern = p.raw.clone();
            return Decision::Exclude {
                why: Why::NotNeeded { pattern },
            };
        }
        if let Some(why) = self.ignored_by(folder, name, false) {
            return Decision::Exclude { why };
        }
        if method == Method::Skip {
            return Decision::Exclude { why: compare_why };
        }
        let is_vm = Path::new(name)
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|e| VM_IMAGES.contains(&e.to_ascii_lowercase().as_str()));
        match self.config.ignore.vm_images {
            VmImages::Skip if is_vm => Decision::Exclude { why: Why::VmImage },
            VmImages::Ask if is_vm => Decision::Ask { why: Why::VmImage },
            _ => Decision::Include {
                method,
                why: compare_why,
            },
        }
    }

    /// Answers "what happens to this file?" by walking down from the source folder
    /// with the same code a backup uses.
    pub fn explain(&self, rel: &Path) -> Decision {
        let mut folder = self.root();
        let mut parts: Vec<&OsStr> = rel.iter().collect();
        let last = parts.pop();
        for part in parts {
            match self.folder(&folder, part) {
                FolderDecision::Enter(next) => folder = next,
                FolderDecision::Exclude(why) => return Decision::Exclude { why },
            }
        }
        let Some(name) = last else {
            return Decision::Include {
                method: Method::SizeMtime,
                why: Why::Default,
            };
        };
        let is_dir = folder
            .abs
            .join(name)
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir());
        if !is_dir {
            return self.file(&folder, name);
        }
        match self.folder(&folder, name) {
            FolderDecision::Exclude(why) => Decision::Exclude { why },
            FolderDecision::Enter(Folder {
                ignored: Some(why), ..
            }) => Decision::Exclude { why },
            FolderDecision::Enter(_) => Decision::Include {
                method: Method::SizeMtime,
                why: Why::Default,
            },
        }
    }
}

fn is_system_folder(name: &OsStr) -> bool {
    const NAMES: [&str; 7] = [
        "$RECYCLE.BIN",
        "System Volume Information",
        "lost+found",
        ".Trashes",
        ".Spotlight-V100",
        ".fseventsd",
        ".DocumentRevisions-V100",
    ];
    let Some(name) = name.to_str() else {
        return false;
    };
    // `.Trash-1000` belongs to the user with that number.
    let trash = name
        .strip_prefix(".Trash-")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    trash || NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// `[02]-work/` in an ignore file means "0-work" or "2-work". When a folder with
/// that literal name sits next to the file, the writer almost surely meant the folder.
fn bracket_warnings(file: &Path, dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let suspicious: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.starts_with('#') && l.contains('[') && !l.contains("\\["))
        .collect();
    if suspicious.is_empty() {
        return Vec::new();
    }
    let names: Vec<OsString> = std::fs::read_dir(dir)
        .map(|it| it.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    let first = |line: &str| {
        let line = line.trim_start_matches('!').trim_start_matches('/');
        line.split('/').next().unwrap_or("").to_string()
    };
    suspicious
        .into_iter()
        .filter(|line| names.iter().any(|n| *n == *first(line)))
        .map(|line| {
            let fixed = line.replace('[', "\\[").replace(']', "\\]");
            format!(
                "{}: \"{line}\" does not match the folder with that name; write \"{fixed}\"",
                file.display()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn rules(root: &Path, extra: &str) -> Rules {
        // A full path on every system.
        let full = root.display();
        let text = format!("name='t'\nsource='{full}'\n{extra}\n[destination]\npath='{full}'\n");
        let mut config = Config::parse(&text).unwrap();
        config.source = root.into();
        Rules::new(config).unwrap()
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn included(rules: &Rules, rel: &str) -> bool {
        matches!(rules.explain(Path::new(rel)), Decision::Include { .. })
    }

    #[test]
    fn order_of_rules() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "app/package.json", "{}");
        write(root, "app/node_modules/x/index.js", "");
        write(root, "app/node_modules/x/.env", "");
        write(root, "app/.gitignore", ".env\ndist/\nsecret/\nkeep.bin\n");
        write(root, "app/.backupignore", "*.log\n!keep.bin\n");
        write(root, "app/secret/.env.local", "");
        write(root, "app/secret/other", "");
        write(root, "target/my-notes.txt", "");
        write(root, "crate/Cargo.toml", "");
        write(root, "crate/target/debug/x", "");
        write(root, "py/anything/pyvenv.cfg", "");
        write(root, "py/anything/lib/a.py", "");
        let r = rules(root, "");

        assert!(!included(&r, "app/node_modules/x/index.js"));
        assert!(!included(&r, "app/node_modules/x/.env"));
        assert!(included(&r, "app/.env"));
        assert!(included(&r, "app/secret/.env.local"));
        assert!(!included(&r, "app/secret/other"));
        assert!(!included(&r, "app/dist/a.js"));
        assert!(!included(&r, "app/x.log"));
        assert!(included(&r, "app/keep.bin"));
        assert!(included(&r, "target/my-notes.txt"));
        assert!(!included(&r, "crate/target/debug/x"));
        assert!(!included(&r, "py/anything/lib/a.py"));
    }

    #[test]
    fn whole_folders_nobody_needs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "app/.cache/a/b", "");
        write(root, "app/.cache/.env", "");
        write(root, ".Trash-1000/files/x", "");
        write(root, "app/.Trash-1000/x", "");
        let r = rules(root, "ignore.not_needed=['**/.cache/**']");
        let FolderDecision::Enter(app) = r.folder(&r.root(), OsStr::new("app")) else {
            panic!("left out");
        };
        let FolderDecision::Enter(cache) = r.folder(&app, OsStr::new(".cache")) else {
            panic!("a kept file may be inside");
        };
        assert!(cache.is_ignored(), "no empty folder in the backup");
        assert!(!included(&r, "app/.cache/a/b"));
        assert!(included(&r, "app/.cache/.env"));
        assert!(!included(&r, ".Trash-1000/files/x"));
        assert!(included(&r, "app/.Trash-1000/x"));
    }

    #[test]
    fn compare_groups() {
        let dir = tempfile::tempdir().unwrap();
        let r = rules(dir.path(), "");
        let method = |rel: &str| match r.explain(Path::new(rel)) {
            Decision::Include { method, .. } => method,
            other => panic!("{rel}: {other:?}"),
        };
        assert_eq!(method("a.py"), Method::Hash);
        assert_eq!(method("A.MP4"), Method::Size);
        assert_eq!(method("a.csv"), Method::SizeMtime);
        assert!(matches!(
            r.explain(Path::new("disk.QCOW2")),
            Decision::Ask { .. }
        ));
    }

    #[test]
    fn unescaped_brackets_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("[02]-work")).unwrap();
        fs::write(dir.path().join(".backupignore"), "[02]-work/\n*.[oa]\n").unwrap();
        let r = rules(dir.path(), "");
        let root = r.root();
        assert_eq!(root.warnings.len(), 1, "{:?}", root.warnings);
        assert!(root.warnings[0].contains("\\[02\\]-work/"));
        assert!(included(&r, "[02]-work/a.txt"));

        fs::write(dir.path().join(".backupignore"), "\\[02\\]-work/\n").unwrap();
        assert!(!included(&r, "[02]-work/a.txt"));
        assert!(r.root().warnings.is_empty());
    }
}
