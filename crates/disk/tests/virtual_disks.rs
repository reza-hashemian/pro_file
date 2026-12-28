//! Real file systems on virtual disks: image files that UDisks attaches as
//! loop devices. No real disk is touched and no password is needed. Run with
//! `cargo test -p pro-file-disk -- --ignored`: it needs a desktop session.
#![cfg(target_os = "linux")]

use pro_file_disk::{Range, Volume, check, files_at, repair};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn run(program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program} {args:?}: {error}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct Virtual {
    _dir: tempfile::TempDir,
    image: PathBuf,
    device: String,
    fs: &'static str,
}

impl Virtual {
    fn new(fs: &'static str, make: &str, args: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("disk.img");
        fs::File::create(&image).unwrap().set_len(64 << 20).unwrap();
        let mut args = args.to_vec();
        args.push(image.to_str().unwrap());
        run(make, &args);
        let mut disk = Self {
            _dir: dir,
            image,
            device: String::new(),
            fs,
        };
        disk.attach();
        disk
    }

    fn attach(&mut self) {
        let image = self.image.to_str().unwrap();
        let said = run(
            "udisksctl",
            &["loop-setup", "--no-user-interaction", "-f", image],
        );
        self.device = said
            .trim()
            .trim_end_matches('.')
            .rsplit(' ')
            .next()
            .unwrap()
            .into();
        assert!(self.device.starts_with("/dev/loop"), "{said}");
        run("udevadm", &["settle", "--timeout=5"]);
    }

    fn detach(&self) {
        run(
            "udisksctl",
            &["loop-delete", "--no-user-interaction", "-b", &self.device],
        );
    }

    fn mounted_at(&self) -> Option<PathBuf> {
        let mounts = fs::read_to_string("/proc/self/mounts").unwrap();
        let start = format!("{} ", self.device);
        let line = mounts.lines().find(|l| l.starts_with(&start))?;
        Some(line.split(' ').nth(1).unwrap().into())
    }

    /// The desktop mounts new disks on its own, sometimes in the same moment.
    fn mount(&self) -> PathBuf {
        for _ in 0..50 {
            if let Some(at) = self.mounted_at() {
                return at;
            }
            let args = ["mount", "--no-user-interaction", "-b", &self.device];
            let _ = Command::new("udisksctl").args(args).output();
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("cannot mount {}", self.device);
    }

    /// Ends when the disk has stayed unmounted for a second.
    fn unmount(&self) {
        let mut quiet = 0;
        while quiet < 10 {
            if self.mounted_at().is_some() {
                // GNOME makes the virtual disk vanish once it is unmounted.
                let name = self.device.trim_start_matches("/dev/");
                let object = format!("/org/freedesktop/UDisks2/block_devices/{name}");
                let service = "org.freedesktop.UDisks2";
                let call = ["call", service, &object, "org.freedesktop.UDisks2.Loop"];
                let _ = Command::new("busctl")
                    .args(call)
                    .args(["SetAutoclear", "ba{sv}", "false", "0"])
                    .output();
                let args = ["unmount", "--no-user-interaction", "-b", &self.device];
                let _ = Command::new("udisksctl").args(args).output();
                quiet = 0;
            }
            std::thread::sleep(Duration::from_millis(100));
            quiet += 1;
        }
    }

    /// For checking and repairing, so not mounted.
    fn volume(&self) -> Volume {
        self.unmount();
        Volume {
            device: self.device.clone(),
            fs: self.fs.into(),
            ..Volume::default()
        }
    }
}

impl Drop for Virtual {
    fn drop(&mut self) {
        let udisks = |args: &[&str]| {
            let _ = Command::new("udisksctl").args(args).output();
        };
        udisks(&["unmount", "--no-user-interaction", "-b", &self.device]);
        udisks(&["loop-delete", "--no-user-interaction", "-b", &self.device]);
    }
}

fn overwrite(image: &Path, at: u64, bytes: &[u8]) {
    use std::os::unix::fs::FileExt;
    let file = fs::File::options().write(true).open(image).unwrap();
    file.write_all_at(bytes, at).unwrap();
}

/// Every megabyte of the file starts with the marker. Returns where they are.
fn find(image: &Path, marker: &[u8]) -> Vec<u64> {
    let bytes = fs::read(image).unwrap();
    let mut places = Vec::new();
    for at in (0..bytes.len() - marker.len()).step_by(512) {
        if bytes[at..].starts_with(marker) {
            places.push(at as u64);
        }
    }
    places
}

#[test]
#[ignore = "needs a desktop session"]
fn a_broken_ext4_is_found_and_repaired() {
    let mut disk = Virtual::new("ext4", "mkfs.ext4", &["-q", "-E", "root_owner"]);
    let at = disk.mount();
    fs::write(at.join("سلام.txt"), "still here").unwrap();
    disk.unmount();
    assert!(check(&disk.volume()).unwrap(), "a healthy disk");
    disk.detach();
    let image = disk.image.to_str().unwrap().to_owned();
    run(
        "debugfs",
        &["-w", "-R", "set_super_value free_blocks_count 7", &image],
    );
    run(
        "debugfs",
        &["-w", "-R", "set_inode_field /سلام.txt links_count 9", &image],
    );
    disk.attach();
    let volume = disk.volume();
    assert!(!check(&volume).unwrap(), "the damage was not seen");
    assert!(!check(&volume).unwrap(), "looking must not change anything");
    assert!(repair(&volume).unwrap());
    assert!(check(&disk.volume()).unwrap(), "still broken");
    let text = fs::read_to_string(disk.mount().join("سلام.txt")).unwrap();
    assert_eq!(text, "still here");
}

#[test]
#[ignore = "needs a desktop session"]
fn a_broken_fat_is_found_and_repaired() {
    let mut disk = Virtual::new("vfat", "mkfs.vfat", &["-F", "32"]);
    fs::write(disk.mount().join("a.txt"), "still here").unwrap();
    disk.unmount();
    assert!(check(&disk.volume()).unwrap(), "a healthy disk");
    disk.detach();
    // The second copy of the table no longer matches the first.
    let boot = fs::read(&disk.image).unwrap();
    let number = |at: usize, len: usize| {
        (0..len)
            .rev()
            .fold(0u64, |n, i| n << 8 | boot[at + i] as u64)
    };
    let (sector, reserved, size) = (number(11, 2), number(14, 2), number(36, 4));
    overwrite(&disk.image, (reserved + size) * sector + 12, &[0; 64]);
    disk.attach();
    let volume = disk.volume();
    assert!(!check(&volume).unwrap(), "the damage was not seen");
    assert!(repair(&volume).unwrap());
    assert!(check(&disk.volume()).unwrap(), "still broken");
    assert_eq!(
        fs::read_to_string(disk.mount().join("a.txt")).unwrap(),
        "still here"
    );
}

#[test]
#[ignore = "needs a desktop session"]
fn ntfs_keeps_its_files() {
    let disk = Virtual::new("ntfs", "mkfs.ntfs", &["-F", "-Q", "-q"]);
    fs::write(disk.mount().join("سلام.txt"), "still here").unwrap();
    disk.unmount();
    let volume = disk.volume();
    assert!(check(&volume).unwrap());
    assert!(repair(&volume).unwrap());
    let text = fs::read_to_string(disk.mount().join("سلام.txt")).unwrap();
    assert_eq!(text, "still here");
}

#[test]
#[ignore = "needs a desktop session"]
fn a_mounted_disk_is_never_repaired() {
    let disk = Virtual::new("ext4", "mkfs.ext4", &["-q"]);
    let volume = Volume {
        mounts: vec![disk.mount()],
        ..disk.volume()
    };
    assert!(repair(&volume).is_err());
    let volume = Volume {
        system: true,
        ..disk.volume()
    };
    assert!(repair(&volume).is_err());
}

fn owners_on(disk: &Virtual) {
    let at = disk.mount();
    fs::create_dir(at.join("پوشه")).unwrap();
    let block = |marker: &[u8]| {
        let mut bytes = vec![b'.'; 300_000];
        bytes[..marker.len()].copy_from_slice(marker);
        bytes
    };
    let marker = b"PROFILE-VICTIM-0001";
    fs::write(at.join("other.bin"), block(b"PROFILE-NEIGHBOUR-1")).unwrap();
    fs::write(at.join("پوشه/victim.bin"), block(marker)).unwrap();
    fs::write(at.join("more.bin"), block(b"PROFILE-NEIGHBOUR-2")).unwrap();
    disk.unmount();
    run("sync", &[]);
    // The image is searched for the bytes, independent of what is tested.
    let places = find(&disk.image, marker);
    assert_eq!(places.len(), 1, "{places:?}");
    let at = disk.mount();
    let bad = |start| [Range { start, len: 512 }];
    let found = files_at(&at, &bad(places[0]), &|| Ok(())).unwrap();
    assert_eq!(found, [at.join("پوشه/victim.bin")]);
    assert!(
        files_at(&at, &bad((64 << 20) - 4096), &|| Ok(()))
            .unwrap()
            .is_empty()
    );
}

#[test]
#[ignore = "needs a desktop session"]
fn files_on_a_bad_place_ext4() {
    owners_on(&Virtual::new(
        "ext4",
        "mkfs.ext4",
        &["-q", "-E", "root_owner"],
    ));
}

#[test]
#[ignore = "needs a desktop session"]
fn files_on_a_bad_place_ntfs() {
    owners_on(&Virtual::new("ntfs", "mkfs.ntfs", &["-F", "-Q", "-q"]));
}
