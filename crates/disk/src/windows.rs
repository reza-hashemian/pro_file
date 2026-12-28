//! Asks the drivers directly. Reading the state of a disk needs no special
//! rights that way. Scanning the surface and `chkdsk` do, and for those
//! Windows asks the person; this program itself never gets more rights.

use std::collections::BTreeMap;
use std::ffi::{OsStr, c_void};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    BusTypeAta, BusTypeNvme, BusTypeSata, BusTypeSd, BusTypeUsb, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_NO_BUFFERING, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetLogicalDrives, GetVolumeInformationW, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_PREDICT_FAILURE, IOCTL_STORAGE_QUERY_PROPERTY,
    NVMeDataTypeLogPage, ProtocolTypeNvme, StorageDeviceProperty,
    StorageDeviceProtocolSpecificProperty, StorageDeviceSeekPenaltyProperty,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

use crate::{Drive, Smart, Source, Volume, smart_from_ata_table, smart_from_nvme_log};

/// From winioctl.h; the library does not have it.
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const READ_ONLY_VOLUME: u32 = 0x0008_0000;
const NO_WINDOW: u32 = 0x0800_0000;
const HIDDEN: i32 = 0;
const NORMAL: i32 = 1;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn narrow(text: &[u16]) -> String {
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// Opens a device only to ask about it: no right to read or write.
fn device(name: &str) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(name)
}

/// Sends one request to a driver and gives its answer as bytes.
fn control(file: &File, code: u32, input: &[u8], room: usize) -> io::Result<Vec<u8>> {
    // Drivers may want their structures on an even address.
    let copy = |bytes: &[u8]| {
        let mut words = vec![0u64; bytes.len().div_ceil(8)];
        for (word, part) in words.iter_mut().zip(bytes.chunks(8)) {
            let mut eight = [0; 8];
            eight[..part.len()].copy_from_slice(part);
            *word = u64::from_ne_bytes(eight);
        }
        words
    };
    let question = copy(input);
    let mut answer = vec![0u64; room.div_ceil(8)];
    let mut got = 0;
    // SAFETY: both buffers live through the call and are at least as long as said.
    let done = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            code,
            question.as_ptr().cast(),
            input.len() as u32,
            answer.as_mut_ptr().cast(),
            room as u32,
            &mut got,
            null_mut(),
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut bytes: Vec<u8> = answer.iter().flat_map(|w| w.to_ne_bytes()).collect();
    bytes.truncate(got as usize);
    Ok(bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(four))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let eight = bytes.get(at..at + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(eight))
}

/// STORAGE_PROPERTY_QUERY: which property, a standard query, then more for some.
fn property(file: &File, which: i32, more: &[u32], room: usize) -> io::Result<Vec<u8>> {
    let mut question = Vec::new();
    question.extend(which.to_le_bytes());
    question.extend(0u32.to_le_bytes());
    question.extend(more.iter().flat_map(|n| n.to_le_bytes()));
    question.resize(question.len().max(12), 0);
    control(file, IOCTL_STORAGE_QUERY_PROPERTY, &question, room)
}

/// The text at an offset that is itself written at `at`. Zero means no text.
fn text(bytes: &[u8], at: usize) -> String {
    let start = u32_at(bytes, at).unwrap_or(0) as usize;
    if start == 0 || start >= bytes.len() {
        return String::new();
    }
    let part = bytes[start..].split(|b| *b == 0).next().unwrap_or(&[]);
    String::from_utf8_lossy(part).trim().to_owned()
}

fn size_of_drive(file: &File) -> io::Result<u64> {
    // DISK_GEOMETRY_EX: the size follows 24 bytes of old geometry.
    let answer = control(file, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256)?;
    u64_at(&answer, 24).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn nvme(file: &File) -> Option<Smart> {
    // STORAGE_PROTOCOL_SPECIFIC_DATA is ten numbers; the log follows them.
    const ABOUT: u32 = 40;
    const LOG: u32 = 512;
    let ask = [
        ProtocolTypeNvme as u32,
        NVMeDataTypeLogPage as u32,
        2, // The health log
        0,
        ABOUT,
        LOG,
        0,
        0,
        0,
        0,
    ];
    let room = (8 + ABOUT + LOG) as usize;
    let answer = property(file, StorageDeviceProtocolSpecificProperty, &ask, room).ok()?;
    let start = 8 + u32_at(&answer, 8 + 16)? as usize;
    smart_from_nvme_log(answer.get(start..start + LOG as usize)?)
}

fn ata(file: &File) -> Option<Smart> {
    // STORAGE_PREDICT_FAILURE: the disk's own forecast, then its table.
    let answer = control(file, IOCTL_STORAGE_PREDICT_FAILURE, &[], 516).ok()?;
    smart_from_ata_table(u32_at(&answer, 0)? != 0, answer.get(4..)?)
}

fn about(number: u32) -> io::Result<Drive> {
    let name = format!(r"\\.\PhysicalDrive{number}");
    let file = device(&name)?;
    let facts = property(&file, StorageDeviceProperty, &[], 1024)?;
    let model = [text(&facts, 12), text(&facts, 16)].join(" ");
    let model = model.trim().to_owned();
    let bus = u32_at(&facts, 28).unwrap_or(0) as i32;
    let seeks = property(&file, StorageDeviceSeekPenaltyProperty, &[], 12);
    Ok(Drive {
        id: format!("{model}-{}", text(&facts, 24)),
        device: name,
        model,
        bus: match bus {
            b if b == BusTypeNvme => "nvme",
            b if b == BusTypeSata || b == BusTypeAta => "ata",
            b if b == BusTypeUsb => "usb",
            b if b == BusTypeSd => "sdio",
            _ => "",
        }
        .into(),
        size: size_of_drive(&file).unwrap_or(0),
        spinning: seeks.ok().and_then(|s| s.get(8).map(|b| *b != 0)),
        smart: if bus == BusTypeNvme {
            nvme(&file)
        } else {
            ata(&file)
        },
        volumes: Vec::new(),
    })
}

/// The number of the drive and the volume, for a letter like `D:`.
fn volume(letter: &str) -> Option<(u32, Volume)> {
    let root = wide(format!(r"{letter}\"));
    // SAFETY: `root` ends with a zero.
    if !matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    ) {
        return None;
    }
    let file = device(&format!(r"\\.\{letter}")).ok()?;
    // VOLUME_DISK_EXTENTS: a count, then from byte 8: number, start, length.
    let places = control(&file, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 1024).ok()?;
    let number = u32_at(&places, 8)?;
    let (offset, size) = (u64_at(&places, 16)?, u64_at(&places, 24)?);

    let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
    let (mut serial, mut flags) = (0, 0);
    // SAFETY: the buffers are as long as said.
    let known = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            &mut serial,
            null_mut(),
            &mut flags,
            fs.as_mut_ptr(),
            fs.len() as u32,
        ) != 0
    };
    let (mut free, mut total) = (0, 0);
    // SAFETY: as above.
    let counted =
        unsafe { GetDiskFreeSpaceExW(root.as_ptr(), null_mut(), &mut total, &mut free) != 0 };
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let fs = narrow(&fs).to_ascii_lowercase();
    let checkable = known && matches!(fs.as_str(), "ntfs" | "fat" | "fat32" | "exfat");
    let program = |switches: &str| checkable.then(|| format!("chkdsk {letter}{switches}"));
    Some((
        number,
        Volume {
            device: letter.into(),
            label: narrow(&label),
            uuid: format!("{serial:08X}"),
            offset,
            size: if counted { total } else { size },
            free: counted.then_some(free),
            mounts: vec![PathBuf::from(format!(r"{letter}\"))],
            read_only: known && flags & READ_ONLY_VOLUME != 0,
            errors: 0,
            check: program(""),
            repair: program(" /f /x"),
            online: true,
            system: system.eq_ignore_ascii_case(letter),
            fs,
        },
    ))
}

pub fn drives() -> io::Result<Vec<Drive>> {
    // SAFETY: no arguments. One bit per letter.
    let letters = unsafe { GetLogicalDrives() };
    let mut found: BTreeMap<u32, Drive> = BTreeMap::new();
    for i in (0..26u8).filter(|i| letters >> i & 1 == 1) {
        let Some((number, volume)) = volume(&format!("{}:", (b'A' + i) as char)) else {
            continue;
        };
        if let std::collections::btree_map::Entry::Vacant(place) = found.entry(number) {
            // A drive that says nothing still has its volumes.
            place.insert(about(number).unwrap_or_else(|_| Drive {
                device: format!(r"\\.\PhysicalDrive{number}"),
                ..Drive::default()
            }));
        }
        let drive = found.get_mut(&number).expect("just added");
        drive.volumes.push(volume);
    }
    let mut drives: Vec<_> = found.into_values().collect();
    for drive in &mut drives {
        drive.volumes.sort_by_key(|v| v.offset);
    }
    Ok(drives)
}

/// Starts a program with the rights of an administrator. Windows asks first.
fn elevated(program: &Path, arguments: &str, show: i32) -> io::Result<OwnedHandle> {
    let (verb, file, arguments) = (wide("runas"), wide(program), wide(arguments));
    // SAFETY: zeroes are valid here, and the texts live through the call.
    unsafe {
        let mut start: SHELLEXECUTEINFOW = std::mem::zeroed();
        start.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        start.fMask = SEE_MASK_NOCLOSEPROCESS;
        start.lpVerb = verb.as_ptr();
        start.lpFile = file.as_ptr();
        start.lpParameters = arguments.as_ptr();
        start.nShow = show;
        if ShellExecuteExW(&mut start) == 0 || start.hProcess.is_null() {
            let e = io::Error::last_os_error();
            return Err(if e.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                io::Error::new(io::ErrorKind::PermissionDenied, "not allowed")
            } else {
                e
            });
        }
        Ok(OwnedHandle::from_raw_handle(start.hProcess))
    }
}

fn wait(process: &OwnedHandle) -> io::Result<u32> {
    let mut code = 0;
    // SAFETY: the handle is open.
    let done = unsafe {
        WaitForSingleObject(process.as_raw_handle(), INFINITE);
        GetExitCodeProcess(process.as_raw_handle(), &mut code)
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(code)
}

/// Runs exactly the command that was shown.
fn chkdsk(command: Option<&String>) -> io::Result<u32> {
    let arguments = command
        .and_then(|c| c.strip_prefix("chkdsk "))
        .ok_or(io::ErrorKind::Unsupported)?;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let program = Path::new(&root).join(r"System32\chkdsk.exe");
    let code = wait(&elevated(&program, arguments, NORMAL)?)?;
    // Anything else means its window was closed.
    if code > 3 {
        return Err(io::Error::other("chkdsk was stopped"));
    }
    Ok(code)
}

/// Only looks. `false` means the file system has errors.
pub fn check(volume: &Volume) -> io::Result<bool> {
    Ok(chkdsk(volume.check.as_ref())? != 3)
}

/// Writes to the volume. The caller has asked the person and looked at `lock`.
pub fn repair(volume: &Volume) -> io::Result<bool> {
    if volume.system {
        return Err(io::ErrorKind::ResourceBusy.into());
    }
    Ok(chkdsk(volume.repair.as_ref())? != 3)
}

/// Read errors of this drive since the computer started, from the event log.
pub fn log_errors(drive: &Drive) -> Option<u64> {
    let number = drive.device.strip_prefix(r"\\.\PhysicalDrive")?;
    // SAFETY: no arguments.
    let running = unsafe { GetTickCount64() };
    let query = format!(
        "/q:*[System[Provider[@Name='disk'] and (EventID=7 or EventID=51 or EventID=153) \
         and TimeCreated[timediff(@SystemTime) <= {running}]]]"
    );
    let output = Command::new("wevtutil")
        .args(["qe", "System", &query, "/f:xml", "/c:1000"])
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| count_events(&String::from_utf8_lossy(&output.stdout), number))
}

fn count_events(xml: &str, number: &str) -> u64 {
    let place = format!(r"\Harddisk{number}\");
    xml.split("</Event>")
        .filter(|event| event.contains(&place))
        .count() as u64
}

const ALIGN: usize = 4096;

struct Raw {
    file: File,
    size: u64,
    buffer: Vec<u8>,
}

impl Raw {
    /// Reads past the cache, so a scan does not push everything out of the memory.
    fn open(name: &str) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_NO_BUFFERING)
            .open(name)?;
        let size = size_of_drive(&file)?;
        Ok(Self {
            file,
            size,
            buffer: vec![0; ALIGN],
        })
    }
}

impl Source for Raw {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, len: usize) -> io::Result<()> {
        let room = len.max(self.buffer.len() - ALIGN) + ALIGN;
        self.buffer.resize(room, 0);
        let start = self.buffer.as_ptr().align_offset(ALIGN);
        let target = &mut self.buffer[start..start + len];
        match self.file.seek_read(target, offset)? {
            got if got == len => Ok(()),
            _ => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

/* A scan needs an administrator, the window does not. So a second copy of this
 * program with those rights does the reading. It is told only what to read, and
 * it answers only whether that worked: nothing of the content leaves it. */

const HELPER: &str = "--read-disk";

/// The other end of the pipe. A lost helper is not a bad place on the disk.
struct Helper {
    pipe: File,
    size: u64,
}

fn lost(_: io::Error) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "the reading program has ended")
}

impl Source for Helper {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&mut self, offset: u64, len: usize) -> io::Result<()> {
        let mut ask = [0; 12];
        ask[..8].copy_from_slice(&offset.to_le_bytes());
        ask[8..].copy_from_slice(&(len as u32).to_le_bytes());
        self.pipe.write_all(&ask).map_err(lost)?;
        answer(&mut self.pipe)
    }
}

/// Zero, or the number of the error.
fn answer(pipe: &mut File) -> io::Result<()> {
    let mut code = [0; 4];
    pipe.read_exact(&mut code).map_err(lost)?;
    match u32::from_le_bytes(code) {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

fn code_of(result: &io::Result<()>) -> [u8; 4] {
    let code = match result {
        Ok(()) => 0,
        // ERROR_READ_FAULT, for errors without a number.
        Err(e) => e.raw_os_error().filter(|c| *c != 0).unwrap_or(30),
    };
    (code as u32).to_le_bytes()
}

/// What the second copy does. `true` when this start was meant for it.
pub fn helper(mut arguments: impl Iterator<Item = String>) -> bool {
    if arguments.next().as_deref() != Some(HELPER) {
        return false;
    }
    if let (Some(number), Some(pipe)) = (arguments.next(), arguments.next())
        && let Ok(number) = number.parse::<u32>()
        && pipe.starts_with(r"\\.\pipe\pro-file-")
    {
        // It ends when the window closes the pipe.
        let _ = serve(&format!(r"\\.\PhysicalDrive{number}"), &pipe);
    }
    true
}

fn serve(disk: &str, pipe: &str) -> io::Result<()> {
    let mut pipe = OpenOptions::new().read(true).write(true).open(pipe)?;
    let mut raw = match Raw::open(disk) {
        Ok(raw) => raw,
        Err(e) => return pipe.write_all(&code_of(&Err(e))),
    };
    pipe.write_all(&code_of(&Ok(())))?;
    pipe.write_all(&raw.size.to_le_bytes())?;
    loop {
        let mut ask = [0; 12];
        pipe.read_exact(&mut ask)?;
        let offset = u64_at(&ask, 0).unwrap_or(0);
        let len = u32_at(&ask, 8).unwrap_or(0) as usize;
        let result = if len > 16 << 20 || len % ALIGN != 0 {
            Err(io::ErrorKind::InvalidInput.into())
        } else {
            raw.read(offset, len)
        };
        pipe.write_all(&code_of(&result))?;
    }
}

/// Makes a pipe, lets `start` begin the helper, and waits until it answers.
fn through_helper(start: impl FnOnce(&str) -> io::Result<OwnedHandle>) -> io::Result<Helper> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let name = format!(
        r"\\.\pipe\pro-file-{}-{}",
        std::process::id(),
        now.map_or(0, |d| d.as_nanos())
    );
    let wide_name = wide(&name);
    // SAFETY: the name ends with a zero; the result is checked.
    let mut pipe = unsafe {
        let handle = CreateNamedPipeW(
            wide_name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            0,
            null(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        File::from_raw_handle(handle)
    };
    let process = start(&name)?;
    // If the helper ends without a word, this connection ends the waiting below.
    std::thread::spawn(move || {
        let _ = wait(&process);
        let _ = OpenOptions::new().read(true).write(true).open(&name);
    });
    // SAFETY: the handle is open.
    let connected = unsafe { ConnectNamedPipe(pipe.as_raw_handle() as *mut c_void, null_mut()) };
    if connected == 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
            return Err(e);
        }
    }
    answer(&mut pipe)?;
    let mut size = [0; 8];
    pipe.read_exact(&mut size).map_err(lost)?;
    Ok(Helper {
        pipe,
        size: u64::from_le_bytes(size),
    })
}

/// Opens the drive for reading past the file system and the cache.
pub fn open_raw(drive: &Drive) -> io::Result<Box<dyn Source>> {
    match Raw::open(&drive.device) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {}
        result => return Ok(Box::new(result?)),
    }
    let number: u32 = drive
        .device
        .strip_prefix(r"\\.\PhysicalDrive")
        .and_then(|n| n.parse().ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let program = std::env::current_exe()?;
    let helper =
        through_helper(|pipe| elevated(&program, &format!("{HELPER} {number} {pipe}"), HIDDEN))?;
    Ok(Box::new(helper))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_of_one_drive() {
        let xml = r"<Event><Data>\Device\Harddisk1\DR1</Data></Event><Event><Data>\Device\Harddisk11\DR3</Data></Event>";
        assert_eq!((count_events(xml, "1"), count_events(xml, "2")), (1, 0));
    }

    /// Asks the real drivers of the computer that runs the tests.
    #[test]
    fn the_system_drive_is_found() {
        let drives = drives().unwrap();
        eprintln!("{drives:#?}");
        let drive = drives
            .iter()
            .find(|d| d.volumes.iter().any(|v| v.system))
            .expect("a system drive");
        let volume = drive.volumes.iter().find(|v| v.system).unwrap();
        assert!(!drive.model.is_empty() && drive.size >= volume.size && volume.size > 0);
        assert_eq!(volume.fs, "ntfs");
        assert_eq!(volume.check, Some(format!("chkdsk {}", volume.device)));
        assert!(volume.free.is_some_and(|f| f < volume.size));
        assert!(log_errors(drive).is_some());
        assert!(repair(volume).is_err());
    }

    /// The helper in a thread of its own instead of with more rights. The
    /// computers of the public tests let it read the drive.
    #[test]
    fn a_helper_reads_through_the_pipe() {
        let drives = drives().unwrap();
        let disk = drives[0].device.clone();
        if Raw::open(&disk).is_err() {
            return; // Not an administrator.
        }
        let mut child = None;
        let mut source = through_helper(|pipe| {
            let (disk, pipe) = (disk.clone(), pipe.to_owned());
            child = Some(std::thread::spawn(move || serve(&disk, &pipe)));
            // Any process that lives long enough.
            let long = Command::new("ping")
                .args(["-n", "20", "127.0.0.1"])
                .creation_flags(NO_WINDOW)
                .stdout(std::process::Stdio::null())
                .spawn()?;
            Ok(long.into())
        })
        .unwrap();
        assert_eq!(source.size(), drives[0].size);
        source.read(0, 1 << 20).unwrap();
        source.read(4096, 4096).unwrap();
        assert!(source.read(1, 100).is_err());
        assert!(source.read(source.size() + (1 << 20), 4096).is_err());
        drop(source);
        assert!(child.unwrap().join().unwrap().is_err());
    }

    #[test]
    fn a_helper_that_never_answers_is_noticed() {
        let result = through_helper(|_| {
            let short = Command::new("cmd").args(["/c", "exit"]).spawn()?;
            Ok(short.into())
        });
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn only_its_own_arguments_start_the_helper() {
        let start = |a: &[&str]| helper(a.iter().map(|s| s.to_string()));
        assert!(!start(&[]) && !start(&[r"D:\"]));
        assert!(start(&[HELPER, "0", r"C:\not a pipe"]));
    }
}
