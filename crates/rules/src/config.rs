use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

use crate::Rebuildable;

/// A commented example of a rules file, with paths of this system.
pub fn sample() -> String {
    let (source, dest) = if cfg!(windows) {
        ("C:/Users/me/work", "D:/BackUp/work")
    } else {
        ("/home/me/work", "/media/me/BackUp/work")
    };
    rules_for("work", Path::new(source), Path::new(dest))
}

/// The commented example, filled in.
pub fn rules_for(name: &str, source: &Path, dest: &Path) -> String {
    let quoted = |text: &str| toml::Value::from(text).to_string();
    let path = |path: &Path| quoted(&path.to_string_lossy());
    include_str!("sample.toml")
        .replacen("\"work\"", &quoted(name), 1)
        .replacen("\"/home/me/work\"", &path(source), 1)
        .replacen("\"/media/me/BackUp/work\"", &path(dest), 1)
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the rules file is not valid: {0}")]
    Syntax(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

/// How a file is compared with the copy in the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    /// Read everything on both sides.
    #[serde(rename = "hash")]
    Hash,
    /// Read only the start, middle and end. Fast, but not proof.
    #[serde(rename = "sample")]
    Sample,
    #[serde(rename = "size+mtime")]
    SizeMtime,
    #[serde(rename = "size")]
    Size,
    /// Leave the file out of the backup.
    #[serde(rename = "skip")]
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub source: PathBuf,
    pub destination: Destination,
    #[serde(default)]
    pub ignore: Ignore,
    #[serde(default = "default_compare")]
    pub compare: Vec<CompareGroup>,
    #[serde(default)]
    pub links: Links,
    #[serde(default)]
    pub safety: Safety,
    #[serde(default)]
    pub encrypt: Encrypt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    /// `uuid:XXXX`. When set, `path` is relative to wherever that disk is mounted.
    pub disk: Option<String>,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmImages {
    Ask,
    Copy,
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Ignore {
    pub gitignore: bool,
    pub ignore_files: Vec<String>,
    pub rebuildable: Vec<Rebuildable>,
    pub vm_images: VmImages,
    pub always_keep: Vec<String>,
    /// Never copied, and never asked about again.
    pub not_needed: Vec<String>,
}

impl Default for Ignore {
    fn default() -> Self {
        Self {
            gitignore: true,
            ignore_files: vec![".backupignore".into()],
            rebuildable: Rebuildable::ALL.to_vec(),
            vm_images: VmImages::Ask,
            always_keep: vec![".env*".into(), "*.sqlite".into()],
            not_needed: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompareGroup {
    #[serde(rename = "match")]
    pub patterns: Vec<String>,
    pub by: Method,
}

fn default_compare() -> Vec<CompareGroup> {
    let group = |patterns: &[&str], by| CompareGroup {
        patterns: patterns.iter().map(|p| p.to_string()).collect(),
        by,
    };
    vec![
        group(
            &[
                "*.py", "*.js", "*.ts", "*.rs", "*.md", "*.txt", "*.html", "*.toml", "*.json",
            ],
            Method::Hash,
        ),
        group(&["*.mp4", "*.mkv", "*.mov", "*.mp3", "*.wav"], Method::Size),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkPolicy {
    /// Create the same link in the destination.
    Keep,
    /// Only write it down, so a restore can create it again.
    Record,
    Skip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Links {
    pub supported: LinkPolicy,
    pub unsupported: LinkPolicy,
}

impl Default for Links {
    fn default() -> Self {
        Self {
            supported: LinkPolicy::Keep,
            unsupported: LinkPolicy::Record,
        }
    }
}

/// Files stored so that only a password opens them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Encrypt {
    #[serde(rename = "match")]
    pub patterns: Vec<String>,
    /// Names the key of the backup. Written when the password is set.
    pub key: Option<String>,
}

impl Encrypt {
    /// Suggested to someone who turns this on.
    pub const USUAL: [&str; 8] = [
        ".env*",
        "*.pem",
        "*.key",
        "*.p12",
        "*.pfx",
        "*.jks",
        "id_rsa",
        "id_ed25519",
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Replaced {
    Versions,
    Overwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoneFromSource {
    Archive,
    Leave,
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Safety {
    pub replaced: Replaced,
    pub gone_from_src: GoneFromSource,
    /// Old versions and archived files are removed after this many days. 0 keeps them forever.
    pub keep_days: u32,
    /// Give up on a file when nothing moved for this long.
    pub stall_seconds: u64,
}

impl Default for Safety {
    fn default() -> Self {
        Self {
            replaced: Replaced::Versions,
            gone_from_src: GoneFromSource::Archive,
            keep_days: 30,
            stall_seconds: 20,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.into(),
            source,
        })?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let fail = |message: String| Err(ConfigError::Invalid(message));
        if self.name.trim().is_empty() {
            return fail("`name` is empty".into());
        }
        if !self.source.is_absolute() {
            return fail("`source` must be a full path".into());
        }
        let path = &self.destination.path;
        match &self.destination.disk {
            Some(disk) => {
                if disk.strip_prefix("uuid:").is_none_or(|id| {
                    id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                }) {
                    return fail(format!(
                        "`disk = \"{disk}\"` should look like \"uuid:1234-ABCD\""
                    ));
                }
                if !path.components().all(|c| matches!(c, Component::Normal(_))) {
                    return fail(
                        "with `disk`, `path` must be a plain path inside that disk, like \"backup/work\"".into(),
                    );
                }
            }
            None if !path.is_absolute() => {
                return fail("without `disk`, `destination.path` must be a full path".into());
            }
            None => {}
        }
        if self.safety.stall_seconds == 0 {
            return fail("`stall_seconds` must be at least 1".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_is_valid() {
        Config::parse(&sample()).unwrap();
    }

    #[test]
    fn typos_are_reported_instead_of_ignored() {
        let text = "name='a'\nsource='/a'\n[destination]\npath='/b'\n[ignore]\ngitingore=false";
        let error = Config::parse(text).unwrap_err().to_string();
        assert!(error.contains("gitingore"), "{error}");
    }

    #[test]
    fn disk_path_cannot_escape_the_disk() {
        let source = std::env::temp_dir();
        let parse = |path: &str| {
            Config::parse(&format!(
                "name='a'\nsource='{}'\n[destination]\ndisk='uuid:AB'\npath='{path}'",
                source.display()
            ))
        };
        assert!(parse("x").is_ok());
        assert!(parse("../x").is_err());
        assert!(parse("/x").is_err());
    }
}
