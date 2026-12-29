//! Folders on other computers. The system does the connecting: GVfs on Linux,
//! Finder on macOS, Explorer's own paths on Windows.

use serde::Deserialize;
use std::path::Path;

use crate::error::{Code, Failure, Result};

// Elsewhere the system asks for the password in its own window.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Deserialize)]
pub struct Server {
    /// `smb://host/share` or `sftp://host/folder`.
    pub address: String,
    #[serde(default)]
    pub user: String,
    pub password: Option<String>,
    /// The person saw the fingerprint of an unknown server and agreed.
    #[serde(default)]
    pub trust: bool,
}

const SCHEMES: [&str; 5] = ["smb", "sftp", "ftp", "dav", "davs"];

fn encode(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    text.bytes()
        .map(|b| match plain(b) {
            true => char::from(b).to_string(),
            false => format!("%{b:02X}"),
        })
        .collect()
}

/// The address with the user in it. Refuses anything that is not a server.
pub fn address(server: &Server) -> Result<String> {
    let text = server.address.trim();
    let bad = || Failure::new(Code::BadAddress, Path::new(text), "not a server address");
    let (scheme, rest) = text.split_once("://").ok_or_else(bad)?;
    let scheme = scheme.to_ascii_lowercase();
    let host = rest.split('/').next().unwrap_or("");
    let host_name = host.rsplit('@').next().unwrap_or("");
    if !SCHEMES.contains(&scheme.as_str())
        || host_name.is_empty()
        || host_name.starts_with('-')
        || text.chars().any(char::is_control)
    {
        return Err(bad());
    }
    let user = server.user.trim();
    if user.is_empty() || host.contains('@') {
        return Ok(format!("{scheme}://{rest}"));
    }
    Ok(format!("{scheme}://{}@{rest}", encode(user)))
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use crate::places::Disk;
    use crate::token_of;
    use std::ffi::OsStr;
    use std::fs;
    use std::io::{Read, Write};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    const PATIENCE: Duration = Duration::from_secs(40);

    fn gio(program: &OsStr) -> Command {
        let mut command = Command::new(program);
        command.env("LC_ALL", "C.UTF-8").env("LANGUAGE", "C");
        command
    }

    /// Answers the questions of `gio mount` the way a person at a terminal would.
    pub(super) fn mount(program: &OsStr, address: &str, server: &Server) -> Result<()> {
        let at = Path::new(address);
        let mut child = gio(program)
            .args(["mount", address])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Failure::new(Code::Unsupported, at, e))?;
        let (mut input, output, errors) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (say, hear) = mpsc::channel();
        let listen = |stream: Option<Box<dyn Read + Send>>, is_error: bool| {
            let say = say.clone();
            std::thread::spawn(move || {
                let (Some(mut stream), mut buffer) = (stream, [0u8; 1024]) else {
                    return;
                };
                while let Ok(n @ 1..) = stream.read(&mut buffer) {
                    let text = String::from_utf8_lossy(&buffer[..n]).into_owned();
                    if say.send((is_error, text)).is_err() {
                        break;
                    }
                }
            });
        };
        listen(output.map(|o| Box::new(o) as _), false);
        listen(errors.map(|e| Box::new(e) as _), true);
        drop(say);

        let (mut asked, mut error, mut passwords) = (String::new(), String::new(), 0);
        let end = Instant::now() + PATIENCE;
        let refusal = loop {
            let left = end.saturating_duration_since(Instant::now());
            match hear.recv_timeout(left) {
                Ok((true, text)) => error.push_str(&text),
                Ok((false, text)) => asked.push_str(&text),
                Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    break Some((Code::NoAnswer, "the server does not answer".to_owned()));
                }
            }
            if !asked.ends_with(": ") {
                continue;
            }
            let question = asked.lines().last().unwrap_or("");
            let reply = if question.starts_with("Password") {
                passwords += 1;
                match &server.password {
                    None => break Some((Code::Locked, "password needed".into())),
                    Some(_) if passwords > 1 => {
                        break Some((Code::WrongPassword, "refused".into()));
                    }
                    Some(password) => password.as_str(),
                }
            } else if question.starts_with("User") {
                server.user.trim()
            } else if question.starts_with("Choice") {
                // An unknown server shows its fingerprint and offers to go on.
                if !server.trust {
                    break Some((Code::UnknownServer, asked.trim().to_owned()));
                }
                "1"
            } else {
                "" // The suggested answer, such as WORKGROUP.
            };
            let sent = input.as_mut().map(|i| writeln!(i, "{reply}"));
            asked.clear();
            if !matches!(sent, Some(Ok(()))) {
                break None;
            }
        };
        drop(input);
        if let Some((code, detail)) = refusal {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Failure::new(code, at, detail));
        }
        let status = child.wait().map_err(|e| Failure::io(at, &e))?;
        let error = error.trim();
        if status.success() {
            return Ok(());
        }
        let code = match error {
            e if e.contains("ermission denied") => Code::WrongPassword,
            e if e.contains("upport") => Code::Unsupported,
            _ => Code::NoAnswer,
        };
        Err(Failure::new(code, at, error))
    }

    /// Where the files of a connected server are.
    fn place(address: &str) -> Option<String> {
        let output = gio(OsStr::new("gio"))
            .args(["info", "-a", "standard::name", address])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&output.stdout);
        let path = text.lines().find_map(|l| l.strip_prefix("local path: "))?;
        Some(token_of(Path::new(path.trim_end())))
    }

    pub fn connect(server: &Server) -> Result<Option<String>> {
        let address = address(server)?;
        // The service answers in the language of the desktop, so its words
        // cannot tell whether the server was connected already.
        if let Some(path) = place(&address) {
            return Ok(Some(path));
        }
        mount(OsStr::new("gio"), &address, server)?;
        Ok(place(&address))
    }

    fn folder() -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("gvfs"))
    }

    /// `smb-share:server=nas,share=films` reads better as `films (nas)`.
    pub(super) fn name_of(folder: &str) -> Option<String> {
        let (_, parts) = folder.split_once(':')?;
        let value = |key: &str| {
            let mut all = parts.split(',').filter_map(|p| p.split_once('='));
            all.find(|(k, _)| *k == key).map(|(_, v)| v)
        };
        let host = value("host").or(value("server"))?;
        Some(match value("share") {
            Some(share) => format!("{share} ({host})"),
            None => host.to_owned(),
        })
    }

    /// Only names are read: asking a sleeping server for its size could hang.
    pub fn connected() -> Vec<Disk> {
        let entries = folder().and_then(|f| fs::read_dir(f).ok());
        let entries = entries.into_iter().flatten().flatten();
        entries
            .filter_map(|entry| {
                Some(Disk {
                    name: name_of(entry.file_name().to_str()?)?,
                    id: None,
                    device: None,
                    eject: true,
                    path: Some(token_of(&entry.path())),
                    fs: "network".into(),
                    total: 0,
                    free: 0,
                    system: false,
                    network: true,
                })
            })
            .collect()
    }

    pub fn disconnect(path: &Path) -> Result<()> {
        if path.parent() != folder().as_deref() {
            return Err(Failure::new(Code::BadRequest, path, "not a server"));
        }
        let mut command = gio(OsStr::new("gio"));
        command.args(["mount", "-u"]).arg(path);
        let output = command.output().map_err(|e| Failure::io(path, &e))?;
        if output.status.success() {
            return Ok(());
        }
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(Failure::new(Code::Busy, path, message))
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;
    use crate::places::Disk;

    /// macOS asks for the password in its own window and shows the folder itself.
    #[cfg(target_os = "macos")]
    pub fn connect(server: &Server) -> Result<Option<String>> {
        let address = address(server)?;
        let at = Path::new(&address);
        if address.starts_with("sftp:") {
            return Err(Failure::new(Code::Unsupported, at, "no SFTP on macOS yet"));
        }
        let status = std::process::Command::new("open").arg(&address).status();
        match status {
            Ok(status) if status.success() => Ok(None),
            _ => Err(Failure::new(Code::NoAnswer, at, "could not be opened")),
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn connect(server: &Server) -> Result<Option<String>> {
        let address = address(server)?;
        let at = Path::new(&address);
        let Some(rest) = address.strip_prefix("smb://") else {
            return Err(Failure::new(Code::Unsupported, at, "only SMB on Windows"));
        };
        let (_, rest) = rest.split_once('@').unwrap_or(("", rest));
        let path = format!(r"\\{}", rest.trim_end_matches('/').replace('/', "\\"));
        std::fs::read_dir(&path).map_err(|e| Failure::io(Path::new(&path), &e))?;
        Ok(Some(crate::token_of(Path::new(&path))))
    }

    pub fn connected() -> Vec<Disk> {
        Vec::new()
    }

    pub fn disconnect(path: &Path) -> Result<()> {
        Err(Failure::new(Code::Unsupported, path, "use the system"))
    }
}

pub use system::{connect, connected, disconnect};

#[cfg(test)]
mod tests {
    use super::*;

    fn server(address: &str, user: &str) -> Server {
        Server {
            address: address.into(),
            user: user.into(),
            password: None,
            trust: false,
        }
    }

    #[test]
    fn only_servers_are_accepted() {
        let made = |a: &str, u: &str| address(&server(a, u)).ok();
        assert_eq!(
            made(" SFTP://nas.local/home ", "me@work").unwrap(),
            "sftp://me%40work@nas.local/home"
        );
        assert_eq!(made("smb://a@nas/x", "b").unwrap(), "smb://a@nas/x");
        for bad in [
            "",
            "nas",
            "file:///etc",
            "sftp://",
            "sftp:///x",
            "--help",
            "sftp://-oProxy/x",
            "sftp://a@-o/x",
        ] {
            assert!(made(bad, "").is_none(), "{bad}");
        }
    }

    /// Plays the part of `gio mount`, with its real questions.
    #[cfg(target_os = "linux")]
    #[test]
    fn questions_are_answered_and_unknown_servers_are_shown() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("gio");
        let script = r#"#!/bin/sh
printf 'Identity Verification Failed\nThe fingerprint is ab:cd\n[1] Log In Anyway\n[2] Cancel Login\nChoice: '
read c; [ "$c" = 1 ] || exit 3
printf 'Authentication Required\nUser [root]: '; read u
printf 'Domain [WORKGROUP]: '; read d
printf 'Password: '; read p
[ "$u:$d:$p" = 'me::good one' ] && exit 0
printf 'Password: '; read p
"#;
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut me = server("sftp://nas", "me");
        let go = |s: &Server| system::mount(program.as_os_str(), "sftp://nas", s);
        let first = go(&me).unwrap_err();
        assert_eq!(first.code, Code::UnknownServer);
        assert!(first.detail.contains("ab:cd"), "{}", first.detail);
        me.trust = true;
        assert_eq!(go(&me).unwrap_err().code, Code::Locked);
        me.password = Some("bad".into());
        assert_eq!(go(&me).unwrap_err().code, Code::WrongPassword);
        me.password = Some("good one".into());
        go(&me).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn names_of_connected_servers() {
        let name = |f: &str| system::name_of(f);
        assert_eq!(
            name("smb-share:server=nas,share=films").unwrap(),
            "films (nas)"
        );
        assert_eq!(
            name("sftp:host=example.org,user=me").unwrap(),
            "example.org"
        );
        assert!(name("mtp:x").is_none());
    }
}
