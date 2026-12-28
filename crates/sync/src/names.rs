//! File names that every system accepts.
//!
//! Characters that Windows refuses become `%XX`. The mapping can be undone from
//! the name alone, so a backup stays readable even if its index is lost.

use std::ffi::{OsStr, OsString};

const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_reserved(name: &[u8]) -> bool {
    let stem = name.split(|b| *b == b'.').next().unwrap_or(name);
    let stem = String::from_utf8_lossy(stem)
        .trim_end()
        .to_ascii_uppercase();
    RESERVED.contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

fn push_escaped(out: &mut String, bytes: &[u8]) {
    for b in bytes {
        out.push_str(&format!("%{b:02X}"));
    }
}

pub fn encode(name: &OsStr) -> String {
    encode_variant(name, 0)
}

/// `variant` also escapes that many letters, which gives `README` a second
/// spelling when `Readme` already took the name on a case-insensitive disk.
pub fn encode_variant(name: &OsStr, variant: usize) -> String {
    let raw = name.as_encoded_bytes();
    let mut letters = variant;
    let reserved = is_reserved(raw);
    let mut out = String::with_capacity(raw.len());
    let mut at = 0;
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            let end = at + c.len_utf8();
            let last = end == raw.len();
            let looks_escaped = c == '%'
                && raw.len() >= at + 3
                && raw[at + 1..at + 3].iter().all(u8::is_ascii_hexdigit);
            let refused = c.is_control()
                || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\\' | '/')
                || (last && matches!(c, '.' | ' '))
                || (at == 0 && reserved);
            let extra = c.is_alphabetic() && letters > 0;
            if extra {
                letters -= 1;
            }
            if refused || looks_escaped || extra {
                push_escaped(&mut out, &raw[at..end]);
            } else {
                out.push(c);
            }
            at = end;
        }
        push_escaped(&mut out, chunk.invalid());
        at += chunk.invalid().len();
    }
    out
}

/// Link targets are kept as they are, except bytes that are not valid text.
pub fn escape_text(text: &OsStr) -> String {
    let raw = text.as_encoded_bytes();
    let mut out = String::with_capacity(raw.len());
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '%' {
                out.push_str("%25");
            } else {
                out.push(c);
            }
        }
        push_escaped(&mut out, chunk.invalid());
    }
    out
}

pub fn unescape_text(text: &str) -> Option<OsString> {
    let out = unescape(text);
    (!out.is_empty() && !out.contains(&0)).then(|| from_bytes(out))?
}

/// `None` when the result would not be a single safe path component.
pub fn decode(name: &str) -> Option<OsString> {
    let out = unescape(name);
    let bad = |c: &u8| *c == b'/' || *c == 0 || (cfg!(windows) && *c == b'\\');
    if out.is_empty() || out == b"." || out == b".." || out.iter().any(bad) {
        return None;
    }
    from_bytes(out)
}

fn unescape(name: &str) -> Vec<u8> {
    let b = name.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.iter().all(u8::is_ascii_hexdigit))
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

#[cfg(unix)]
fn from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    Some(std::os::unix::ffi::OsStringExt::from_vec(bytes))
}

#[cfg(not(unix))]
fn from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    String::from_utf8(bytes).ok().map(Into::into)
}

/// Decodes a `/`-separated path from the index into a relative path.
pub fn decode_path(path: &str) -> Option<std::path::PathBuf> {
    path.split('/').map(decode).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_windows_refuses() {
        for (raw, expected) in [
            ("a|b", "a%7Cb"),
            ("end ", "end%20"),
            ("end.", "end%2E"),
            ("con.txt", "%63on.txt"),
            ("console", "console"),
            ("100%", "100%"),
            ("50%25", "50%2525"),
            ("گزارش: نهایی", "گزارش%3A نهایی"),
            ("[02]-work", "[02]-work"),
        ] {
            assert_eq!(encode(OsStr::new(raw)), expected);
            assert_eq!(decode(expected).unwrap(), raw);
        }
    }

    #[test]
    fn hostile_names_are_refused() {
        for name in ["%2E%2E", "%2E", "a%2Fb", "%00", ""] {
            assert!(decode(name).is_none(), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn every_byte_sequence_survives() {
        use std::os::unix::ffi::OsStrExt;
        let alphabet = b"%%%%25AaCOMcon1.. :|\xd8\xa8\xff\xc3\n";
        let mut seed = 7u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for _ in 0..100_000 {
            let len = 1 + next() % 8;
            let raw: Vec<u8> = (0..len)
                .map(|_| alphabet[next() % alphabet.len()])
                .collect();
            if raw == b"." || raw == b".." {
                continue;
            }
            let name = OsStr::from_bytes(&raw);
            for variant in 0..3 {
                let safe = encode_variant(name, variant);
                assert_eq!(decode(&safe).as_deref(), Some(name), "{safe}");
                assert!(!safe.ends_with(['.', ' ']) && !safe.contains([':', '|', '\n']));
            }
        }
    }
}
