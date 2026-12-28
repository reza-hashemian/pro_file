//! Windows and macOS: not built yet. Saying so is better than guessing.

use std::io;

use crate::{Drive, Source, Volume};

fn no<T>() -> io::Result<T> {
    Err(io::ErrorKind::Unsupported.into())
}

pub fn drives() -> io::Result<Vec<Drive>> {
    no()
}
pub fn check(_: &Volume) -> io::Result<bool> {
    no()
}
pub fn repair(_: &Volume) -> io::Result<bool> {
    no()
}
pub fn log_errors(_: &Drive) -> Option<u64> {
    None
}
pub fn open_raw(_: &Drive) -> io::Result<Box<dyn Source>> {
    no()
}
