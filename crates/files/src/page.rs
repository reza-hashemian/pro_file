//! The page that others see in their browser when something is shared.

use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::path::Path;

use crate::{Item, ItemKind};

pub struct Row {
    pub item: Item,
    /// The name as it is on the disk, for the address.
    pub name: OsString,
}

pub struct View<'a> {
    pub title: &'a OsStr,
    pub code: &'a str,
    pub way: &'a [OsString],
    pub rows: &'a [Row],
    pub receive: bool,
    pub persian: bool,
    pub nonce: &'a str,
}

pub const UNKNOWN: &str = "application/octet-stream";

/// Only what a browser shows without running anything in it. The rest is downloaded.
pub fn mime(name: &OsStr) -> &'static str {
    let ext = Path::new(name).extension().unwrap_or_default();
    match ext.to_string_lossy().to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "heic" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" | "csv" | "srt" => "text/plain; charset=utf-8",
        _ => UNKNOWN,
    }
}

/// For one part of an address.
pub fn encode(name: &OsStr) -> String {
    let mut out = String::new();
    for &b in name.as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b.into());
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn size(bytes: u64, persian: bool) -> String {
    let units = if persian {
        ["بایت", "کیلوبایت", "مگابایت", "گیگابایت"]
    } else {
        ["bytes", "KB", "MB", "GB"]
    };
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 1000.0 && unit < 3 {
        value /= 1000.0;
        unit += 1;
    }
    let digits = usize::from(unit > 0 && value < 100.0);
    let number = format!("{value:.digits$}");
    if !persian {
        return format!("{number} {}", units[unit]);
    }
    let number: String = number
        .chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => char::from_u32('۰' as u32 + d).unwrap_or(c),
            None => '٫',
        })
        .collect();
    format!("{number} {}", units[unit])
}

const STYLE: &str = "
:root{color-scheme:light dark;--ink:#1d1d1f;--dim:#64646a;--page:#f5f5f7;--card:#fff;--line:#e2e2e7;--blue:#0a6ae0}
@media (prefers-color-scheme:dark){:root{--ink:#f1f1f4;--dim:#a5a5ad;--page:#161618;--card:#232326;--line:#37373c;--blue:#5aa2ff}}
*{box-sizing:border-box}
body{margin:0;background:var(--page);color:var(--ink);font:16px/1.5 Vazirmatn,-apple-system,'Segoe UI',Roboto,sans-serif}
main{max-width:720px;margin:0 auto;padding:22px 16px 60px}
nav{font-size:14px;color:var(--dim);overflow-wrap:anywhere}nav a{color:var(--blue);text-decoration:none}
h1{font-size:22px;margin:4px 0 16px;overflow-wrap:anywhere}
ul{list-style:none;margin:0;padding:0;background:var(--card);border-radius:14px;overflow:hidden}
li{display:flex;align-items:center;border-top:1px solid var(--line)}li:first-child{border-top:0}
li a{color:inherit;text-decoration:none}
.go{flex:1;min-width:0;display:flex;align-items:center;gap:12px;padding:12px 16px;min-height:56px}
.go span{min-width:0;overflow-wrap:anywhere}.go small{display:block;color:var(--dim);font-size:13px}
svg{width:26px;height:26px;flex:none;fill:none;stroke:var(--dim);stroke-width:1.6;stroke-linejoin:round;stroke-linecap:round}
.dir svg{fill:var(--blue);stroke:var(--blue)}
.get{flex:none;padding:14px 16px}.get svg{width:22px;height:22px;stroke:var(--blue);display:block}
.acts{display:flex;flex-wrap:wrap;gap:10px;margin:0 0 16px}
.btn{display:inline-flex;align-items:center;min-height:44px;padding:0 20px;border-radius:12px;background:var(--card);color:var(--ink);text-decoration:none;font:inherit;border:1px solid var(--line);cursor:pointer}
.main{background:#0a6ae0;color:#fff;border:0}
.none{padding:44px 16px;text-align:center;color:var(--dim)}
#sent{margin:0 0 16px}#sent:empty{display:none}#sent li{padding:11px 16px;gap:12px}#sent bdi{flex:1;min-width:0;overflow-wrap:anywhere}#sent progress{width:90px}
.drop{outline:3px dashed var(--blue);outline-offset:-8px}
[hidden]{display:none}";

const SCRIPT: &str = "
const pick = document.getElementById('pick'), sent = document.getElementById('sent'), text = document.body.dataset;
const send = file => new Promise(done => {
  const row = document.createElement('li'), name = document.createElement('bdi'), bar = document.createElement('progress');
  name.textContent = file.name; bar.value = 0; row.append(name, bar); sent.append(row);
  const ask = new XMLHttpRequest();
  const end = good => { bar.replaceWith(good ? '✓' : ask.status === 507 ? text.full : text.failed); done(good); };
  ask.open('PUT', location.pathname.replace(/\\/?$/, '/') + encodeURIComponent(file.name));
  ask.upload.onprogress = e => { bar.value = e.loaded / (e.total || 1); };
  ask.onload = () => end(ask.status === 201);
  ask.onerror = () => end(false);
  ask.send(file);
});
let line = Promise.resolve(true);
const all = files => {
  const mine = [...files];
  line = line.then(async before => { let good = before; for (const file of mine) good = await send(file) && good; return good; });
  const last = line;
  last.then(good => { if (good && last === line && mine.length) setTimeout(() => location.reload(), 900); });
};
document.getElementById('add').onclick = () => pick.click();
pick.onchange = () => { all(pick.files); pick.value = ''; };
addEventListener('dragover', e => { e.preventDefault(); document.body.classList.add('drop'); });
addEventListener('dragleave', e => { if (!e.relatedTarget) document.body.classList.remove('drop'); });
addEventListener('drop', e => { e.preventDefault(); document.body.classList.remove('drop'); all(e.dataTransfer.files); });";

const FOLDER: &str = "<svg viewBox='0 0 24 24'><path d='M3 6.5h6l2 2.5h10v9.5H3z'/></svg>";
const FILE: &str = "<svg viewBox='0 0 24 24'><path d='M6 3h8l4 4v14H6zM14 3v4h4'/></svg>";
const GET: &str = "<svg viewBox='0 0 24 24'><path d='M12 4v11m-5-4.5 5 5 5-5M5 20h14'/></svg>";

pub fn folder(view: &View) -> String {
    let say = |fa: &'static str, en: &'static str| if view.persian { fa } else { en };
    let title = escape(&view.title.to_string_lossy());
    let mut base = format!("/{}", view.code);
    let mut crumbs = String::new();
    if !view.way.is_empty() {
        let _ = write!(crumbs, "<a href='{base}/'>{}</a>", say("شروع", "Start"));
        for (i, name) in view.way.iter().enumerate() {
            base = format!("{base}/{}", encode(name));
            if i + 1 < view.way.len() {
                let name = escape(&name.to_string_lossy());
                let _ = write!(crumbs, " / <a href='{base}/'><bdi>{name}</bdi></a>");
            }
        }
    }
    let mut rows = String::new();
    for Row { item, name } in view.rows {
        let dir = item.kind == ItemKind::Dir;
        let (address, shown) = (format!("{base}/{}", encode(name)), escape(&item.name));
        let (class, picture, about, get) = if dir {
            ("dir", FOLDER, String::new(), "/?zip")
        } else {
            ("", FILE, size(item.size, view.persian), "?get")
        };
        let slash = if dir { "/" } else { "" };
        let _ = write!(
            rows,
            "<li class='{class}'><a class='go' href='{address}{slash}'>{picture}<span><bdi>{shown}</bdi><small>{about}</small></span></a>\
             <a class='get' href='{address}{get}' title='{label}' aria-label='{label}'>{GET}</a></li>",
            label = say("دانلود", "Download"),
        );
    }
    let list = if rows.is_empty() {
        format!(
            "<div class='none'>{}</div>",
            say("اینجا خالی است.", "Nothing here.")
        )
    } else {
        format!("<ul>{rows}</ul>")
    };
    let mut acts = String::new();
    if view.receive {
        let _ = write!(
            acts,
            "<button class='btn main' id='add'>{}</button><input id='pick' type='file' multiple hidden>",
            say("فرستادن فایل", "Send files"),
        );
    }
    if view.rows.len() > 1 {
        let _ = write!(
            acts,
            "<a class='btn' href='{base}/?zip'>{}</a>",
            say("دانلود همه با هم", "Download all"),
        );
    }
    let script = if view.receive {
        format!("<script nonce='{}'>{SCRIPT}</script>", view.nonce)
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html lang='{lang}' dir='{dir}'><head><meta charset='utf-8'>\
         <meta name='viewport' content='width=device-width,initial-scale=1'><title>{title}</title>\
         <style nonce='{nonce}'>{STYLE}</style></head>\
         <body data-failed='{failed}' data-full='{full}'><main><nav>{crumbs}</nav><h1><bdi>{title}</bdi></h1>\
         <div class='acts'>{acts}</div><ul id='sent'></ul>{list}</main>{script}</body></html>",
        lang = say("fa", "en"),
        dir = say("rtl", "ltr"),
        failed = say("نشد", "Failed"),
        full = say("دیسک پر است", "Disk is full"),
        nonce = view.nonce,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_sizes() {
        assert_eq!(encode(OsStr::new("a b/س")), "a%20b%2F%D8%B3");
        assert_eq!(
            escape("<a href='x'>&\""),
            "&lt;a href=&#39;x&#39;&gt;&amp;&quot;"
        );
        assert_eq!(size(999, false), "999 bytes");
        assert_eq!(size(1_550_000, false), "1.6 MB");
        assert_eq!(size(1_550_000, true), "۱٫۶ مگابایت");
        assert_eq!(mime(OsStr::new("a.HTML")), UNKNOWN);
        assert_eq!(mime(OsStr::new("a.svg")), UNKNOWN);
        assert_eq!(mime(OsStr::new("A.JPG")), "image/jpeg");
    }
}
