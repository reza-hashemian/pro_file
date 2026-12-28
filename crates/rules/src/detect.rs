use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::path::Path;

/// A folder that a tool can create again. Recognised by what is in or next to
/// it, never by name alone: a folder you happened to call `target` is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rebuildable {
    PythonVenv,
    Node,
    Next,
    Rust,
    Pycache,
    Cachedir,
}

impl Rebuildable {
    pub const ALL: [Self; 6] = [
        Self::PythonVenv,
        Self::Node,
        Self::Next,
        Self::Rust,
        Self::Pycache,
        Self::Cachedir,
    ];

    fn matches(self, dir: &Path, name: &OsStr) -> bool {
        let inside = |file: &str| is_file(&dir.join(file));
        let beside = |file: &str| dir.parent().is_some_and(|p| is_file(&p.join(file)));
        match self {
            Self::PythonVenv => inside("pyvenv.cfg"),
            Self::Node => name == "node_modules" && beside("package.json"),
            Self::Next => name == ".next" && beside("package.json"),
            Self::Rust => name == "target" && beside("Cargo.toml"),
            Self::Pycache => name == "__pycache__",
            // https://bford.info/cachedir/
            Self::Cachedir => {
                use std::io::Read;
                let tag = dir.join("CACHEDIR.TAG");
                let mut start = [0u8; 43];
                is_file(&tag)
                    && std::fs::File::open(tag)
                        .and_then(|mut f| f.read_exact(&mut start))
                        .is_ok()
                    && &start == b"Signature: 8a477f597d28d172789f06886806bc55"
            }
        }
    }
}

// Not `Path::is_file`: that follows links, and opening a FIFO would block.
fn is_file(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_file())
}

pub fn detect(dir: &Path, name: &OsStr, enabled: &[Rebuildable]) -> Option<Rebuildable> {
    enabled.iter().copied().find(|kind| kind.matches(dir, name))
}
