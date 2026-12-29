//! Everything the window does with files. The window itself only draws.

mod api;
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod backdrop;
mod backups;
mod batches;
// Every system draws covers in its own way and leaves the others unused.
#[cfg_attr(not(target_os = "linux"), allow(dead_code, unused_imports))]
mod covers;
mod desktop;
mod docker;
mod error;
mod git;
mod health;
mod insight;
mod lan;
mod list;
mod ops;
mod page;
mod places;
mod preview;
mod programs;
mod search;
mod server;
#[cfg(windows)]
mod shown;
mod tags;
pub mod text;
mod trashcan;
mod unpack;
mod volumes;

pub use api::App;
pub use desktop::{Show, read_address};
pub use error::{Code, Failure};
pub use list::{Item, ItemKind, list, path_of, token_of};
pub use ops::{Control, OnConflict, Outcome, Progress, Transfer, free_name};
pub use preview::Picture;
#[cfg(windows)]
pub use pro_file_disk::helper as disk_helper;
#[cfg(windows)]
pub use shown::choices;
