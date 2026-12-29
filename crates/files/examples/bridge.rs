//! Serves the window's interface to an ordinary browser, for automated tests.
//! Usage: bridge <ui folder> <folder to show>. Not part of the product.

use pro_file_files::App;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

type Listeners = Arc<Mutex<Vec<mpsc::Sender<String>>>>;

const BRIDGE: &str = r#"
const key = 'KEY';
window.__PRO_FILE_BRIDGE__ = {
  async call(name, input) {
    const reply = await fetch(`/call/${name}`, { method: 'POST', headers: { 'x-key': key }, body: JSON.stringify(input) });
    const value = await reply.json();
    if (!reply.ok) throw value;
    return value;
  },
  listen(handler) { return new Promise(ready => {
    const source = new EventSource(`/events?${key}`);
    this.show = handler;
    source.onmessage = e => handler(JSON.parse(e.data));
    source.onopen = ready;
  }); },
  // Stand-ins for the desktop. Tests play the other program through them.
  clipboard: { held: { paths: [], cut: false }, async read() { return this.held; }, async write(held) { this.held = held; } },
  dragOut(paths) { this.out = paths; return new Promise(end => { this.endDrag = end; }); },
  onDragIn(handler) { this.dragIn = handler; },
  picture: token => `/picture/${key}/${encodeURIComponent(token)}`,
};
"#;

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (ui, first) = (args.next().expect("ui folder"), args.next());
    // Other pages in the browser must not reach the file system through this.
    let mut random = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut random)
        .unwrap();
    let key: String = random.iter().map(|b| format!("{b:02x}")).collect();

    let listeners = Listeners::default();
    let to = listeners.clone();
    let cache = std::env::temp_dir().join(format!("pro-file-bridge-{}", std::process::id()));
    let app = App::new(cache, move |event| {
        to.lock()
            .unwrap()
            .retain(|l| l.send(event.to_string()).is_ok());
    });
    if let Some(show) = first.and_then(|dir| pro_file_files::read_address(dir.as_ref())) {
        app.show(show);
    }
    app.answer_calls();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("http://{}/", server.local_addr().unwrap());
    for stream in server.incoming().flatten() {
        let (app, ui, key, listeners) = (app.clone(), ui.clone(), key.clone(), listeners.clone());
        std::thread::spawn(move || {
            let _ = serve(stream, &app, &ui, &key, &listeners);
        });
    }
}

fn serve(
    stream: TcpStream,
    app: &App,
    ui: &Path,
    key: &str,
    listeners: &Listeners,
) -> std::io::Result<()> {
    let mut input = BufReader::new(stream.try_clone()?);
    let mut request = String::new();
    input.read_line(&mut request)?;
    let target = request.split(' ').nth(1).unwrap_or("/").to_owned();
    let (mut length, mut allowed) = (0, false);
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        let line = line.trim().to_ascii_lowercase();
        if let Some(n) = line.strip_prefix("content-length:") {
            length = n.trim().parse().unwrap_or(0);
        }
        allowed |= line.strip_prefix("x-key:").is_some_and(|k| k.trim() == key);
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    let mut out = stream;
    let mut reply = |status: &str, mime: &str, body: &[u8]| {
        write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-type: {mime}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        )?;
        out.write_all(body)
    };
    if let Some(name) = target.strip_prefix("/call/") {
        if !allowed {
            return reply("403 Forbidden", "text/plain", b"");
        }
        let input = serde_json::from_slice(&body).unwrap_or_default();
        return match app.call(name, input) {
            Ok(value) => reply("200 OK", "application/json", value.to_string().as_bytes()),
            Err(e) => reply(
                "400 Bad",
                "application/json",
                &serde_json::to_vec(&e).unwrap(),
            ),
        };
    }
    if let Some(address) = target.strip_prefix(&format!("/picture/{key}")) {
        return match app.picture(address) {
            Ok(picture) => reply("200 OK", picture.mime, &picture.bytes),
            Err(_) => reply("404 Not Found", "text/plain", b""),
        };
    }
    if target == format!("/events?{key}") {
        let (send, events) = mpsc::channel();
        listeners.lock().unwrap().push(send);
        out.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n:ok\n\n")?;
        for event in events {
            write!(out, "data: {event}\n\n")?;
        }
        return Ok(());
    }
    if target == "/bridge.js" {
        return reply(
            "200 OK",
            "text/javascript",
            BRIDGE.replace("KEY", key).as_bytes(),
        );
    }
    let name = if target == "/" {
        "index.html"
    } else {
        target.trim_start_matches('/')
    };
    let mime = match name.rsplit('.').next() {
        Some("html") => "text/html",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        _ => "application/octet-stream",
    };
    match std::fs::read(ui.join(name)) {
        Ok(bytes) if !name.contains("..") && name == "index.html" => {
            let page = String::from_utf8_lossy(&bytes).replacen(
                "<script",
                "<script src=\"bridge.js\"></script>\n<script",
                1,
            );
            reply("200 OK", mime, page.as_bytes())
        }
        Ok(bytes) if !name.contains("..") => reply("200 OK", mime, &bytes),
        _ => reply("404 Not Found", "text/plain", b""),
    }
}
