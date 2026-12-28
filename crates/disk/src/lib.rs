//! Finds out how healthy a disk is, saves files from a dying one, and repairs
//! file systems. Everything here only reads, except `repair` and the
//! destination of `rescue`.

mod facts;
mod history;
mod judge;
#[cfg(target_os = "linux")]
mod owners;
mod rescue;
mod scan;
mod strays;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(not(target_os = "linux"))]
#[path = "other.rs"]
mod system;

pub use facts::{Drive, Smart, Volume, smart_from_ata, smart_from_nvme};
pub use history::{History, Reading};
pub use judge::{Finding, Level, Lock, judge, lock, verdict};
#[cfg(target_os = "linux")]
pub use owners::files_at;
pub use rescue::{Rescued, rescue, rescue_with};
pub use scan::{CELLS, Cell, Range, Scan, Source, scan};
pub use strays::strays;
pub use system::{check, drives, log_errors, open_raw, repair};

/// Asked between steps. An error stops the work; it may also wait (pause).
pub type GoOn<'a> = &'a dyn Fn() -> std::io::Result<()>;
