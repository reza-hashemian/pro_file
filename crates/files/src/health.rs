//! The disk health page: joins `pro-file-disk` with the jobs and events of the window.

use pro_file_disk::{Drive, History, Range, Reading, Rescued, Scan, Volume};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::api::{App, answer};
use crate::error::{At, Code, Failure, Result};
use crate::ops::Control;
use crate::{path_of, token_of};

#[derive(Deserialize)]
pub struct Repair {
    device: String,
    /// What the person was shown and agreed to.
    command: String,
}

#[derive(Deserialize)]
pub struct Look {
    device: String,
    quick: bool,
}

#[derive(Deserialize)]
pub struct Save {
    device: String,
    to: String,
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn memory() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("pro-file/disks")
}

/// The volume and its drive, read again each time: disks come and go.
fn find(device: &str) -> Result<(Drive, Volume)> {
    let path = Path::new(device);
    pro_file_disk::drives()
        .at(path)?
        .into_iter()
        .find_map(|drive| {
            let volume = drive.volumes.iter().find(|v| v.device == device)?.clone();
            Some((drive, volume))
        })
        .ok_or_else(|| Failure::new(Code::NotFound, path, "no such disk"))
}

fn stopped(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Interrupted
}

/// Where the bad places of a drive lie inside one of its volumes.
fn inside(volume: &Volume, bad: &[Range]) -> Vec<Range> {
    let end = volume.offset + volume.size;
    bad.iter()
        .filter(|r| r.start < end && r.start + r.len > volume.offset)
        .map(|r| {
            let start = r.start.max(volume.offset);
            Range {
                start: start - volume.offset,
                len: (r.start + r.len).min(end) - start,
            }
        })
        .collect()
}

impl App {
    /// How each volume's disk is doing, for the dots in the sidebar.
    pub(crate) fn health_all(&self) -> Result<Value> {
        let drives = pro_file_disk::drives().at(Path::new(""))?;
        let mut all = serde_json::Map::new();
        for drive in &drives {
            let history = remember(drive);
            let findings = pro_file_disk::judge(drive, &history);
            // Things about one volume say nothing about its neighbours.
            for volume in &drive.volumes {
                let about = |f: &&pro_file_disk::Finding| {
                    f.code != "full" && f.device.as_ref().is_none_or(|d| *d == volume.device)
                };
                let mine: Vec<_> = findings.iter().filter(about).cloned().collect();
                all.insert(volume.device.clone(), json!(pro_file_disk::verdict(&mine)));
            }
        }
        Ok(all.into())
    }

    pub(crate) fn health(&self, device: &str) -> Result<Value> {
        let (drive, volume) = find(device)?;
        let history = remember(&drive);
        let findings = pro_file_disk::judge(&drive, &history);
        let volumes: Vec<Value> = drive
            .volumes
            .iter()
            .map(|v| {
                let mut value = json!(v);
                value["lock"] = json!(pro_file_disk::lock(&drive, v, &history));
                value["mounted"] = json!(!v.mounts.is_empty());
                value["rescued"] = json!(history.rescued.get(&v.uuid));
                value
            })
            .collect();
        let strays: Vec<Value> = if volume.system { strays() } else { Vec::new() };
        let mut about = json!(drive);
        about["volumes"] = volumes.into();
        answer(json!({
            "drive": about,
            "findings": findings,
            "verdict": pro_file_disk::verdict(&findings),
            "first": history.readings.first(),
            "log": pro_file_disk::log_errors(&drive),
            "strays": strays,
        }))
    }

    /// Only looks. The volume must not be mounted, or the answer means nothing.
    pub(crate) fn health_check(&self, device: &str) -> Result<Value> {
        let (_, volume) = find(device)?;
        not_mounted(&volume)?;
        answer(pro_file_disk::check(&volume).at(Path::new(device))?)
    }

    pub(crate) fn health_repair(&self, input: &Repair) -> Result<Value> {
        let path = Path::new(&input.device);
        let (drive, volume) = find(&input.device)?;
        let history = History::load(&memory(), &drive.id);
        if let Some(lock) = pro_file_disk::lock(&drive, &volume, &history) {
            return Err(Failure::new(Code::Denied, path, format!("{lock:?}")));
        }
        not_mounted(&volume)?;
        if volume.repair.as_ref() != Some(&input.command) {
            return Err(Failure::new(Code::BadRequest, path, "another command"));
        }
        answer(pro_file_disk::repair(&volume).at(path)?)
    }

    /// Reads the surface of the drive. Results come as `scan` events.
    pub(crate) fn health_scan(&self, input: Look) -> Result<Value> {
        let path = Path::new(&input.device);
        let (drive, _) = find(&input.device)?;
        // May wait for the password, so before the job starts.
        let mut source = pro_file_disk::open_raw(&drive).at(path)?;
        let (id, control) = self.new_job();
        let app = self.clone();
        std::thread::spawn(move || {
            let tell = |state: &str, scan: &Scan, more: Value| {
                let mut event = json!({
                    "type": "scan", "id": id, "device": input.device, "state": state,
                    "map": scan.map(), "read": scan.read, "total": scan.total,
                    "speed": scan.speed, "slow": scan.slow, "bad": scan.bad_bytes(),
                });
                for (key, value) in more.as_object().into_iter().flatten() {
                    event[key] = value.clone();
                }
                app.send(event);
            };
            let go_on = || control.check();
            let result = pro_file_disk::scan(&mut *source, input.quick, &go_on, &mut |scan| {
                tell("running", scan, Value::Null);
            });
            match result {
                Ok(scan) => {
                    let owners = owners(&drive, &scan.bad, &control);
                    tell("done", &scan, owners);
                }
                Err(e) => app.send(json!({
                    "type": "scan", "id": id, "device": input.device,
                    "state": if stopped(&e) { "cancelled" } else { "failed" },
                    "error": Failure::io(Path::new(&drive.device), &e),
                })),
            }
            app.end_job(id);
        });
        answer(id)
    }

    /// Saves what can still be read into a new folder on another disk.
    pub(crate) fn health_rescue(&self, input: &Save) -> Result<Value> {
        let to = path_of(&input.to)?;
        let drives = pro_file_disk::drives().at(&to)?;
        let (drive, volume) = find(&input.device)?;
        if home_of(&drives, &to).is_none_or(|d| d.id == drive.id) {
            let why = "the destination must be on another disk";
            return Err(Failure::new(Code::IntoItself, &to, why));
        }
        answer(self.start_rescue(&drive, &volume, &to, memory())?)
    }

    fn start_rescue(
        &self,
        drive: &Drive,
        volume: &Volume,
        to: &Path,
        memory: PathBuf,
    ) -> Result<u64> {
        let Some(from) = volume.mounts.first().cloned() else {
            let device = Path::new(&volume.device);
            return Err(Failure::new(Code::BadRequest, device, "not mounted"));
        };
        let name = if volume.label.is_empty() {
            "disk"
        } else {
            &volume.label
        };
        // The same folder every time, so a stopped rescue goes on where it was.
        let to = to.join(format!("{} - rescued", name.replace('/', "_")));
        let (id, control) = self.new_job();
        let (app, drive_id, uuid) = (self.clone(), drive.id.clone(), volume.uuid.clone());
        std::thread::spawn(move || {
            let base = json!({ "type": "job", "id": id, "label": "rescue", "count": 1 });
            let send = |more: Value| {
                let mut event = base.clone();
                for (key, value) in more.as_object().into_iter().flatten() {
                    event[key] = value.clone();
                }
                app.send(event);
            };
            let mut told: Option<Instant> = None;
            let progress = |r: &Rescued| {
                json!({
                    "bytes": r.bytes, "total_bytes": r.total_bytes,
                    "files": r.files, "total_files": r.total_files,
                    "current": r.current,
                })
            };
            let go_on = || control.check();
            let result = pro_file_disk::rescue(&from, &to, &go_on, &mut |r| {
                if told.is_none_or(|t| t.elapsed() > Duration::from_millis(120)) {
                    told = Some(Instant::now());
                    send(json!({ "state": "running", "progress": progress(r) }));
                }
            });
            app.end_job(id);
            match result {
                Ok(done) => {
                    let mut history = History::load(&memory, &drive_id);
                    history.rescued.insert(uuid, now());
                    let _ = history.save(&memory, &drive_id);
                    let _ = fs::write(to.join("pro-file-rescue.txt"), report(&done));
                    send(json!({
                        "state": "done", "problems": [], "created": [token_of(&to)],
                        "rescued": {
                            "to": token_of(&to), "files": done.files,
                            "damaged": done.damaged.len(), "lost": done.lost.len(),
                        },
                    }));
                }
                Err(e) if stopped(&e) => {
                    send(json!({ "state": "cancelled", "problems": [], "created": [] }));
                }
                Err(e) => send(json!({
                    "state": "done", "problems": [Failure::io(&to, &e)], "created": [],
                })),
            }
        });
        Ok(id)
    }
}

fn not_mounted(volume: &Volume) -> Result<()> {
    if volume.online || volume.mounts.is_empty() {
        return Ok(());
    }
    Err(Failure::io(
        Path::new(&volume.device),
        &io::ErrorKind::ResourceBusy.into(),
    ))
}

/// Adds today's reading to what is remembered about the drive.
fn remember(drive: &Drive) -> History {
    let mut history = History::load(&memory(), &drive.id);
    if let Some(smart) = &drive.smart
        && history.add(Reading::of(smart), now())
    {
        let _ = history.save(&memory(), &drive.id);
    }
    history
}

/// The drive a path is on.
fn home_of<'a>(drives: &'a [Drive], path: &Path) -> Option<&'a Drive> {
    let depth = |d: &Drive| {
        let mounts = d.volumes.iter().flat_map(|v| &v.mounts);
        let depths = mounts.filter(|m| path.starts_with(m));
        depths.map(|m| m.components().count()).max()
    };
    drives
        .iter()
        .filter(|d| depth(d).is_some())
        .max_by_key(|d| depth(d))
}

fn strays() -> Vec<Value> {
    let user = std::env::var("USER").unwrap_or_default();
    let parents = ["/media", "/run/media"].map(|p| Path::new(p).join(&user));
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let mounts: Vec<PathBuf> = mounts
        .lines()
        .filter_map(|l| l.split(' ').nth(1))
        .map(|m| unescape(m).into())
        .collect();
    pro_file_disk::strays(&parents, &mounts)
        .iter()
        .map(|p| json!({ "name": p.to_string_lossy(), "path": token_of(p) }))
        .collect()
}

/// `/proc/self/mounts` writes a space as `\040`.
fn unescape(text: &str) -> String {
    let pairs = [
        ("\\040", " "),
        ("\\011", "\t"),
        ("\\012", "\n"),
        ("\\134", "\\"),
    ];
    pairs
        .iter()
        .fold(text.to_owned(), |text, (from, to)| text.replace(from, to))
}

fn owners(drive: &Drive, bad: &[Range], control: &Control) -> Value {
    let (mut files, mut unknown) = (Vec::<String>::new(), false);
    for volume in &drive.volumes {
        let places = inside(volume, bad);
        if places.is_empty() {
            continue;
        }
        #[cfg(target_os = "linux")]
        if let Some(mount) = volume.mounts.first()
            && let Ok(found) = pro_file_disk::files_at(mount, &places, &|| control.check())
        {
            files.extend(found.iter().map(|p| p.to_string_lossy().into_owned()));
            continue;
        }
        let _ = control;
        unknown = true;
    }
    json!({ "files": std::mem::take(&mut files), "unknown": unknown })
}

fn report(done: &Rescued) -> String {
    let mut text = format!("{} of {} files were saved.\n", done.files, done.total_files);
    if !done.damaged.is_empty() {
        text += "\nDamaged. Missing parts are filled with zeros:\n";
        for file in &done.damaged {
            text += &format!("{}\t{} bytes missing\n", file.path.display(), file.missing);
        }
    }
    if !done.lost.is_empty() {
        text += "\nCould not be saved:\n";
        for (path, why) in &done.lost {
            text += &format!("{}\t{why}\n", path.display());
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn volume(offset: u64, size: u64) -> Volume {
        Volume {
            offset,
            size,
            ..Volume::default()
        }
    }

    #[test]
    fn bad_places_are_translated_into_the_volume() {
        let range = |start, len| Range { start, len };
        let bad = [range(0, 10), range(95, 10), range(150, 5), range(195, 10)];
        let inner = inside(&volume(100, 100), &bad);
        assert_eq!(inner, [range(0, 5), range(50, 5), range(95, 5)]);
    }

    #[test]
    fn the_deepest_mount_wins() {
        let drive = |id: &str, mount: &str| Drive {
            id: id.into(),
            volumes: vec![Volume {
                mounts: vec![mount.into()],
                ..Volume::default()
            }],
            ..Drive::default()
        };
        let drives = [drive("sys", "/"), drive("usb", "/media/me/My Disk")];
        let id = |path: &str| home_of(&drives, Path::new(path)).map(|d| d.id.as_str());
        assert_eq!(id("/media/me/My Disk/x"), Some("usb"));
        assert_eq!(id("/media/me/My Disk 2"), Some("sys"));
        assert_eq!(unescape("/media/me/My\\040Disk"), "/media/me/My Disk");
    }

    #[test]
    fn a_rescue_saves_reports_and_opens_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("sick"), dir.path().join("other"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir(&to).unwrap();
        fs::write(from.join("عکس.jpg"), "data").unwrap();
        let (send, events) = mpsc::channel();
        let send = std::sync::Mutex::new(send);
        let app = App::new(dir.path().join("cache"), move |e| {
            let _ = send.lock().unwrap().send(e);
        });
        let sick = Volume {
            label: "BackUp".into(),
            uuid: "u1".into(),
            mounts: vec![from],
            ..Volume::default()
        };
        let drive = Drive {
            id: "d1".into(),
            ..Drive::default()
        };
        let memory = dir.path().join("memory");
        app.start_rescue(&drive, &sick, &to, memory.clone())
            .unwrap();
        let end = events.iter().find(|e| e["state"] != "running").unwrap();
        assert_eq!(end["rescued"]["files"], 1, "{end}");
        let saved = to.join("BackUp - rescued");
        assert_eq!(fs::read_to_string(saved.join("عکس.jpg")).unwrap(), "data");
        let text = fs::read_to_string(saved.join("pro-file-rescue.txt")).unwrap();
        assert!(text.starts_with("1 of 1 files"));
        assert!(History::load(&memory, "d1").rescued.contains_key("u1"));
    }
}
