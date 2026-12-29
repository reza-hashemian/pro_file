use serde::Serialize;
use std::io::{self, ErrorKind};
use std::path::Path;

/// The window translates the code. `detail` is the system's own message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
    NotFound,
    Denied,
    Exists,
    NoSpace,
    ReadOnly,
    InvalidName,
    NameTooLong,
    IntoItself,
    NoTrash,
    CannotUndo,
    /// Copied, but the original stayed because something in it was not copied.
    OriginalKept,
    Special,
    BadRequest,
    /// Something else is using it.
    Busy,
    /// Not on this system yet.
    Unsupported,
    /// The disk that belongs there is not connected.
    NoDisk,
    NoFolder,
    /// The folder has to be on another disk.
    OtherDisk,
    /// Source and destination lie inside each other.
    Overlap,
    /// The destination was never set up for this backup.
    NotReady,
    OtherBackup,
    /// Another program is using the backup.
    BackupBusy,
    BadBackup,
    NotEmpty,
    /// The rules file has a mistake; `detail` says where.
    BadRules,
    /// The file is not in the folder that is backed up.
    Outside,
    /// This disk cannot hold colour tags.
    NoTags,
    BadAddress,
    /// The server's fingerprint is new; `detail` shows it.
    UnknownServer,
    /// The server is not there or does not talk.
    NoAnswer,
    PlanGone,
    /// Files are to be encrypted, but the backup has no key yet.
    NoKey,
    WrongPassword,
    ShortPassword,
    /// Encrypted files need the password.
    Locked,
    /// Git is not installed.
    NoGit,
    /// `detail` has Git's own words.
    GitFailed,
    /// The project has no server to send to.
    NoRemote,
    BadBranchName,
    /// Docker is not installed.
    NoDocker,
    /// Docker is there without its Compose part.
    NoCompose,
    /// Docker's service does not answer.
    DockerOff,
    /// This person may not talk to Docker.
    DockerDenied,
    /// `detail` has Docker's own words.
    DockerFailed,
    /// Neither the new nor the old data could be written. `path` holds the old.
    VolumeBroken,
    DiskStuck,
    DiskLost,
    BadArchive,
    /// A name in an archive that points to a place outside of the new folder.
    LeadsOut,
    /// Not a kind of archive that can be read here.
    UnknownArchive,
    /// An archive in several files, and one of them is not there.
    PartMissing,
    Cancelled,
    Other,
}

#[derive(Debug, Clone, Serialize)]
pub struct Failure {
    pub code: Code,
    pub path: String,
    pub detail: String,
}

pub type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    pub fn new(code: Code, path: &Path, detail: impl ToString) -> Self {
        Self {
            code,
            path: path.to_string_lossy().into_owned(),
            detail: detail.to_string(),
        }
    }

    pub fn io(path: &Path, error: &io::Error) -> Self {
        let code = match error.kind() {
            ErrorKind::NotFound => Code::NotFound,
            ErrorKind::PermissionDenied => Code::Denied,
            ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => Code::Exists,
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Code::NoSpace,
            ErrorKind::ReadOnlyFilesystem => Code::ReadOnly,
            ErrorKind::InvalidFilename => Code::NameTooLong,
            ErrorKind::ResourceBusy => Code::Busy,
            ErrorKind::Unsupported => Code::Unsupported,
            _ => Code::Other,
        };
        Self::new(code, path, error)
    }
}

pub(crate) trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|e| Failure::io(path, &e))
    }
}
