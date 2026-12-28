//! Files that only a password can open.
//!
//! Everything is in the age format (<https://age-encryption.org>), so the files
//! can be opened without this program too: `age -d -i key.age file`. Each backup
//! has one key. Its public half lies open and is all a backup needs; the other
//! half is locked with the person's password and is needed only for a restore.

use age::secrecy::{ExposeSecret, SecretString};
use age::{Decryptor, Encryptor, pq, scrypt};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;

use crate::copy::{Copied, mode, mtime_ns, open_regular, set_mode};
use crate::time::from_ns;
use crate::worker::Token;
use crate::{Error, Refusal};

const LOCKED_KEY: &str = "key.age";
const PUBLIC_KEY: &str = "key.pub";
const MAGIC: &[u8] = b"age-encryption.org/";
const SHORTEST: usize = 8;

/// The source of a sealed file. Its hash is left out on purpose: with it, a
/// short secret could be found by trying.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    pub size: u64,
    pub mtime_ns: i64,
}

/// Can only close files.
#[derive(Clone)]
pub(crate) struct Lock(pq::Recipient);

/// Opens them again.
pub struct Key(pq::Identity);

fn refuse<T>(why: Refusal, message: &str) -> Result<T, Error> {
    Err(Error::Refused(why, message.into()))
}

/// Ties a rules file to its key, so nobody can put another one in the backup.
fn fingerprint(public: &str) -> String {
    blake3::hash(public.trim().as_bytes()).to_hex()[..32].to_owned()
}

pub(crate) fn write_whole(state: &Path, name: &str, bytes: &[u8]) -> Result<(), Error> {
    let (part, path) = (state.join("tmp").join(name), state.join(name));
    let write = || {
        let mut file = File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&part, &path)
    };
    write().map_err(Error::io(&path))
}

fn lock_key(key: &pq::Identity, password: &str) -> io::Result<Vec<u8>> {
    let password = SecretString::from(password.to_owned());
    let mut bytes = Vec::new();
    let mut out = Encryptor::with_user_passphrase(password).wrap_output(&mut bytes)?;
    writeln!(out, "# The key of a Pro File backup")?;
    writeln!(out, "{}", key.to_string().expose_secret())?;
    out.finish()?;
    Ok(bytes)
}

/// Gives the backup a key, or checks the password of the one it has. A key is
/// never replaced: files sealed with it would be lost. Returns its fingerprint.
pub(crate) fn make_key(state: &Path, password: &str) -> Result<String, Error> {
    let key = match open_key(state, password) {
        Ok(key) => key,
        Err(Error::Refused(Refusal::NoKey, _)) => {
            if password.chars().count() < SHORTEST {
                return refuse(
                    Refusal::ShortPassword,
                    "the password needs at least 8 characters",
                );
            }
            let locked = lock_key(&pq::Identity::generate(), password).map_err(Error::io(state))?;
            write_whole(state, LOCKED_KEY, &locked)?;
            // Read back from the disk: a key that does not open is worse than none.
            open_key(state, password)?
        }
        Err(error) => return Err(error),
    };
    let public = key.0.to_public().to_string();
    write_whole(state, PUBLIC_KEY, format!("{public}\n").as_bytes())?;
    Ok(fingerprint(&public))
}

pub(crate) fn open_key(state: &Path, password: &str) -> Result<Key, Error> {
    let path = state.join(LOCKED_KEY);
    let locked = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return refuse(Refusal::NoKey, "this backup has no key yet");
        }
        Err(e) => return Err(Error::io(&path)(e)),
    };
    let mut identity = scrypt::Identity::new(SecretString::from(password.to_owned()));
    // The key may come from a much faster computer.
    identity.set_max_work_factor(22);
    let damaged = |e: &dyn std::fmt::Display| {
        let message = format!("{}: {e}", path.display());
        Error::Refused(Refusal::Unknown, message)
    };
    let reader = Decryptor::new(&locked[..])
        .map_err(|e| damaged(&e))?
        .decrypt(std::iter::once(&identity as _));
    let Ok(mut reader) = reader else {
        return refuse(Refusal::WrongPassword, "this is not the right password");
    };
    let mut text = String::new();
    reader.read_to_string(&mut text).map_err(|e| damaged(&e))?;
    let line = text.lines().find(|l| !l.is_empty() && !l.starts_with('#'));
    let key = line.unwrap_or_default().parse().map_err(|e| damaged(&e))?;
    Ok(Key(key))
}

/// The open half, only if it is the one the rules file names.
pub(crate) fn open_lock(state: &Path, expected: Option<&str>) -> Result<Lock, Error> {
    let public = fs::read_to_string(state.join(PUBLIC_KEY)).unwrap_or_default();
    match public.trim().parse() {
        Ok(lock) if expected == Some(&fingerprint(&public)) => Ok(Lock(lock)),
        _ => refuse(
            Refusal::NoKey,
            "the rules want some files encrypted, but the key of this backup is missing or not the one they name. Set a password first",
        ),
    }
}

struct Hashing {
    file: File,
    hasher: blake3::Hasher,
    size: u64,
}

impl Write for Hashing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.file.write(bytes)?;
        self.hasher.update(&bytes[..n]);
        self.size += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn pump(from: &mut dyn Read, to: &mut dyn Write, token: &Token) -> io::Result<u64> {
    let mut buffer = vec![0; 256 << 10];
    let mut size = 0;
    loop {
        let n = from.read(&mut buffer)?;
        if n == 0 {
            return Ok(size);
        }
        if token.is_abandoned() {
            return Err(io::Error::other("given up"));
        }
        to.write_all(&buffer[..n])?;
        size += n as u64;
        token.copied(n as u64);
        token.tick();
    }
}

fn new_file(tmp: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(tmp)
}

fn clean_up<T>(result: io::Result<T>, tmp: &Path, token: &Token) -> io::Result<T> {
    match result {
        Ok(done) if !token.is_abandoned() => Ok(done),
        // That file is not ours to remove.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        other => {
            let _ = fs::remove_file(tmp);
            other.and(Err(io::Error::other("given up")))
        }
    }
}

/// Encrypts into `tmp`. The open text never touches the destination.
pub(crate) fn seal_to_temp(
    source: &Path,
    tmp: &Path,
    lock: &Lock,
    token: &Token,
) -> io::Result<(Copied, Sealed)> {
    let seal = || {
        let mut input = open_regular(source)?;
        let before = input.metadata()?;
        let out = Hashing {
            file: new_file(tmp)?,
            hasher: blake3::Hasher::new(),
            size: 0,
        };
        let recipient = std::iter::once(&lock.0 as &dyn age::Recipient);
        let mut out = Encryptor::with_recipients(recipient)
            .map_err(io::Error::other)?
            .wrap_output(out)?;
        let size = pump(&mut input, &mut out, token)?;
        let out = out.finish()?;
        let after = input.metadata()?;
        let time = mtime_ns(&after);
        if size != after.len() || time != mtime_ns(&before) {
            return Err(io::Error::new(
                ErrorKind::ResourceBusy,
                "kept changing while it was being copied",
            ));
        }
        out.file.set_modified(from_ns(time))?;
        out.file.sync_all()?;
        set_mode(tmp, mode(&after));
        let stored = Copied {
            size: out.size,
            hash: out.hasher.finalize().to_hex().to_string(),
        };
        let sealed = Sealed {
            size,
            mtime_ns: time,
        };
        Ok((stored, sealed))
    };
    clean_up(seal(), tmp, token)
}

pub(crate) fn unseal(
    source: &Path,
    tmp: &Path,
    key: &Key,
    time: i64,
    token: &Token,
) -> io::Result<()> {
    let unseal = || {
        let input = io::BufReader::new(open_regular(source)?);
        let mut reader = Decryptor::new_buffered(input)
            .and_then(|d| d.decrypt(std::iter::once(&key.0 as _)))
            .map_err(io::Error::other)?;
        let mut out = new_file(tmp)?;
        // Every piece is checked while it is opened, so damage ends in an error.
        pump(&mut reader, &mut out, token)?;
        out.set_modified(from_ns(time))?;
        out.sync_all()
    };
    clean_up(unseal(), tmp, token)
}

pub(crate) fn is_sealed(path: &Path) -> io::Result<bool> {
    let mut start = Vec::new();
    open_regular(path)?
        .take(MAGIC.len() as u64)
        .read_to_end(&mut start)?;
    Ok(start == MAGIC)
}
