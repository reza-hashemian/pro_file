use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use crate::Smart;

const DAY: u64 = 86_400;
const KEEP: usize = 400;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// Seconds since 1970.
    pub time: u64,
    pub reallocated: u64,
    pub pending: u64,
    pub uncorrectable: u64,
    pub reported: u64,
}

impl Reading {
    pub fn of(smart: &Smart) -> Self {
        Self {
            time: 0,
            reallocated: smart.reallocated,
            pending: smart.pending,
            uncorrectable: smart.uncorrectable,
            reported: smart.reported,
        }
    }

    /// A pending sector that gets replaced only moves between columns, so the
    /// sum does not grow by it.
    pub fn damage(&self) -> u64 {
        self.reallocated + self.pending.max(self.uncorrectable) + self.reported
    }
}

/// What was seen on one drive before. Kept by its serial number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub readings: Vec<Reading>,
    /// Volume UUID and when its files were rescued.
    pub rescued: BTreeMap<String, u64>,
}

fn file(dir: &Path, drive: &str) -> PathBuf {
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    dir.join(format!(
        "{}.json",
        drive.chars().map(plain).collect::<String>()
    ))
}

impl History {
    /// An unreadable history is an empty one: it is only a memory aid.
    pub fn load(dir: &Path, drive: &str) -> Self {
        fs::read(file(dir, drive))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path, drive: &str) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let (path, bytes) = (file(dir, drive), serde_json::to_vec(self)?);
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)
    }

    /// Keeps a reading when something changed, or once a day.
    pub fn add(&mut self, mut reading: Reading, now: u64) -> bool {
        reading.time = now;
        if let Some(last) = self.readings.last()
            && reading.damage() == last.damage()
            && now < last.time + DAY
        {
            return false;
        }
        self.readings.push(reading);
        let extra = self.readings.len().saturating_sub(KEEP);
        // The first reading stays: growth is measured from it.
        self.readings.drain(1..1 + extra);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_a_day_or_on_change_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = History::load(dir.path(), "a/../b");
        let bad = Reading {
            pending: 1,
            ..Reading::default()
        };
        assert!(history.add(Reading::default(), 10));
        assert!(!history.add(Reading::default(), 20));
        assert!(history.add(bad.clone(), 30));
        assert!(history.add(bad, 30 + DAY));
        history.save(dir.path(), "a/../b").unwrap();
        assert_eq!(History::load(dir.path(), "a/../b"), history);
        for day in 2..900 {
            history.add(Reading::default(), 30 + day * DAY);
        }
        assert_eq!(
            (history.readings.len(), history.readings[0].time),
            (KEEP, 10)
        );
    }
}
