use pro_file_rules::{Rebuildable, detect};
use std::fs;
use std::path::Path;

use crate::Item;
use crate::text::Needle;

pub const LIMIT: usize = 5_000;
const BATCH: usize = 200;

/// Looks for names below `root`, nearest folders first. Folders that a tool can
/// rebuild, and `.git`, are listed but not searched. Returns whether it stopped
/// at the limit.
pub fn search(
    root: &Path,
    needle: &Needle,
    go_on: &dyn Fn() -> bool,
    found: &mut dyn FnMut(Vec<Item>),
) -> bool {
    let (mut batch, mut total) = (Vec::new(), 0);
    let mut queue = std::collections::VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = queue.pop_front() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !go_on() {
                return false;
            }
            let (name, path) = (entry.file_name(), entry.path());
            if needle.found_in(&name.to_string_lossy())
                && let Ok(item) = Item::read(&path)
            {
                batch.push(item);
                total += 1;
                if total == LIMIT {
                    found(batch);
                    return true;
                }
            }
            // `file_type` does not follow links, so there are no loops.
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && name != ".git"
                && detect(&path, &name, &Rebuildable::ALL).is_none()
            {
                queue.push_back(path);
            }
        }
        if batch.len() >= BATCH || (total < BATCH && !batch.is_empty()) {
            found(std::mem::take(&mut batch));
        }
    }
    if !batch.is_empty() {
        found(batch);
    }
    false
}
