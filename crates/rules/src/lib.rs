//! Decides what happens to each file in a backup: which rule applies and how
//! the file is compared with the copy that already exists.

mod answers;
mod config;
mod detect;
mod engine;
mod environment;

pub use answers::{change, decide, encrypt};
pub use config::*;
pub use detect::{Rebuildable, detect};
pub use engine::*;
pub use environment::*;
