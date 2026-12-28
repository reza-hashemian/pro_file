//! The backup engine: scan the source, plan, then copy safely.

pub mod copy;
mod dest;
mod error;
mod exec;
mod index;
pub mod names;
mod plan;
mod restore;
mod scan;
mod seal;
mod setup;
pub mod time;
mod worker;

pub use dest::{Caps, Destination};
pub use error::{Error, Issue, IssueKind, Refusal};
pub use exec::{Event, Report, execute};
pub use index::Record;
pub use plan::{Action, Blocked, Gone, Options, Plan, Reason, Step, plan};
pub use restore::{RestoreReport, VerifyReport, restore, verify};
pub use scan::{Entry, EntryKind, Excluded};
pub use seal::{Key, Sealed};
pub use setup::{Environments, Setup, setup_steps};
pub use worker::{Brake, JobError, Token, Worker};
