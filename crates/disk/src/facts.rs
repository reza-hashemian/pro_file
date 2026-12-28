use serde::Serialize;
use std::path::PathBuf;

/// What the disk says about itself (SMART).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Smart {
    /// The disk itself expects to fail soon.
    pub failing: bool,
    pub hours: Option<u64>,
    /// Celsius. `None` also when the disk reports something impossible.
    pub temperature: Option<i64>,
    /// Bad sectors that were replaced by spare ones.
    pub reallocated: u64,
    /// Sectors waiting for a decision: reading them failed at least once.
    pub pending: u64,
    /// Sectors that could not be read in the disk's own test.
    pub uncorrectable: u64,
    /// Reads that failed and were reported to the computer.
    pub reported: u64,
    /// Transfer errors, nearly always a cable.
    pub cable: u64,
    /// Percent of an SSD's life that is left.
    pub life: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Volume {
    /// `/dev/sdb2`
    pub device: String,
    pub label: String,
    pub fs: String,
    pub uuid: String,
    /// Where it starts on the drive, in bytes.
    pub offset: u64,
    pub size: u64,
    pub free: Option<u64>,
    #[serde(skip)]
    pub mounts: Vec<PathBuf>,
    pub read_only: bool,
    /// Errors the file system has counted in itself (ext4).
    pub errors: u64,
    /// The exact programs that `check` and `repair` start.
    pub check: Option<String>,
    pub repair: Option<String>,
    /// The running system lives here.
    pub system: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Drive {
    /// Stays the same when the disk is plugged in elsewhere.
    pub id: String,
    /// `/dev/sdb`
    pub device: String,
    pub model: String,
    pub bus: String,
    pub size: u64,
    /// `None` when the disk does not tell.
    pub spinning: Option<bool>,
    pub smart: Option<Smart>,
    pub volumes: Vec<Volume>,
}

/// One row of the ATA table: name, normalized value, threshold, readable value.
pub type AtaRow<'a> = (&'a str, i32, i32, i64);

pub fn smart_from_ata(failing: bool, seconds: u64, kelvin: f64, rows: &[AtaRow]) -> Smart {
    let find = |name: &str| rows.iter().find(|r| r.0 == name);
    let raw = |name: &str| find(name).map_or(0, |r| r.3.max(0) as u64);
    let life = [
        "ssd-life-left",
        "percent-lifetime-remaining",
        "media-wearout-indicator",
    ];
    Smart {
        // A threshold of zero means the row cannot fail.
        failing: failing || rows.iter().any(|r| r.2 > 0 && r.1 > 0 && r.1 <= r.2),
        hours: (seconds > 0).then_some(seconds / 3600),
        temperature: celsius(kelvin),
        reallocated: raw("reallocated-sector-count"),
        pending: raw("current-pending-sector"),
        uncorrectable: raw("offline-uncorrectable"),
        reported: raw("reported-uncorrect"),
        cable: raw("udma-crc-error-count"),
        life: life
            .iter()
            .find_map(|name| find(name))
            .map(|r| r.1 as u64)
            .filter(|percent| (1..=100).contains(percent)),
    }
}

pub fn smart_from_nvme(
    warnings: &[String],
    hours: u64,
    kelvin: f64,
    used: Option<u8>,
    media_errors: u64,
) -> Smart {
    Smart {
        failing: warnings.iter().any(|w| w != "temperature"),
        hours: Some(hours),
        temperature: celsius(kelvin),
        reported: media_errors,
        life: used.map(|used| 100u64.saturating_sub(used.into())),
        ..Smart::default()
    }
}

/// Some SSDs put their remaining life where the temperature belongs. No disk
/// works at 90 degrees, so such a number is not shown at all.
fn celsius(kelvin: f64) -> Option<i64> {
    let degrees = (kelvin - 273.15).round() as i64;
    (kelvin > 0.0 && (1..90).contains(&degrees)).then_some(degrees)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ata_rows() {
        let smart = smart_from_ata(
            false,
            11_257_200,
            299.15,
            &[
                ("reallocated-sector-count", 100, 36, 8),
                ("reported-uncorrect", 97, 0, 3),
                ("offline-uncorrectable", 100, 0, 8),
            ],
        );
        assert_eq!((smart.hours, smart.temperature), (Some(3127), Some(26)));
        assert_eq!(
            (smart.reallocated, smart.reported, smart.uncorrectable),
            (8, 3, 8)
        );
        assert!(!smart.failing);
        assert!(smart_from_ata(false, 0, 0.0, &[("spin-up-time", 20, 21, 0)]).failing);
    }

    #[test]
    fn impossible_temperature_is_left_out() {
        assert_eq!(smart_from_ata(false, 0, 369.15, &[]).temperature, None);
        assert_eq!(smart_from_ata(false, 0, 0.0, &[]).temperature, None);
    }

    #[test]
    fn nvme() {
        let hot = smart_from_nvme(&["temperature".into()], 5, 340.0, Some(120), 0);
        assert_eq!((hot.failing, hot.life), (false, Some(0)));
        assert!(smart_from_nvme(&["spare".into()], 5, 300.0, None, 0).failing);
    }
}
