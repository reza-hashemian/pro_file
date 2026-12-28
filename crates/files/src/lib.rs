//! Everything the window does with files. The window itself only draws.

mod api;
mod backups;
mod error;
mod git;
mod health;
mod insight;
mod list;
mod ops;
mod places;
mod preview;
mod search;
mod server;
mod tags;
pub mod text;
mod trashcan;

pub use api::App;
pub use error::{Code, Failure};
pub use list::{Item, ItemKind, list, path_of, token_of};
pub use ops::{Control, OnConflict, Outcome, Progress, Transfer, free_name};
pub use preview::Picture;
#[cfg(windows)]
pub use pro_file_disk::helper as disk_helper;
