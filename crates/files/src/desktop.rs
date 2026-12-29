//! Making this the program that opens folders for the whole system, and answering
//! when another program asks to see a file in its folder.

use serde::Serialize;
use std::path::PathBuf;

use crate::error::Result;

/// How things stand with the default for folders.
#[derive(Debug, Serialize, PartialEq)]
pub struct Default_ {
    /// It can be set from here on this system.
    pub can: bool,
    pub on: bool,
    /// Another file manager is running and still gets some of the calls.
    pub waits: bool,
}

pub fn look() -> Default_ {
    system::look()
}

pub fn set(on: bool) -> Result<()> {
    system::set(on)
}

/// What another program wants to see: a folder, or files in one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Show {
    pub dir: PathBuf,
    pub select: Vec<PathBuf>,
    /// The other program's leave to come to the front, where the system wants one.
    pub leave: String,
}

/// A path from the command line, or a `file:` address from another program.
pub fn read_address(text: &std::ffi::OsStr) -> Option<Show> {
    let path = match text.to_str().and_then(|t| t.strip_prefix("file://")) {
        // The part before the path names the computer, nearly always nothing.
        Some(rest) => from_bytes(crate::api::decode_bytes(&rest[rest.find('/')?..]))?,
        // `"C:\"` reaches a program as `C:"`.
        None => match text.to_str().and_then(|t| t.strip_suffix('"')) {
            Some(drive) if cfg!(windows) => PathBuf::from(format!("{drive}\\")),
            _ => PathBuf::from(text),
        },
    };
    let path = std::path::absolute(path).ok()?;
    if path.is_dir() {
        return Some(Show {
            dir: path,
            ..Show::default()
        });
    }
    path.symlink_metadata().ok()?;
    Some(Show {
        dir: path.parent()?.into(),
        select: vec![path],
        leave: String::new(),
    })
}

#[cfg(unix)]
fn from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(bytes).into())
}

#[cfg(not(unix))]
fn from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    // `file:///C:/x`
    let text = String::from_utf8(bytes).ok()?;
    Some(text.trim_start_matches('/').into())
}

#[cfg(target_os = "linux")]
pub use system::answer_calls;
#[cfg(windows)]
pub use system::keep;

#[cfg(target_os = "linux")]
mod system {
    use super::{Default_, Show, read_address};
    use crate::error::{At, Code, Failure, Result};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use zbus::blocking::{Connection, connection, fdo::DBusProxy};
    use zbus::fdo::RequestNameFlags;

    const ENTRY: &str = "pro-file-default.desktop";
    /// The name under which every desktop asks to see files in their folder.
    const NAME: &str = "org.freedesktop.FileManager1";
    const FOLDER: &str = "inode/directory";

    fn data(rel: &str) -> PathBuf {
        dirs::data_dir().unwrap_or_default().join(rel)
    }

    fn entry() -> PathBuf {
        data("applications").join(ENTRY)
    }

    fn service() -> PathBuf {
        data("dbus-1/services").join(format!("{NAME}.service"))
    }

    /// The default that was there before, to give it back.
    fn before() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_default();
        base.join("pro-file/default-before")
    }

    fn xdg_mime(args: &[&str]) -> Result<String> {
        let program = Path::new("xdg-mime");
        let output = Command::new(program).args(args).output().at(program)?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(Failure::new(Code::Other, program, said));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    /// What opens folders. The person's own file is read first: `xdg-mime` skips an
    /// entry whose program is in quotes and names another one.
    fn current() -> String {
        let own = dirs::config_dir().unwrap_or_default().join("mimeapps.list");
        let own = fs::read_to_string(own).unwrap_or_default();
        match chosen(&own) {
            Some(entry) => entry,
            None => xdg_mime(&["query", "default", FOLDER]).unwrap_or_default(),
        }
    }

    pub(super) fn chosen(list: &str) -> Option<String> {
        let mut lines = list.lines().map(str::trim);
        lines.find(|line| *line == "[Default Applications]")?;
        let mut lines = lines.take_while(|line| !line.starts_with('['));
        let value = lines.find_map(|line| {
            let (kind, value) = line.split_once('=')?;
            (kind.trim() == FOLDER).then_some(value)
        })?;
        let first = value.split(';').next()?.trim();
        (!first.is_empty()).then(|| first.to_owned())
    }

    fn bus() -> Option<DBusProxy<'static>> {
        DBusProxy::new(&Connection::session().ok()?).ok()
    }

    pub fn look() -> Default_ {
        let on = current() == ENTRY && service().is_file();
        Default_ {
            can: true,
            on,
            waits: on && other_answers(),
        }
    }

    /// Whether a file manager that is not this one holds the name now.
    fn other_answers() -> bool {
        let name = NAME.try_into().expect("a valid name");
        let pid = bus().and_then(|bus| bus.get_connection_unix_process_id(name).ok());
        let Some(pid) = pid else { return false };
        let program = |pid: &str| fs::read_link(format!("/proc/{pid}/exe")).ok();
        program(&pid.to_string()) != program("self")
    }

    /// This program, as it can be started again. An AppImage is unpacked to a
    /// folder that is gone once it ends.
    fn program() -> Result<String> {
        let path = match std::env::var_os("APPIMAGE") {
            Some(path) => path.into(),
            None => std::env::current_exe().at(Path::new(""))?,
        };
        // Replaced by a newer version while it runs.
        let text = path.to_string_lossy();
        Ok(text.trim_end_matches(" (deleted)").to_owned())
    }

    /// In quotes where it needs them. Without need they only confuse `xdg-mime`.
    pub(super) fn quoted(text: &str) -> String {
        let plain = |c: char| c.is_alphanumeric() || "/._-+".contains(c);
        if text.chars().all(plain) {
            return text.to_owned();
        }
        let mut out = String::from("\"");
        for c in text.chars() {
            if matches!(c, '"' | '`' | '$' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        out
    }

    fn write(path: &Path, text: &str) -> Result<()> {
        let dir = path.parent().unwrap_or(path);
        fs::create_dir_all(dir).at(dir)?;
        fs::write(path, text).at(path)
    }

    pub fn set(on: bool) -> Result<()> {
        if on { turn_on() } else { turn_off() }?;
        // The bus does not always notice new files by itself.
        if let Some(bus) = bus() {
            let _ = bus.reload_config();
        }
        Ok(())
    }

    fn turn_on() -> Result<()> {
        let program = quoted(&program()?);
        let old = current();
        if !old.is_empty() && old != ENTRY {
            write(&before(), &old)?;
        }
        // In this file a backslash counts twice and `%` starts a code.
        let exec = program.replace('\\', "\\\\").replace('%', "%%");
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Pro File\nExec={exec} %f\nIcon=pro-file\n\
             Terminal=false\nNoDisplay=true\nCategories=System;FileTools;FileManager;\n\
             MimeType={FOLDER};\nStartupWMClass=pro-file\n"
        );
        write(&entry(), &text)?;
        write(
            &service(),
            &format!("[D-BUS Service]\nName={NAME}\nExec={program}\n"),
        )?;
        xdg_mime(&["default", ENTRY, FOLDER])?;
        if current() == ENTRY {
            return Ok(());
        }
        Err(Failure::new(
            Code::Other,
            Path::new(""),
            "the system kept its own default",
        ))
    }

    fn turn_off() -> Result<()> {
        if let Ok(old) = fs::read_to_string(before()) {
            xdg_mime(&["default", old.trim(), FOLDER])?;
        }
        for file in [service(), entry(), before()] {
            if file.symlink_metadata().is_ok() {
                fs::remove_file(&file).at(&file)?;
            }
        }
        Ok(())
    }

    struct FileManager<F>(F);

    #[zbus::interface(name = "org.freedesktop.FileManager1")]
    impl<F: Fn(Show) + Send + Sync + 'static> FileManager<F> {
        fn show_folders(&self, uris: Vec<String>, startup_id: String) {
            for mut show in uris.iter().filter_map(|uri| read_address(uri.as_ref())) {
                show.leave.clone_from(&startup_id);
                (self.0)(show);
            }
        }

        fn show_items(&self, uris: Vec<String>, startup_id: String) {
            for mut show in by_folder(&uris) {
                show.leave.clone_from(&startup_id);
                (self.0)(show);
            }
        }

        fn show_item_properties(&self, uris: Vec<String>, startup_id: String) {
            self.show_items(uris, startup_id);
        }
    }

    /// Files of one folder are shown together.
    pub(super) fn by_folder(uris: &[String]) -> Vec<Show> {
        let mut all: Vec<Show> = Vec::new();
        for uri in uris {
            let Some(mut show) = read_address(uri.as_ref()) else {
                continue;
            };
            // Here a folder is a thing to point at, not to open.
            if show.select.is_empty()
                && let Some(parent) = show.dir.parent().map(PathBuf::from)
            {
                show = Show {
                    select: vec![show.dir],
                    dir: parent,
                    ..show
                };
            }
            match all.iter_mut().find(|s| s.dir == show.dir) {
                Some(same) => same.select.append(&mut show.select),
                None => all.push(show),
            }
        }
        all
    }

    /// Answers the calls of other programs as long as the result is kept. While
    /// another file manager runs, it goes on answering, and this one is next.
    pub fn answer_calls(show: impl Fn(Show) + Send + Sync + 'static) -> Option<Connection> {
        let connection = connection::Builder::session()
            .ok()?
            .serve_at("/org/freedesktop/FileManager1", FileManager(show))
            .ok()?
            .build()
            .ok()?;
        // The default flags would give up when the name is taken, and lose it for good
        // to the next window. With only this one the bus keeps a place in the queue.
        connection
            .request_name_with_flags(NAME, RequestNameFlags::ReplaceExisting.into())
            .ok()?;
        Some(connection)
    }
}

/// Explorer asks the registry which program opens a folder. Only the part that
/// belongs to this user is changed.
#[cfg(windows)]
mod system {
    use super::Default_;
    use crate::error::{At, Code, Failure, Result};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;

    const PLACES: [&str; 2] = ["Directory", "Drive"];
    const VERB: &str = "pro-file";

    fn shell(place: &str) -> String {
        format!(r"HKCU\Software\Classes\{place}\shell")
    }

    fn reg(args: &[&str]) -> Result<String> {
        const NO_WINDOW: u32 = 0x0800_0000;
        let program = Path::new("reg");
        let output = Command::new(program)
            .args(args)
            .creation_flags(NO_WINDOW)
            .output()
            .at(program)?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(Failure::new(Code::Other, program, said));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn is_ours(place: &str) -> bool {
        reg(&["query", &shell(place), "/ve"]).is_ok_and(|text| {
            text.lines()
                .any(|l| l.contains("REG_SZ") && l.trim_end().ends_with(VERB))
        })
    }

    pub fn look() -> Default_ {
        Default_ {
            can: true,
            on: PLACES.iter().all(|p| is_ours(p)),
            waits: false,
        }
    }

    fn command() -> Result<String> {
        let program = std::env::current_exe().at(Path::new(""))?;
        Ok(format!("\"{}\" \"%1\"", program.display()))
    }

    /// The two installers use different folders. When this is the default but
    /// folders open in another copy, maybe an old one or one that is gone, this
    /// copy takes over.
    pub fn keep() -> Result<()> {
        let command = command()?;
        let leads_here = |place: &&str| {
            let key = format!(r"{}\{VERB}\command", shell(place));
            reg(&["query", &key, "/ve"]).is_ok_and(|text| text.contains(&command))
        };
        if look().on && !PLACES.iter().all(leads_here) {
            set(true)?;
        }
        Ok(())
    }

    pub fn set(on: bool) -> Result<()> {
        let command = command()?;
        for place in PLACES {
            let shell = shell(place);
            let verb = format!(r"{shell}\{VERB}");
            if on {
                reg(&["add", &verb, "/ve", "/d", "Pro File", "/f"])?;
                reg(&[
                    "add",
                    &format!(r"{verb}\command"),
                    "/ve",
                    "/d",
                    &command,
                    "/f",
                ])?;
                reg(&["add", &shell, "/ve", "/d", VERB, "/f"])?;
            } else {
                if is_ours(place) {
                    reg(&["delete", &shell, "/ve", "/f"])?;
                }
                // Gone already is fine too.
                let _ = reg(&["delete", &verb, "/f"]);
            }
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod system {
    use super::Default_;
    use crate::error::{Code, Failure, Result};

    pub fn look() -> Default_ {
        Default_ {
            can: false,
            on: false,
            waits: false,
        }
    }

    pub fn set(_: bool) -> Result<()> {
        let path = std::path::Path::new("");
        Err(Failure::new(Code::Unsupported, path, "not on this system"))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn addresses_from_other_programs() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let file = dir.join("سلام 100%.txt");
        std::fs::write(&file, "").unwrap();
        std::fs::write(dir.join("b"), "").unwrap();
        let uri = format!(
            "file://{}/%D8%B3%D9%84%D8%A7%D9%85%20100%25.txt",
            dir.display()
        );
        let show = read_address(OsStr::new(&uri)).unwrap();
        assert_eq!(show.dir, dir);
        assert_eq!(show.select, std::slice::from_ref(&file));
        assert_eq!(read_address(file.as_os_str()).unwrap(), show);
        assert_eq!(read_address(dir.as_os_str()).unwrap().select.len(), 0);
        assert!(read_address(OsStr::new("file:///no/such/file")).is_none());

        let all = [
            uri,
            format!("file://{}/b", dir.display()),
            format!("file://{}", dir.display()),
        ];
        let shows = system::by_folder(&all);
        assert_eq!(shows.len(), 2);
        assert_eq!(shows[0].select.len(), 2);
        assert_eq!(shows[1].select, [dir]);
    }

    #[test]
    fn paths_in_quotes() {
        assert_eq!(system::quoted(r#"/a b/$x"y"#), r#""/a b/\$x\"y""#);
        assert_eq!(system::quoted("/home/a/pro-file"), "/home/a/pro-file");
    }

    #[test]
    fn the_default_in_a_list() {
        let list = "[Added Associations]\ninode/directory=x.desktop;\n\n[Default Applications]\n\
                    text/plain=y.desktop\ninode/directory=a.desktop;b.desktop;\n";
        assert_eq!(system::chosen(list).unwrap(), "a.desktop");
        assert_eq!(system::chosen(&list[..60]), None);
        assert_eq!(system::chosen(""), None);
    }
}
