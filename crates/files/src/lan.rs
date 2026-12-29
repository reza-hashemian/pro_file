//! Sharing files with phones and computers in the same network. They need nothing
//! but a browser: this program answers at an address nobody can guess.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{At, Code, Failure, Result};
use crate::ops::{check_name, rename_new};
use crate::{App, Item, ItemKind, free_name, list, page, path_of, token_of};
use pro_file_sync::copy;

/// Always the same if it is free, so that one rule in a firewall is enough.
const PORT: u16 = 4870;
const MAX_CONNECTIONS: usize = 48;
const MAX_HEAD: u64 = 16 * 1024;
const PATIENCE: Duration = Duration::from_secs(40);
/// Kept free on the disk when others send files.
const RESERVE: u64 = 200 << 20;
const LOG: usize = 30;

#[derive(Default)]
pub struct Lan(Mutex<Option<Door>>);

/// The open port, as long as something is shared.
struct Door {
    port: u16,
    room: Arc<Room>,
}

struct Room {
    shares: Mutex<Vec<Arc<Share>>>,
    closed: AtomicBool,
    inside: AtomicUsize,
    tell: Box<dyn Fn() + Send + Sync>,
}

struct Share {
    id: u64,
    code: String,
    /// What is shared, with the names it is shown under.
    roots: Vec<Root>,
    /// Others may put files into the shared folder.
    receive: AtomicBool,
    persian: bool,
    open: AtomicBool,
    /// Cut off when the sharing ends.
    streams: Mutex<HashMap<u64, TcpStream>>,
    log: Mutex<VecDeque<Entry>>,
}

struct Root {
    name: OsString,
    path: PathBuf,
    dir: bool,
}

#[derive(Clone, Serialize, PartialEq)]
struct Entry {
    who: String,
    device: &'static str,
    what: String,
    kind: &'static str,
    time: u64,
}

#[derive(Deserialize)]
struct Start {
    paths: Vec<String>,
    persian: bool,
}

#[derive(Deserialize)]
struct Change {
    id: u64,
    #[serde(default)]
    receive: bool,
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

impl App {
    pub(crate) fn lan(&self, name: &str, input: Value) -> Result<Value> {
        fn args<T: serde::de::DeserializeOwned>(input: Value) -> Result<T> {
            serde_json::from_value(input)
                .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))
        }
        let lan = self.lan_shares();
        match name {
            "lan_state" => {}
            "lan_start" => {
                let start: Start = args(input)?;
                let paths = start.paths.iter().map(|p| path_of(p));
                let app = self.clone();
                lan.start(
                    &paths.collect::<Result<Vec<_>>>()?,
                    start.persian,
                    move || {
                        app.send(json!({ "type": "lan" }));
                    },
                )?;
            }
            "lan_receive" => {
                let change: Change = args(input)?;
                lan.with(change.id, |share| {
                    share.receive.store(change.receive, Ordering::SeqCst);
                });
            }
            "lan_stop" => lan.stop(args::<Change>(input)?.id),
            "lan_code" => return squares(&args::<Text>(input)?.text),
            _ => {
                return Err(Failure::new(
                    Code::BadRequest,
                    Path::new(name),
                    "unknown command",
                ));
            }
        }
        Ok(lan.state())
    }
}

impl Lan {
    fn start(
        &self,
        paths: &[PathBuf],
        persian: bool,
        tell: impl Fn() + Send + Sync + 'static,
    ) -> Result<()> {
        let mut roots: Vec<Root> = Vec::new();
        for given in paths {
            let path = given.canonicalize().at(given)?;
            let dir = path.is_dir();
            if !dir && !path.is_file() {
                return Err(Failure::new(Code::Special, given, "not a file or folder"));
            }
            let own = given.file_name().unwrap_or(OsStr::new("disk"));
            let mut name = own.to_os_string();
            // From search results, two files can have the same name.
            for n in 2.. {
                if roots.iter().all(|r| r.name != name) {
                    break;
                }
                name = format!("({n}) ").into();
                name.push(own);
            }
            roots.push(Root { name, path, dir });
        }
        if roots.is_empty() {
            return Err(Failure::new(Code::BadRequest, Path::new(""), "nothing"));
        }
        let mut door = self.0.lock().unwrap();
        if door.is_none() {
            *door = Some(Door::open(tell)?);
        }
        let shares = &door.as_ref().expect("just opened").room.shares;
        let mut shares = shares.lock().unwrap();
        let same = |s: &Arc<Share>| {
            s.roots.len() == roots.len()
                && s.roots.iter().zip(&roots).all(|(a, b)| a.path == b.path)
        };
        if let Some(at) = shares.iter().position(same) {
            // Asked for again: shown first, with the address it has.
            let share = shares.remove(at);
            shares.insert(0, share);
            return Ok(());
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        shares.insert(
            0,
            Arc::new(Share {
                id: NEXT.fetch_add(1, Ordering::SeqCst),
                code: secret(10)?,
                roots,
                receive: AtomicBool::new(false),
                persian,
                open: AtomicBool::new(true),
                streams: Mutex::default(),
                log: Mutex::default(),
            }),
        );
        Ok(())
    }

    fn with(&self, id: u64, run: impl FnOnce(&Share)) {
        if let Some(door) = &*self.0.lock().unwrap() {
            let shares = door.room.shares.lock().unwrap();
            if let Some(share) = shares.iter().find(|s| s.id == id) {
                run(share);
            }
        }
    }

    fn stop(&self, id: u64) {
        self.with(id, |share| {
            share.open.store(false, Ordering::SeqCst);
            for stream in share.streams.lock().unwrap().values() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        });
        let mut door = self.0.lock().unwrap();
        let Some(open) = &*door else { return };
        let mut shares = open.room.shares.lock().unwrap();
        shares.retain(|s| s.id != id);
        let empty = shares.is_empty();
        drop(shares);
        if empty {
            // Dropping closes the port.
            *door = None;
        }
    }

    fn state(&self) -> Value {
        let door = self.0.lock().unwrap();
        let Some(door) = &*door else {
            return json!({ "shares": [], "port": null, "addresses": [] });
        };
        let shares = door.room.shares.lock().unwrap();
        let shares: Vec<Value> = shares
            .iter()
            .map(|s| {
                json!({
                    "id": s.id,
                    "code": s.code,
                    "names": s.roots.iter().map(|r| r.name.to_string_lossy()).collect::<Vec<_>>(),
                    "paths": s.roots.iter().map(|r| token_of(&r.path)).collect::<Vec<_>>(),
                    "folder": s.inbox().is_some(),
                    "receive": s.receive.load(Ordering::SeqCst),
                    "log": *s.log.lock().unwrap(),
                })
            })
            .collect();
        json!({ "shares": shares, "port": door.port, "addresses": addresses() })
    }
}

/// Unguessable, and without letters that look alike.
fn secret(length: usize) -> Result<String> {
    // 32 letters, so every random byte gives one of them with the same chance.
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = vec![0; length];
    getrandom::fill(&mut bytes).map_err(|e| Failure::new(Code::Other, Path::new(""), e))?;
    let letter = |b: &u8| char::from(LETTERS[usize::from(b % 32)]);
    Ok(bytes.iter().map(letter).collect())
}

/// The black and white squares that a phone's camera reads.
fn squares(text: &str) -> Result<Value> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M)
        .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))?;
    let dark: Vec<bool> = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    Ok(json!({ "width": code.width(), "dark": dark }))
}

/// Where other devices reach this computer, the likeliest first.
fn addresses() -> Vec<String> {
    let mut found: Vec<(bool, Ipv4Addr)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !is_virtual(&i.name))
        .filter_map(|i| match i.addr {
            // Two addresses are no network, but the two ends of a VPN.
            if_addrs::IfAddr::V4(own) if own.prefixlen < 30 => Some((is_real(&i.name), own.ip)),
            _ => None,
        })
        .filter(|(_, ip)| ip.is_private() || ip.is_link_local())
        .collect();
    if found.iter().any(|(real, _)| *real) {
        found.retain(|(real, _)| *real);
    }
    // Nothing is sent: this only asks the system which way it would take.
    let main = UdpSocket::bind("0.0.0.0:0").and_then(|socket| {
        socket.connect("192.0.2.1:9")?;
        Ok(socket.local_addr()?.ip())
    });
    let main = main.ok();
    found.sort_by_key(|(_, ip)| (main != Some(IpAddr::V4(*ip)), ip.is_link_local(), *ip));
    found.dedup();
    found.iter().map(|(_, ip)| ip.to_string()).collect()
}

/// Networks between containers and virtual machines, and ways through a VPN, where
/// no phone is.
fn is_virtual(name: &str) -> bool {
    const STARTS: [&str; 13] = [
        "docker",
        "br-",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "lxc",
        "cni",
        "tun",
        "tap",
        "utun",
        "wg",
        "vEthernet",
    ];
    STARTS.iter().any(|s| name.starts_with(s))
}

/// Linux knows which networks have a card or an adapter. A VPN can have any name.
fn is_real(name: &str) -> bool {
    cfg!(target_os = "linux")
        && Path::new("/sys/class/net")
            .join(name)
            .join("device")
            .exists()
}

fn is_near(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(_) => false,
    }
}

impl Door {
    fn open(tell: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let any = Ipv4Addr::UNSPECIFIED;
        let listener = TcpListener::bind((any, PORT))
            .or_else(|_| TcpListener::bind((any, 0)))
            .at(Path::new(""))?;
        let port = listener.local_addr().at(Path::new(""))?.port();
        let room = Arc::new(Room {
            shares: Mutex::default(),
            closed: AtomicBool::new(false),
            inside: AtomicUsize::new(0),
            tell: Box::new(tell),
        });
        let inner = room.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if inner.closed.load(Ordering::SeqCst) {
                    return;
                }
                match stream {
                    Ok(stream) => inner.clone().welcome(stream),
                    // Out of file handles, for example. It passes.
                    Err(_) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        Ok(Self { port, room })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.room.closed.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for visitors, so that it lets go of the port.
        let own = (Ipv4Addr::LOCALHOST, self.port).into();
        let _ = TcpStream::connect_timeout(&own, Duration::from_millis(500));
    }
}

struct Request {
    method: String,
    /// The parts of the path, decoded.
    way: Vec<OsString>,
    query: String,
    length: Option<u64>,
    range: Option<String>,
    if_range: Option<String>,
    device: &'static str,
}

impl Room {
    fn welcome(self: Arc<Self>, stream: TcpStream) {
        let near = stream.peer_addr().is_ok_and(|a| is_near(a.ip()));
        if !near || self.inside.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            if near {
                self.inside.fetch_sub(1, Ordering::SeqCst);
            }
            return;
        }
        std::thread::spawn(move || {
            let _ = self.serve(stream);
            self.inside.fetch_sub(1, Ordering::SeqCst);
        });
    }

    fn serve(&self, stream: TcpStream) -> io::Result<()> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let who = stream.peer_addr()?.ip().to_string();
        let mut input = BufReader::new(stream.try_clone()?);
        let Some(request) = read_head(&mut input)? else {
            return Answer(&stream).plain("400 Bad Request");
        };
        let share = request.way.first().and_then(|code| {
            let shares = self.shares.lock().unwrap();
            shares.iter().find(|s| *code == *s.code).cloned()
        });
        let Some(share) = share else {
            // Makes trying addresses hopeless.
            std::thread::sleep(Duration::from_millis(400));
            return Answer(&stream).plain("404 Not Found");
        };
        let key = NEXT.fetch_add(1, Ordering::SeqCst);
        let own = stream.try_clone()?;
        share.streams.lock().unwrap().insert(key, own);
        // It may have ended between the two steps above.
        let result = if share.open.load(Ordering::SeqCst) {
            self.answer(&share, &request, &mut input, &stream, &who)
        } else {
            Ok(())
        };
        share.streams.lock().unwrap().remove(&key);
        let _ = stream.shutdown(Shutdown::Write);
        // What was not read would make the system cut the answer short.
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = io::copy(&mut input.take(1 << 20), &mut io::sink());
        result
    }

    fn note(
        &self,
        share: &Share,
        who: &str,
        device: &'static str,
        kind: &'static str,
        what: &OsStr,
    ) {
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let entry = Entry {
            who: who.to_owned(),
            device,
            what: what.to_string_lossy().into_owned(),
            kind,
            time: time.map_or(0, |t| t.as_millis() as u64),
        };
        let mut log = share.log.lock().unwrap();
        // A film is fetched in many pieces, and a page is opened again and again.
        let known = |e: &Entry| (&e.who, &e.what, e.kind) == (&entry.who, &entry.what, kind);
        if kind != "sent" && log.iter().any(known) {
            return;
        }
        log.push_front(entry);
        log.truncate(LOG);
        drop(log);
        (self.tell)();
    }

    fn answer(
        &self,
        share: &Share,
        request: &Request,
        input: &mut impl Read,
        stream: &TcpStream,
        who: &str,
    ) -> io::Result<()> {
        let mut out = Answer(stream);
        let way = &request.way[1..];
        let head_only = request.method == "HEAD";
        let note = |kind, what: &OsStr| self.note(share, who, request.device, kind, what);
        if request.method == "PUT" {
            let Some((name, folder)) = way.split_last() else {
                return out.plain("404 Not Found");
            };
            let folder = match share.find(folder) {
                Some(Found::Folder(path)) if share.receive.load(Ordering::SeqCst) => path,
                _ => return out.plain("403 Forbidden"),
            };
            return match receive(input, request.length, &folder, name) {
                Ok(path) => {
                    note("sent", path.file_name().unwrap_or_default());
                    out.plain("201 Created")
                }
                Err(status) => out.plain(status),
            };
        }
        if !matches!(request.method.as_str(), "GET" | "HEAD") {
            return out.plain("405 Method Not Allowed");
        }
        let Some(found) = share.find(way) else {
            return out.plain("404 Not Found");
        };
        let whole = request.query == "zip";
        match found {
            Found::File(path) => {
                note("took", path.file_name().unwrap_or_default());
                out.file(&path, request, head_only)
            }
            _ if whole => {
                let name = match way.last() {
                    Some(name) => name.clone(),
                    None if share.roots.len() == 1 => share.roots[0].name.clone(),
                    None => "Pro File".into(),
                };
                note("took", &name);
                let mut file = name;
                file.push(".zip");
                out.head(
                    "200 OK",
                    &format!(
                        "content-type: application/zip\r\ncontent-disposition: {}\r\n",
                        disposition("attachment", &file)
                    ),
                )?;
                if head_only {
                    return Ok(());
                }
                let roots: Vec<(OsString, PathBuf)> = match found {
                    Found::Folder(path) => share.inside(&path).into_iter().map(named).collect(),
                    _ => share
                        .roots
                        .iter()
                        .map(|r| (r.name.clone(), r.path.clone()))
                        .collect(),
                };
                pack(share, roots, stream)
            }
            found => {
                note("opened", way.last().map_or(OsStr::new(""), |n| n));
                let folder = matches!(found, Found::Folder(_));
                let rows = match found {
                    Found::Folder(path) => share.inside(&path),
                    _ => share
                        .roots
                        .iter()
                        .filter_map(|r| {
                            let mut item = Item::read(&r.path).ok()?;
                            item.name = r.name.to_string_lossy().into_owned();
                            Some((item, r.name.clone()))
                        })
                        .map(|(item, name)| page::Row { item, name })
                        .collect(),
                };
                let receive = folder && share.receive.load(Ordering::SeqCst);
                let title = match way.last() {
                    None if share.roots.len() == 1 => share.roots[0].name.clone(),
                    None => "Pro File".into(),
                    Some(name) => name.clone(),
                };
                let nonce = secret(20).map_err(|e| io::Error::other(e.detail))?;
                let html = page::folder(&page::View {
                    title: &title,
                    code: &share.code,
                    way,
                    rows: &rows,
                    receive,
                    persian: share.persian,
                    nonce: &nonce,
                });
                out.head("200 OK", &format!(
                    "content-type: text/html; charset=utf-8\r\ncontent-length: {}\r\ncontent-security-policy: default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n",
                    html.len()
                ))?;
                if head_only {
                    Ok(())
                } else {
                    out.0.write_all(html.as_bytes())
                }
            }
        }
    }
}

fn named(row: page::Row) -> (OsString, PathBuf) {
    let path = path_of(&row.item.path).unwrap_or_default();
    (row.name, path)
}

/// Reads up to the empty line. `None`: this is no request we understand.
fn read_head(input: &mut impl BufRead) -> io::Result<Option<Request>> {
    let mut input = input.take(MAX_HEAD);
    let mut line = String::new();
    let mut next = |line: &mut String| -> io::Result<bool> {
        line.clear();
        let mut bytes = Vec::new();
        input.read_until(b'\n', &mut bytes)?;
        *line = String::from_utf8_lossy(&bytes).trim_end().to_owned();
        Ok(bytes.ends_with(b"\n"))
    };
    if !next(&mut line)? {
        return Ok(None);
    }
    let mut words = line.split(' ');
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return Ok(None);
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method: method.to_owned(),
        way: Vec::new(),
        query: query.to_owned(),
        length: None,
        range: None,
        if_range: None,
        device: "",
    };
    for part in path.split('/').filter(|part| !part.is_empty()) {
        match from_bytes(crate::api::decode_bytes(part)) {
            Some(name) if is_one_name(&name) => request.way.push(name),
            _ => return Ok(None),
        }
    }
    loop {
        if !next(&mut line)? {
            return Ok(None);
        }
        if line.is_empty() {
            return Ok(Some(request));
        }
        let Some((name, value)) = line.split_once(':') else {
            return Ok(None);
        };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => match value.parse() {
                Ok(length) => request.length = Some(length),
                Err(_) => return Ok(None),
            },
            "range" => request.range = Some(value.to_owned()),
            "if-range" => request.if_range = Some(value.to_owned()),
            "user-agent" => request.device = device(value),
            _ => {}
        }
    }
}

fn device(agent: &str) -> &'static str {
    let known = [
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Macintosh", "Mac"),
        ("Linux", "Linux"),
    ];
    known
        .iter()
        .find(|(sign, _)| agent.contains(sign))
        .map_or("", |(_, name)| name)
}

#[cfg(unix)]
fn from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Some(OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    String::from_utf8(bytes).ok().map(OsString::from)
}

/// Never a way out of the folder: no `..`, no separators, no other streams.
fn is_one_name(name: &OsStr) -> bool {
    use std::path::Component;
    let bytes = name.as_encoded_bytes();
    let mut parts = Path::new(name).components();
    matches!((parts.next(), parts.next()), (Some(Component::Normal(part)), None) if part == name)
        && !bytes.contains(&0)
        && !(cfg!(windows) && bytes.contains(&b':'))
}

enum Found {
    /// The list of everything that is shared together.
    Start,
    Folder(PathBuf),
    File(PathBuf),
}

impl Share {
    /// The one shared folder, whose content is shown at once.
    fn inbox(&self) -> Option<&Root> {
        match &self.roots[..] {
            [only] if only.dir => Some(only),
            _ => None,
        }
    }

    /// Hidden files, and links that lead out of what is shared, do not exist here.
    fn find(&self, way: &[OsString]) -> Option<Found> {
        let (root, rest) = match self.inbox() {
            Some(root) => (root, way),
            None => {
                let Some((first, rest)) = way.split_first() else {
                    return Some(Found::Start);
                };
                (self.roots.iter().find(|r| r.name == *first)?, rest)
            }
        };
        let mut path = root.path.clone();
        for name in rest {
            path.push(name);
            if Item::read(&path).ok()?.hidden {
                return None;
            }
        }
        let real = path.canonicalize().ok()?;
        let below = real.strip_prefix(&root.path).ok()?;
        // A link may lead to a hidden file beside it.
        let mut step = root.path.clone();
        for part in below.components() {
            step.push(part);
            if Item::read(&step).ok()?.hidden {
                return None;
            }
        }
        let meta = real.metadata().ok()?;
        if meta.is_dir() {
            Some(Found::Folder(real))
        } else if meta.is_file() {
            Some(Found::File(real))
        } else {
            None
        }
    }

    /// What others see of a folder.
    fn inside(&self, dir: &Path) -> Vec<page::Row> {
        let within = |path: &Path| {
            path.canonicalize()
                .is_ok_and(|real| self.roots.iter().any(|r| real.starts_with(&r.path)))
        };
        let mut rows: Vec<page::Row> = list(dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|i| !i.hidden && matches!(i.kind, ItemKind::Dir | ItemKind::File))
            .filter_map(|item| {
                let path = path_of(&item.path).ok()?;
                let name = path.file_name()?.to_os_string();
                (item.link.is_none() || within(&path)).then_some(page::Row { item, name })
            })
            .collect();
        rows.sort_by_key(|row| row.item.kind != ItemKind::Dir);
        rows
    }
}

/// Writes a sent file next to its place first, so that a half one is never seen.
fn receive(
    input: &mut impl Read,
    length: Option<u64>,
    dir: &Path,
    name: &OsStr,
) -> std::result::Result<PathBuf, &'static str> {
    const BAD: &str = "400 Bad Request";
    const BROKEN: &str = "500 Internal Server Error";
    let name = name.to_str().ok_or(BAD)?;
    let length = length.ok_or("411 Length Required")?;
    check_name(dir, name).map_err(|_| BAD)?;
    if name.starts_with('.') {
        return Err("403 Forbidden");
    }
    let free = fs4::available_space(dir).unwrap_or(u64::MAX);
    if free < length.saturating_add(RESERVE) {
        return Err("507 Insufficient Storage");
    }
    let part = dir.join(format!(".pro-file-{}.part", secret(8).map_err(|_| BROKEN)?));
    let mut file = File::create_new(&part).map_err(|_| BROKEN)?;
    let result = (|| {
        let copied = io::copy(&mut input.take(length), &mut file)?;
        if copied != length {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        file.sync_all()?;
        drop(file);
        loop {
            // Someone else can take the name between these two steps.
            let target = free_name(&dir.join(name));
            match rename_new(&part, &target) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
                Ok(()) => return Ok(target),
            }
        }
    })();
    result.map_err(|_| {
        let _ = fs::remove_file(&part);
        BROKEN
    })
}

struct Answer<'a>(&'a TcpStream);

impl Answer<'_> {
    fn head(&mut self, status: &str, more: &str) -> io::Result<()> {
        let mut out = self.0;
        out.write_all(format!(
            "HTTP/1.1 {status}\r\nconnection: close\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\nx-content-type-options: nosniff\r\n{more}\r\n"
        ).as_bytes())
    }

    fn plain(&mut self, status: &str) -> io::Result<()> {
        self.head(
            status,
            &format!(
                "content-type: text/plain\r\ncontent-length: {}\r\n",
                status.len()
            ),
        )?;
        (&*self.0).write_all(status.as_bytes())
    }

    fn file(&mut self, path: &Path, request: &Request, head_only: bool) -> io::Result<()> {
        let Ok(mut file) = copy::open_regular(path) else {
            return self.plain("404 Not Found");
        };
        let meta = file.metadata()?;
        let size = meta.len();
        let tag = format!("\"{size:x}-{:x}\"", copy::mtime_ns(&meta));
        let name = path.file_name().unwrap_or_default();
        let mime = page::mime(name);
        let way = if request.query == "get" || mime == page::UNKNOWN {
            "attachment"
        } else {
            "inline"
        };
        let mut more = format!(
            "content-type: {mime}\r\ncontent-disposition: {}\r\naccept-ranges: bytes\r\netag: {tag}\r\n",
            disposition(way, name)
        );
        // A download goes on where it stopped, unless the file has changed.
        let same = request.if_range.as_ref().is_none_or(|known| *known == tag);
        let range = request.range.as_deref().filter(|_| same);
        let (status, from, length) = match range.map(|r| read_range(r, size)) {
            None | Some(Range::Ignore) => ("200 OK", 0, size),
            Some(Range::Part(from, to)) => {
                more += &format!("content-range: bytes {from}-{to}/{size}\r\n");
                ("206 Partial Content", from, to - from + 1)
            }
            Some(Range::Outside) => {
                return self.head(
                    "416 Range Not Satisfiable",
                    &format!("content-range: bytes */{size}\r\ncontent-length: 0\r\n"),
                );
            }
        };
        more += &format!("content-length: {length}\r\n");
        self.head(status, &more)?;
        if !head_only {
            file.seek(SeekFrom::Start(from))?;
            io::copy(&mut file.take(length), &mut &*self.0)?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Range {
    Part(u64, u64),
    Outside,
    /// Not understood, or several at once: the whole file is a right answer too.
    Ignore,
}

fn read_range(text: &str, size: u64) -> Range {
    let Some((from, to)) = text.strip_prefix("bytes=").and_then(|r| r.split_once('-')) else {
        return Range::Ignore;
    };
    let (from, to) = match (from.trim().parse::<u64>(), to.trim().parse::<u64>()) {
        (Ok(from), Ok(to)) if from <= to => (from, to),
        (Ok(from), Err(_)) if to.trim().is_empty() => (from, u64::MAX),
        (Err(_), Ok(last)) if from.trim().is_empty() && last > 0 => {
            (size.saturating_sub(last), u64::MAX)
        }
        _ => return Range::Ignore,
    };
    if from >= size {
        return Range::Outside;
    }
    Range::Part(from, to.min(size - 1))
}

fn disposition(way: &str, name: &OsStr) -> String {
    format!(
        "{way}; filename*=UTF-8''{}",
        page::encode(OsStr::new(&*name.to_string_lossy()))
    )
}

/// Sends folders as one file, packed while it is sent. Nothing is compressed: films
/// and photos would not get smaller, and it would only cost time.
fn pack(share: &Share, roots: Vec<(OsString, PathBuf)>, stream: &TcpStream) -> io::Result<()> {
    let out = io::BufWriter::with_capacity(128 << 10, stream);
    let mut zip = zip::ZipWriter::new_stream(out);
    let mut left: Vec<(String, PathBuf)> = roots
        .into_iter()
        .rev()
        .map(|(name, path)| (name.to_string_lossy().into_owned(), path))
        .collect();
    while let Some((name, path)) = left.pop() {
        if !share.open.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        let meta = path.symlink_metadata();
        let Ok(meta) = meta else { continue };
        if meta.is_dir() {
            zip.add_directory(&name, options)?;
            for row in share.inside(&path) {
                // Links could lead round in circles.
                if row.item.link.is_none() {
                    let (own, path) = named(row);
                    left.push((format!("{name}/{}", own.to_string_lossy()), path));
                }
            }
        } else if let Ok(mut file) = copy::open_regular(&path) {
            zip.start_file(&name, options.large_file(meta.len() >= u32::MAX.into()))?;
            io::copy(&mut file, &mut zip)?;
        }
    }
    zip.finish()?.into_inner().flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name that must be escaped, as far as the system allows such names.
    const ODD: &str = if cfg!(windows) {
        "a&b.html"
    } else {
        "<b>.html"
    };

    struct Shared {
        _dir: tempfile::TempDir,
        root: PathBuf,
        lan: Lan,
        base: String,
        port: u16,
    }

    impl Shared {
        fn new(what: &[&str]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap().join("پوشه");
            fs::create_dir_all(root.join("sub/deep")).unwrap();
            fs::write(root.join("a b.txt"), "0123456789").unwrap();
            fs::write(root.join("sub/deep").join(ODD), "<script>1</script>").unwrap();
            fs::write(root.join(".env"), "SECRET").unwrap();
            fs::write(root.parent().unwrap().join("outside.txt"), "OUTSIDE").unwrap();
            let lan = Lan::default();
            let paths: Vec<_> = what.iter().map(|w| root.join(w)).collect();
            lan.start(&paths, false, || ()).unwrap();
            let state = lan.state();
            let code = state["shares"][0]["code"].as_str().unwrap();
            Self {
                base: format!("/{code}"),
                port: state["port"].as_u64().unwrap() as u16,
                _dir: dir,
                root,
                lan,
            }
        }

        fn id(&self) -> u64 {
            self.lan.state()["shares"][0]["id"].as_u64().unwrap()
        }

        fn raw(&self, text: &str, body: &[u8]) -> (String, Vec<u8>) {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
            let _ = stream.shutdown(Shutdown::Write);
            let mut all = Vec::new();
            stream.read_to_end(&mut all).unwrap();
            let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let body = all.split_off(end + 4);
            (String::from_utf8(all).unwrap(), body)
        }

        fn get(&self, way: &str, more: &str) -> (String, String) {
            let text = format!("GET {}{way} HTTP/1.1\r\nhost: x\r\n{more}\r\n", self.base);
            let (head, body) = self.raw(&text, b"");
            (head, String::from_utf8_lossy(&body).into_owned())
        }

        fn put(&self, way: &str, length: usize, body: &str) -> String {
            let text = format!(
                "PUT {}{way} HTTP/1.1\r\ncontent-length: {length}\r\n\r\n",
                self.base
            );
            self.raw(&text, body.as_bytes()).0
        }
    }

    #[test]
    fn a_folder_is_listed_and_its_files_are_sent() {
        let s = Shared::new(&[""]);
        let (head, page) = s.get("/", "");
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(page.contains("a b.txt") && page.contains("/sub"));
        assert!(!page.contains(".env"));
        let (head, page) = s.get("/sub/deep", "");
        assert!(head.contains("content-security-policy: default-src 'none'"));
        assert!(page.contains(&page::escape(ODD)) && !page.contains(ODD));
        let (head, body) = s.get("/a%20b.txt", "");
        assert!(head.contains("text/plain") && head.contains("content-length: 10"));
        assert_eq!(body, "0123456789");
        // Pages of others never run here.
        assert!(
            s.get(&format!("/sub/deep/{}", page::encode(ODD.as_ref())), "")
                .0
                .contains("attachment")
        );
    }

    #[test]
    fn nothing_outside_and_nothing_hidden_is_reached() {
        let s = Shared::new(&[""]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(
                s.root.parent().unwrap().join("outside.txt"),
                s.root.join("out"),
            )
            .unwrap();
            symlink(s.root.join(".env"), s.root.join("env")).unwrap();
            symlink(s.root.join("a b.txt"), s.root.join("fine")).unwrap();
            assert_eq!(s.get("/fine", "").1, "0123456789");
            assert!(!s.get("/", "").1.contains(">out<"));
        }
        for way in [
            "/../outside.txt",
            "/%2e%2e/outside.txt",
            "/..%2foutside.txt",
            "/sub/../../outside.txt",
            "/.env",
            "/env",
            "/out",
            "//etc/passwd",
            "/%2fetc%2fpasswd",
            "/a%20b.txt%00",
            "/none",
        ] {
            let (head, body) = s.get(way, "");
            assert!(head.starts_with("HTTP/1.1 40"), "{way}: {head}");
            assert!(!body.contains("SECRET") && !body.contains("OUTSIDE"));
        }
        let wrong = s.raw("GET /aaaaaaaaaa/ HTTP/1.1\r\n\r\n", b"").0;
        assert!(wrong.starts_with("HTTP/1.1 404"));
        assert!(
            s.raw("GET / HTTP/1.1\r\n\r\n", b"")
                .0
                .starts_with("HTTP/1.1 404")
        );
    }

    #[test]
    fn downloads_go_on_where_they_stopped() {
        let s = Shared::new(&["a b.txt"]);
        let (head, body) = s.get("/a%20b.txt", "range: bytes=3-5\r\n");
        assert!(head.starts_with("HTTP/1.1 206") && head.contains("bytes 3-5/10"));
        assert_eq!(body, "345");
        assert_eq!(
            s.get("/a%20b.txt", "range: bytes=8-\r\nif-range: \"old\"\r\n")
                .1
                .len(),
            10
        );
        assert!(
            s.get("/a%20b.txt", "range: bytes=10-\r\n")
                .0
                .starts_with("HTTP/1.1 416")
        );
        assert_eq!(read_range("bytes=-4", 10), Range::Part(6, 9));
        assert_eq!(read_range("bytes=-40", 10), Range::Part(0, 9));
        assert_eq!(read_range("bytes=5-2", 10), Range::Ignore);
        assert_eq!(read_range("bytes=0-1,4-5", 10), Range::Ignore);
        assert_eq!(read_range("bytes=0-", 0), Range::Outside);
    }

    #[test]
    fn a_folder_comes_as_one_file_without_what_is_hidden() {
        let s = Shared::new(&["", "a b.txt"]);
        assert!(s.get("/", "").1.contains("a b.txt"));
        let text = format!("GET {}/?zip HTTP/1.1\r\n\r\n", s.base);
        let (_, bytes) = s.raw(&text, b"");
        let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes)).unwrap();
        let names: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        assert!(names.contains(&format!("پوشه/sub/deep/{ODD}")), "{names:?}");
        assert!(names.contains(&"a b.txt".to_owned()));
        assert!(!names.iter().any(|n| n.contains(".env")));
        let mut text = String::new();
        zip.by_name("پوشه/a b.txt")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "0123456789");
    }

    #[test]
    fn files_are_received_only_when_allowed_and_never_replace() {
        let s = Shared::new(&[""]);
        assert!(s.put("/new.txt", 3, "abc").starts_with("HTTP/1.1 403"));
        s.lan
            .with(s.id(), |share| share.receive.store(true, Ordering::SeqCst));
        assert!(
            s.put("/sub/%D8%B3.txt", 3, "abc")
                .starts_with("HTTP/1.1 201")
        );
        assert_eq!(fs::read(s.root.join("sub/س.txt")).unwrap(), b"abc");
        assert!(s.put("/a%20b.txt", 3, "abc").starts_with("HTTP/1.1 201"));
        assert_eq!(fs::read(s.root.join("a b.txt")).unwrap(), b"0123456789");
        assert_eq!(fs::read(s.root.join("a b (2).txt")).unwrap(), b"abc");
        // Cut off in the middle: nothing stays.
        assert!(s.put("/half", 50, "abc").starts_with("HTTP/1.1 500"));
        for way in ["/.bashrc", "/..%2fx", "/sub/../../x", "/none/x", ""] {
            assert!(s.put(way, 1, "a").starts_with("HTTP/1.1 40"), "{way}");
        }
        let left = fs::read_dir(&s.root).unwrap().flatten();
        let names: Vec<_> = left.map(|e| e.file_name()).collect();
        assert!(
            !names
                .iter()
                .any(|n| n.to_string_lossy().ends_with(".part") || n == "half")
        );
        assert!(!s.root.parent().unwrap().join("x").exists());
    }

    #[test]
    fn the_end_closes_the_port() {
        let s = Shared::new(&[""]);
        // Asked for twice, it stays one.
        s.lan
            .start(std::slice::from_ref(&s.root), false, || ())
            .unwrap();
        assert_eq!(s.lan.state()["shares"].as_array().unwrap().len(), 1);
        s.get("/", "user-agent: iPhone\r\n");
        assert_eq!(s.lan.state()["shares"][0]["log"][0]["device"], "iPhone");
        s.lan.stop(s.id());
        assert_eq!(s.lan.state()["shares"].as_array().unwrap().len(), 0);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, s.port)).is_err());
    }

    #[test]
    fn only_this_network() {
        for (ip, near) in [
            ("192.168.1.4", true),
            ("127.0.0.1", true),
            ("8.8.8.8", false),
            ("::1", false),
        ] {
            assert_eq!(is_near(ip.parse().unwrap()), near, "{ip}");
        }
        assert!(is_virtual("docker0") && is_virtual("br-1a2b") && !is_virtual("wlp3s0"));
    }
}
