use serde::Serialize;
use std::path::PathBuf;

/// Why a run does not even start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// The destination's disk is not connected.
    NoDisk,
    /// The destination folder does not exist.
    NoFolder,
    /// Source and destination lie inside each other.
    Overlap,
    /// The destination was never set up for a backup.
    NotReady,
    OtherBackup,
    InUse,
    /// Written by a newer version, or damaged.
    Unknown,
    NotEmpty,
    InsideBackup,
    /// Files are to be encrypted, but no password was set.
    NoKey,
    WrongPassword,
    ShortPassword,
    /// The backup holds encrypted files; opening them takes the password.
    Locked,
    /// The plan itself says no.
    Blocked,
}

/// Stops the whole run. Problems with a single file are an [`Issue`] instead.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{1}")]
    Refused(Refusal, String),
    /// Everything finished before that stays and is recorded.
    #[error("cancelled")]
    Cancelled,
    #[error("the backup index has a problem: {0}")]
    Index(String),
    #[error(
        "the disk stopped responding too many times, last at {0}. Check its health before trying again"
    )]
    DiskNotResponding(PathBuf),
    #[error("the destination stopped working: {0}")]
    DestinationLost(String),
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Self::Io { path, source }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum IssueKind {
    /// Could not be read or written.
    Io,
    /// Nothing moved for `stall_seconds`; the run went on without it.
    Stalled,
    /// Changed while it was being copied.
    Changing,
    /// FIFO, socket or device: there is no content to copy.
    Special,
    /// The destination cannot store a name this long.
    NameTooLong,
    /// The rules ask for a decision (virtual machine images).
    NeedsDecision,
    /// Something in the rules file or an ignore file looks wrong.
    Rules,
    /// Source and destination share a disk, so they would be lost together.
    SameDisk,
    /// Left out by an ignore file, but no tool can create it again.
    IgnoredButUnique,
    /// The stored copy no longer matches its recorded hash.
    Damaged,
    /// The stored copy is missing.
    Missing,
    /// Restored under another name: this disk does not tell `README` from `Readme`.
    NameTaken,
}

impl IssueKind {
    /// Notes tell the user something, but the backup is still complete.
    pub fn is_note(self) -> bool {
        matches!(
            self,
            Self::Special | Self::Rules | Self::SameDisk | Self::IgnoredButUnique | Self::NameTaken
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    #[serde(serialize_with = "pro_file_rules::lossy")]
    pub path: PathBuf,
    pub kind: IssueKind,
    pub message: String,
}

impl Issue {
    pub(crate) fn new(
        path: impl Into<PathBuf>,
        kind: IssueKind,
        message: impl std::fmt::Display,
    ) -> Self {
        Self {
            path: path.into(),
            kind,
            message: message.to_string(),
        }
    }
}
