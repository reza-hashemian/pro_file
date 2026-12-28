use serde::Serialize;

use crate::{Drive, History, Reading, Volume};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    /// Good to know.
    Note,
    /// Keep an eye on it.
    Watch,
    /// Files are at risk.
    Bad,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    /// The window has the text for it.
    pub code: &'static str,
    pub level: Level,
    pub n: u64,
    /// The volume it is about, if not the whole drive.
    pub device: Option<String>,
}

pub fn judge(drive: &Drive, history: &History) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut add = |code, level, n, device: Option<&Volume>| {
        found.push(Finding {
            code,
            level,
            n,
            device: device.map(|v| v.device.clone()),
        });
    };
    match &drive.smart {
        None => add("no-smart", Level::Note, 0, None),
        Some(smart) => {
            if smart.failing {
                add("failing", Level::Bad, 0, None);
            }
            let now = Reading::of(smart);
            let grown = history
                .readings
                .iter()
                .map(|old| now.damage().saturating_sub(old.damage()))
                .max()
                .unwrap_or(0);
            if grown > 0 {
                add("growing", Level::Bad, grown, None);
            }
            for (code, level, n) in [
                ("pending", Level::Bad, smart.pending),
                ("uncorrectable", Level::Bad, smart.uncorrectable),
                ("reallocated", Level::Watch, smart.reallocated),
                ("reported", Level::Watch, smart.reported),
                ("cable", Level::Note, smart.cable),
            ] {
                if n > 0 {
                    add(code, level, n, None);
                }
            }
            if let Some(left) = smart.life.filter(|left| *left <= 10) {
                add("worn", Level::Watch, left, None);
            }
            if let Some(hot) = smart.temperature.filter(|t| *t >= 60) {
                add("hot", Level::Watch, hot as u64, None);
            }
        }
    }
    for volume in &drive.volumes {
        if volume.errors > 0 {
            add("fs-errors", Level::Bad, volume.errors, Some(volume));
        }
        if volume.read_only && !volume.mounts.is_empty() {
            add("read-only", Level::Watch, 0, Some(volume));
        }
        if let Some(free) = volume.free
            && volume.size > 0
        {
            let percent = 100 - (free.min(volume.size) as u128 * 100 / volume.size as u128) as u64;
            if percent >= 90 {
                add("full", Level::Watch, percent, Some(volume));
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.level));
    found
}

/// `Note` means healthy.
pub fn verdict(findings: &[Finding]) -> Level {
    findings
        .iter()
        .map(|f| f.level)
        .max()
        .unwrap_or(Level::Note)
}

/// Why a volume may not be repaired now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lock {
    /// The running system is on it.
    System,
    /// The disk is dying and its files were not rescued yet. Repairing writes
    /// a lot and can finish it off.
    RescueFirst,
    NoTool,
}

pub fn lock(drive: &Drive, volume: &Volume, history: &History) -> Option<Lock> {
    let dying = drive
        .smart
        .as_ref()
        .is_some_and(|smart| smart.failing || smart.pending > 0 || smart.uncorrectable > 0);
    if volume.system {
        Some(Lock::System)
    } else if volume.repair.is_none() {
        Some(Lock::NoTool)
    } else if dying && !history.rescued.contains_key(&volume.uuid) {
        Some(Lock::RescueFirst)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Smart;

    fn drive(smart: Smart) -> Drive {
        Drive {
            smart: Some(smart),
            volumes: vec![Volume {
                device: "/dev/x1".into(),
                uuid: "u".into(),
                repair: Some("fix".into()),
                ..Volume::default()
            }],
            ..Drive::default()
        }
    }

    fn codes(drive: &Drive, history: &History) -> Vec<&'static str> {
        judge(drive, history).iter().map(|f| f.code).collect()
    }

    #[test]
    fn a_healthy_disk_says_nothing() {
        let ok = drive(Smart::default());
        assert!(judge(&ok, &History::default()).is_empty());
        assert_eq!(verdict(&[]), Level::Note);
        assert_eq!(lock(&ok, &ok.volumes[0], &History::default()), None);
    }

    #[test]
    fn unreadable_sectors_lock_repair_until_files_are_rescued() {
        let bad = drive(Smart {
            uncorrectable: 8,
            reallocated: 8,
            ..Smart::default()
        });
        let mut history = History::default();
        assert_eq!(codes(&bad, &history), ["uncorrectable", "reallocated"]);
        assert_eq!(verdict(&judge(&bad, &history)), Level::Bad);
        let volume = &bad.volumes[0];
        assert_eq!(lock(&bad, volume, &history), Some(Lock::RescueFirst));
        history.rescued.insert("u".into(), 1);
        assert_eq!(lock(&bad, volume, &history), None);
    }

    #[test]
    fn growing_damage_is_worse_than_old_damage() {
        let now = drive(Smart {
            reallocated: 9,
            ..Smart::default()
        });
        let mut history = History::default();
        history.readings.push(Reading {
            reallocated: 9,
            ..Reading::default()
        });
        assert_eq!(codes(&now, &history), ["reallocated"]);
        history.readings.insert(0, Reading::default());
        assert_eq!(codes(&now, &history), ["growing", "reallocated"]);
    }

    #[test]
    fn volumes() {
        let mut d = drive(Smart::default());
        d.volumes[0].size = 100;
        d.volumes[0].free = Some(4);
        d.volumes[0].errors = 2;
        assert_eq!(codes(&d, &History::default()), ["fs-errors", "full"]);
        d.volumes[0].system = true;
        let locked = lock(&d, &d.volumes[0], &History::default());
        assert_eq!(locked, Some(Lock::System));
    }
}
