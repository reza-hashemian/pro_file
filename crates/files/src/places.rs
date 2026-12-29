use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Code, Failure, Result};
use crate::token_of;

#[derive(Serialize)]
pub struct Place {
    pub kind: &'static str,
    pub path: String,
}

pub fn places() -> Vec<Place> {
    let known: [(&str, Option<PathBuf>); 7] = [
        ("home", dirs::home_dir()),
        ("desktop", dirs::desktop_dir()),
        ("documents", dirs::document_dir()),
        ("downloads", dirs::download_dir()),
        ("pictures", dirs::picture_dir()),
        ("music", dirs::audio_dir()),
        ("videos", dirs::video_dir()),
    ];
    let home = dirs::home_dir();
    known
        .into_iter()
        .filter_map(|(kind, path)| Some((kind, path?)))
        // An unset XDG folder points at the home folder itself.
        .filter(|(kind, path)| *kind == "home" || (Some(path) != home.as_ref() && path.is_dir()))
        .map(|(kind, path)| Place {
            kind,
            path: token_of(&path),
        })
        .collect()
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Disk {
    pub name: String,
    /// Names the disk itself, wherever it is mounted: `uuid:…` where the system tells.
    pub id: Option<String>,
    /// What `mount`, `unmount` and the health page need. `None` where there is none.
    pub device: Option<String>,
    /// It can be mounted and ejected from here.
    pub eject: bool,
    pub path: Option<String>,
    pub fs: String,
    pub total: u64,
    pub free: u64,
    /// The disk the system runs from. It cannot be ejected.
    pub system: bool,
    /// A folder of another computer.
    pub network: bool,
}

fn with_space(mut disk: Disk, at: Option<&Path>) -> Disk {
    if let Some(at) = at {
        disk.path = Some(token_of(at));
        disk.free = fs4::available_space(at).unwrap_or(0);
        disk.total = fs4::total_space(at).unwrap_or(disk.total);
    }
    disk
}

#[cfg(target_os = "linux")]
pub fn disks() -> Vec<Disk> {
    let output = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "PATH,LABEL,FSTYPE,SIZE,MOUNTPOINTS,TYPE,UUID",
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    parse_lsblk(&output.stdout)
        .into_iter()
        .map(|(disk, at)| with_space(disk, at.as_deref()))
        .collect()
}

#[cfg(target_os = "linux")]
fn parse_lsblk(json: &[u8]) -> Vec<(Disk, Option<PathBuf>)> {
    fn walk(node: &serde_json::Value, out: &mut Vec<(Disk, Option<PathBuf>)>) {
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, out);
        }
        let text = |key: &str| node[key].as_str().unwrap_or_default().to_owned();
        let (fs, kind) = (text("fstype"), text("type"));
        let hidden = [
            "",
            "swap",
            "squashfs",
            "crypto_LUKS",
            "LVM2_member",
            "linux_raid_member",
        ];
        if hidden.contains(&fs.as_str()) || kind == "loop" {
            return;
        }
        let mounts: Vec<&str> = node["mountpoints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m.as_str())
            .collect();
        if mounts.iter().any(|m| m.starts_with("/boot")) {
            return;
        }
        let system = mounts.contains(&"/");
        let at = if system {
            Some("/")
        } else {
            mounts.first().copied()
        };
        let device = text("path");
        let label = text("label");
        let name = match label.as_str() {
            "" => device.trim_start_matches("/dev/").to_owned(),
            _ => label,
        };
        let id = node["uuid"].as_str().filter(|id| !id.is_empty());
        let disk = Disk {
            name,
            id: id.map(|id| format!("uuid:{id}")),
            device: Some(device),
            eject: !system,
            path: None,
            fs,
            total: node["size"].as_u64().unwrap_or(0),
            free: 0,
            system,
            network: false,
        };
        out.push((disk, at.map(PathBuf::from)));
    }
    let root: serde_json::Value = serde_json::from_slice(json).unwrap_or_default();
    let mut out = Vec::new();
    for device in root["blockdevices"].as_array().into_iter().flatten() {
        walk(device, &mut out);
    }
    out.sort_by_key(|(disk, _)| !disk.system);
    out
}

#[cfg(not(target_os = "linux"))]
pub fn disks() -> Vec<Disk> {
    let mut found: Vec<Disk> = sysinfo::Disks::new_with_refreshed_list()
        .iter()
        .filter(|d| !d.mount_point().starts_with("/System/Volumes"))
        .map(|d| {
            let at = d.mount_point();
            let label = d.name().to_string_lossy().into_owned();
            // On Windows the window adds the letter, and a word for disks without a name.
            let name = if label.is_empty() && !cfg!(windows) {
                at.display().to_string()
            } else {
                label
            };
            // `D:` is also the name the health page knows it by.
            let letter = at.to_string_lossy().trim_end_matches('\\').to_owned();
            let system = if cfg!(windows) {
                std::env::var("SystemDrive").is_ok_and(|s| s.eq_ignore_ascii_case(&letter))
            } else {
                at == Path::new("/")
            };
            // Letters move from disk to disk. The name and the size stay.
            let id = format!("label:{name}:{}", d.total_space());
            let disk = Disk {
                name,
                id: Some(id),
                device: cfg!(windows).then_some(letter),
                eject: false,
                path: None,
                fs: d.file_system().to_string_lossy().into_owned(),
                total: 0,
                free: 0,
                system,
                network: false,
            };
            with_space(disk, Some(at))
        })
        .collect();
    found.sort_by_key(|d| !d.system);
    found
}

/// Mounts or unmounts through UDisks, the way the desktop itself does it.
pub fn udisks(action: &str, device: &str) -> Result<()> {
    let known = disks()
        .iter()
        .any(|d| d.device.as_deref() == Some(device) && !d.system);
    let path = Path::new(device);
    if !known {
        return Err(Failure::new(Code::BadRequest, path, "unknown disk"));
    }
    let output = Command::new("udisksctl")
        .args([action, "--block-device", device])
        .output()
        .map_err(|e| Failure::io(path, &e))?;
    let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    // The desktop may have been faster.
    let already = action == "mount" && message.contains("Error.AlreadyMounted");
    if output.status.success() || already {
        return Ok(());
    }
    if message.contains("Error.DeviceBusy") {
        return Err(Failure::new(Code::Busy, path, message));
    }
    Err(Failure::new(Code::Other, path, message))
}

pub fn open_terminal(dir: &Path) -> Result<()> {
    let candidates: &[(&str, &[&str])] = if cfg!(windows) {
        &[("wt", &["-d", "."]), ("cmd", &["/c", "start", "cmd"])]
    } else if cfg!(target_os = "macos") {
        &[("open", &["-a", "Terminal", "."])]
    } else {
        &[
            ("x-terminal-emulator", &[]),
            ("gnome-terminal", &[]),
            ("konsole", &[]),
            ("xterm", &[]),
        ]
    };
    start_first(dir, candidates, &[])
}

/// Starts the first of these programs that is installed.
fn start_first(dir: &Path, candidates: &[(&str, &[&str])], words: &[&str]) -> Result<()> {
    for (program, args) in candidates {
        let mut command = Command::new(program);
        command.args(*args).args(words).current_dir(dir);
        if let Ok(mut child) = command.spawn() {
            // Collected when it ends, so no zombie process stays behind.
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
    }
    Err(Failure::new(
        Code::NotFound,
        dir,
        "no terminal program found",
    ))
}

/// Opens a terminal that runs one program, such as a shell inside a container.
pub(crate) fn run_in_terminal(dir: &Path, words: &[&str]) -> Result<()> {
    if cfg!(target_os = "macos") {
        let quoted = words
            .iter()
            .map(|w| format!("'{}'", w.replace('\'', "'\\''")));
        let line = quoted.collect::<Vec<_>>().join(" ");
        let line = line.replace('\\', "\\\\").replace('"', "\\\"");
        let script =
            format!("tell application \"Terminal\"\nactivate\ndo script \"{line}\"\nend tell");
        return start_first(dir, &[("osascript", &["-e", &script])], &[]);
    }
    if cfg!(windows) {
        let candidates: &[(&str, &[&str])] = &[("wt", &["-d", "."]), ("cmd", &["/c", "start", ""])];
        return start_first(dir, candidates, words);
    }
    let candidates: &[(&str, &[&str])] = &[
        ("x-terminal-emulator", &["-e"]),
        ("gnome-terminal", &["--"]),
        ("konsole", &["-e"]),
        ("xterm", &["-e"]),
    ];
    start_first(dir, candidates, words)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn disks_from_lsblk() {
        let json = br#"{"blockdevices":[
          {"path":"/dev/loop0","label":null,"fstype":"squashfs","size":1,"mountpoints":["/snap/x"],"type":"loop"},
          {"path":"/dev/sda","label":null,"fstype":null,"size":9,"mountpoints":[null],"type":"disk","children":[
            {"path":"/dev/sda1","label":null,"fstype":"vfat","size":1,"mountpoints":["/boot/efi"],"type":"part"},
            {"path":"/dev/sda2","label":null,"fstype":"ext4","size":8,"mountpoints":["/var/snap","/"],"type":"part"}]},
          {"path":"/dev/sdb","label":null,"fstype":null,"size":7,"mountpoints":[null],"type":"disk","children":[
            {"path":"/dev/sdb2","label":"Stick","fstype":"ntfs","size":7,"mountpoints":[null],"type":"part","uuid":"AB12"}]}]}"#;
        let disks = parse_lsblk(json);
        assert_eq!(disks.len(), 2);
        assert!(disks[0].0.system && disks[0].1.as_deref() == Some(Path::new("/")));
        assert_eq!(disks[1].0.id.as_deref(), Some("uuid:AB12"));
        assert_eq!(disks[0].0.id, None);
        assert_eq!((disks[1].0.name.as_str(), &disks[1].1), ("Stick", &None));
    }

    #[test]
    fn only_listed_disks_can_be_mounted() {
        assert!(udisks("mount", "/dev/does-not-exist").is_err());
        assert!(udisks("mount", "--help").is_err());
    }
}
