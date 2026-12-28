//! Talks to UDisks2, the service desktops already use for disks. It asks for
//! the password itself when one is needed, so this program never has more
//! rights than its user.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use zbus::blocking::{Connection, Proxy, fdo::ObjectManagerProxy};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};

use crate::{Drive, Smart, Source, Volume, smart_from_ata, smart_from_nvme};

const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";

type Properties = HashMap<String, OwnedValue>;
type Options<'a> = HashMap<&'a str, Value<'a>>;

fn failed(e: zbus::Error) -> io::Error {
    let kind = match &e {
        zbus::Error::MethodError(name, _, _) if name.contains("NotAuthorized") => {
            io::ErrorKind::PermissionDenied
        }
        zbus::Error::MethodError(name, _, _) if name.contains("DeviceBusy") => {
            io::ErrorKind::ResourceBusy
        }
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, e.to_string())
}

fn get<T: TryFrom<OwnedValue>>(properties: &Properties, name: &str) -> Option<T> {
    properties.get(name)?.try_clone().ok()?.try_into().ok()
}

/// UDisks gives paths as bytes with a zero at the end.
fn path(mut bytes: Vec<u8>) -> PathBuf {
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    std::ffi::OsString::from_vec(bytes).into()
}

fn text(path: PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

pub fn drives() -> io::Result<Vec<Drive>> {
    let bus = Connection::system().map_err(failed)?;
    let manager = ObjectManagerProxy::builder(&bus)
        .destination(SERVICE)
        .and_then(|b| b.path(ROOT))
        .and_then(|b| b.build())
        .map_err(failed)?;
    let objects = manager
        .get_managed_objects()
        .map_err(|e| failed(e.into()))?;
    let part = |path: &OwnedObjectPath, name: &str| -> Option<Properties> {
        let interfaces = objects.get(path)?;
        let (_, found) = interfaces
            .iter()
            .find(|(i, _)| i.as_str().strip_prefix(SERVICE) == Some(name))?;
        let copy = |(k, v): (&String, &OwnedValue)| Some((k.to_string(), v.try_clone().ok()?));
        Some(
            found
                .iter()
                .filter_map(|(k, v)| copy((&k.to_string(), v)))
                .collect(),
        )
    };
    let read_only = read_only_devices();

    let mut found: HashMap<OwnedObjectPath, Drive> = HashMap::new();
    for object in objects.keys() {
        let Some(block) = part(object, ".Block") else {
            continue;
        };
        let owner: Option<OwnedObjectPath> = get(&block, "Drive");
        let Some((owner, about)) = owner.and_then(|o| Some((o.clone(), part(&o, ".Drive")?)))
        else {
            continue;
        };
        if get(&about, "Optical") == Some(true) || get(&block, "Size") == Some(0u64) {
            continue;
        }
        let drive = found.entry(owner.clone()).or_insert_with(|| Drive {
            id: get(&about, "Id").unwrap_or_default(),
            model: get(&about, "Model").unwrap_or_default(),
            bus: get(&about, "ConnectionBus").unwrap_or_default(),
            size: get(&about, "Size").unwrap_or_default(),
            spinning: match get::<i32>(&about, "RotationRate") {
                Some(0) => Some(false),
                Some(-1) | None => None,
                Some(_) => Some(true),
            },
            smart: ata(&bus, &owner, part(&owner, ".Drive.Ata"))
                .or_else(|| nvme(&bus, &owner, part(&owner, ".NVMe.Controller"))),
            ..Drive::default()
        });
        let device = text(path(get(&block, "Device").unwrap_or_default()));
        let partition = part(object, ".Partition");
        if partition.is_none() {
            drive.device = device.clone();
        }
        let swap = part(object, ".Swapspace").is_some();
        let files = part(object, ".Filesystem");
        if files.is_none() && !swap {
            continue;
        }
        let mounts: Vec<PathBuf> = files
            .and_then(|f| get::<Vec<Vec<u8>>>(&f, "MountPoints"))
            .unwrap_or_default()
            .into_iter()
            .map(path)
            .collect();
        let fs: String = get(&block, "IdType").unwrap_or_default();
        let (check, repair) = programs(&fs, &device);
        drive.volumes.push(Volume {
            label: get(&block, "IdLabel").unwrap_or_default(),
            uuid: get(&block, "IdUUID").unwrap_or_default(),
            offset: partition
                .and_then(|p| get(&p, "Offset"))
                .unwrap_or_default(),
            size: get(&block, "Size").unwrap_or_default(),
            free: mounts.first().and_then(|m| free(m)),
            read_only: read_only.contains(&device),
            errors: counted_errors(&device),
            system: swap || mounts.iter().any(|m| !is_removable_place(m)),
            check,
            repair,
            online: false,
            fs,
            mounts,
            device,
        });
    }
    let mut drives: Vec<_> = found.into_values().collect();
    for drive in &mut drives {
        drive.volumes.sort_by_key(|v| v.offset);
    }
    drives.sort_by(|a, b| a.device.cmp(&b.device));
    Ok(drives)
}

/// Anything mounted elsewhere belongs to the running system.
fn is_removable_place(mount: &Path) -> bool {
    ["/media", "/run/media", "/mnt"]
        .iter()
        .any(|p| mount.starts_with(p))
}

fn ata(bus: &Connection, drive: &OwnedObjectPath, about: Option<Properties>) -> Option<Smart> {
    type Row = (u8, String, u16, i32, i32, i32, i64, i32, Properties);
    let about = about?;
    if get(&about, "SmartEnabled") != Some(true) || get(&about, "SmartUpdated") == Some(0u64) {
        return None;
    }
    let proxy = Proxy::new(bus, SERVICE, drive, "org.freedesktop.UDisks2.Drive.Ata").ok()?;
    // Asking must not wake up a sleeping disk.
    let options = Options::from([("nowakeup", Value::from(true))]);
    let rows: Vec<Row> = proxy.call("SmartGetAttributes", &(options,)).ok()?;
    let rows: Vec<_> = rows.iter().map(|r| (r.1.as_str(), r.3, r.5, r.6)).collect();
    Some(smart_from_ata(
        get(&about, "SmartFailing").unwrap_or_default(),
        get(&about, "SmartPowerOnSeconds").unwrap_or_default(),
        get(&about, "SmartTemperature").unwrap_or_default(),
        &rows,
    ))
}

fn nvme(bus: &Connection, drive: &OwnedObjectPath, about: Option<Properties>) -> Option<Smart> {
    let about = about?;
    if get(&about, "SmartUpdated") == Some(0u64) {
        return None;
    }
    let name = "org.freedesktop.UDisks2.NVMe.Controller";
    let proxy = Proxy::new(bus, SERVICE, drive, name).ok()?;
    let options = Options::from([("nowakeup", Value::from(true))]);
    let more: Properties = proxy.call("SmartGetAttributes", &(options,)).ok()?;
    let warnings: Vec<String> = get(&about, "SmartCriticalWarning").unwrap_or_default();
    Some(smart_from_nvme(
        &warnings,
        get(&about, "SmartPowerOnHours").unwrap_or_default(),
        get::<u16>(&about, "SmartTemperature")
            .unwrap_or_default()
            .into(),
        get(&more, "percent_used"),
        get(&more, "media_errors").unwrap_or_default(),
    ))
}

/// What UDisks starts for each file system. Shown before anything runs.
fn programs(fs: &str, device: &str) -> (Option<String>, Option<String>) {
    let (check, repair) = match fs {
        "ext2" | "ext3" | "ext4" => ("e2fsck -f -n", "e2fsck -f -y"),
        "ntfs" => ("ntfsfix -n", "ntfsfix -d"),
        "vfat" => ("fsck.vfat -n", "fsck.vfat -a"),
        "exfat" => ("fsck.exfat -n", "fsck.exfat -y"),
        _ => return (None, None),
    };
    let program = check.split(' ').next().unwrap_or_default();
    let installed = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]
        .iter()
        .any(|dir| Path::new(dir).join(program).exists());
    let full = |command: &str| installed.then(|| format!("{command} {device}"));
    (full(check), full(repair))
}

fn read_only_devices() -> Vec<String> {
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    mounts
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(' ');
            let (device, options) = (parts.next()?, parts.nth(2)?);
            options.split(',').any(|o| o == "ro").then(|| device.into())
        })
        .collect()
}

/// ext4 remembers how many errors it has met.
fn counted_errors(device: &str) -> u64 {
    let name = device.trim_start_matches("/dev/");
    fs::read_to_string(format!("/sys/fs/ext4/{name}/errors_count"))
        .ok()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0)
}

fn free(mount: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(mount.as_os_str().as_bytes()).ok()?;
    // SAFETY: a zeroed statvfs is valid, and `path` ends with a zero.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::statvfs(path.as_ptr(), &mut stat) };
    (result == 0).then_some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

fn block_path(device: &str) -> io::Result<String> {
    let name = device.strip_prefix("/dev/").unwrap_or_default();
    // UDisks writes other letters as _xx.
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(format!("{ROOT}/block_devices/{name}"))
}

fn on_filesystem(volume: &Volume, method: &str) -> io::Result<bool> {
    let bus = Connection::system().map_err(failed)?;
    let name = "org.freedesktop.UDisks2.Filesystem";
    Proxy::new(&bus, SERVICE, block_path(&volume.device)?, name)
        .and_then(|proxy| proxy.call(method, &(Options::new(),)))
        .map_err(failed)
}

/// Only looks. `false` means the file system has errors.
pub fn check(volume: &Volume) -> io::Result<bool> {
    on_filesystem(volume, "Check")
}

/// Writes to the volume. The caller has asked the person and looked at `lock`.
pub fn repair(volume: &Volume) -> io::Result<bool> {
    if volume.system || !volume.mounts.is_empty() {
        return Err(io::ErrorKind::ResourceBusy.into());
    }
    on_filesystem(volume, "Repair")
}

/// Read errors of this drive since the computer started. `None` when this user
/// may not see the kernel's log.
pub fn log_errors(drive: &Drive) -> Option<u64> {
    let output = Command::new("journalctl")
        .args(["-k", "-b", "-q", "-o", "cat", "--no-pager"])
        .output()
        .ok()?;
    let log = String::from_utf8_lossy(&output.stdout);
    let name = drive.device.trim_start_matches("/dev/");
    // A running kernel has always logged something.
    (!log.is_empty()).then(|| count_errors(&log, name))
}

fn count_errors(log: &str, name: &str) -> u64 {
    let place = format!("dev {name},");
    log.lines()
        .filter(|line| line.contains("I/O error") && line.contains(&place))
        .count() as u64
}

struct Raw {
    file: File,
    size: u64,
    buffer: Vec<u8>,
}

const ALIGN: usize = 4096;

impl Source for Raw {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, len: usize) -> io::Result<()> {
        self.buffer
            .resize(len.max(self.buffer.len() - ALIGN) + ALIGN, 0);
        let start = self.buffer.as_ptr().align_offset(ALIGN);
        self.file
            .read_exact_at(&mut self.buffer[start..start + len], offset)
    }
}

/// Opens the drive for reading past the file system and the cache.
pub fn open_raw(drive: &Drive) -> io::Result<Box<dyn Source>> {
    let bus = Connection::system().map_err(failed)?;
    let name = "org.freedesktop.UDisks2.Block";
    // Through the cache, a scan would push everything else out of the memory.
    let options = Options::from([("flags", Value::from(libc::O_DIRECT))]);
    let fd: OwnedFd = Proxy::new(&bus, SERVICE, block_path(&drive.device)?, name)
        .and_then(|proxy| proxy.call("OpenDevice", &("r", options)))
        .map_err(failed)?;
    let mut file = File::from(std::os::fd::OwnedFd::from(fd));
    let size = io::Seek::seek(&mut file, io::SeekFrom::End(0))?;
    Ok(Box::new(Raw {
        file,
        size,
        buffer: vec![0; ALIGN],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines() {
        let log = "I/O error, dev sdb, sector 9 op 0x0:(READ)\n\
                   critical medium error, dev sdb, sector 9\n\
                   I/O error, dev sdbc, sector 1\nusb 1-1: new device";
        assert_eq!((count_errors(log, "sdb"), count_errors(log, "sdc")), (1, 0));
    }

    #[test]
    fn device_names() {
        assert!(block_path("/dev/sdb1").unwrap().ends_with("/sdb1"));
        assert!(block_path("/dev/../x").is_err() && block_path("sdb").is_err());
    }
}
