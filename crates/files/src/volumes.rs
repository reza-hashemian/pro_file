//! The data of containers: what volumes there are, and keeping copies of them.
//!
//! A volume belongs to Docker's service, so its files cannot be read directly. A
//! container that is never started lends its hands: Docker itself copies out of it
//! and into it, with owners and rights.

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::docker::{
    ask_docker, bytes, check, collect, docker, failure, run_for, spawn, stop, text,
};
use crate::error::{At, Code, Failure, Result};
use crate::{free_name, token_of};

const PLACE: &str = "/pro-file-volume";
/// Stopping a database properly may take a while.
const SLOW: Duration = Duration::from_secs(180);
/// Measuring every volume of a computer takes long.
const MEASURE: Duration = Duration::from_secs(600);

/// Which containers use which volume: `name`, whether it runs.
fn users() -> Result<BTreeMap<String, Vec<(String, bool)>>> {
    let format = "{{.Names}}\t{{.State}}\t{{.Mounts}}";
    let rows = ask_docker(&["ps", "-a", "--no-trunc", "--format", format])?;
    let mut all: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for row in rows.lines() {
        let mut parts = row.splitn(3, '\t');
        let mut next = || parts.next().unwrap_or_default();
        let (name, state, mounts) = (next(), next(), next());
        for volume in mounts
            .split(',')
            .filter(|m| !m.is_empty() && !m.starts_with('/'))
        {
            let on = matches!(state, "running" | "restarting" | "paused");
            let entry = all.entry(volume.to_owned()).or_default();
            entry.push((name.to_owned(), on));
        }
    }
    Ok(all)
}

/// The volumes with these names, or without names all of them.
pub(crate) fn list(names: &[String]) -> Result<Value> {
    let known = ask_docker(&["volume", "ls", "-q"])?;
    let known = known
        .lines()
        .filter(|n| names.is_empty() || names.iter().any(|w| w == n));
    let known: Vec<&str> = known.collect();
    let mut raw = Vec::new();
    for some in known.chunks(200) {
        let command: Vec<&str> = ["volume", "inspect"]
            .into_iter()
            .chain(some.iter().copied())
            .collect();
        // One that has just been removed spoils only the look, not the page.
        let out = ask_docker(&command)?;
        raw.extend(serde_json::from_str::<Vec<Value>>(&out).unwrap_or_default());
    }
    let users = users()?;
    let mut all: Vec<Value> = raw
        .iter()
        .map(|volume| {
            let label = |name: &str| volume["Labels"][name].as_str();
            let used = users.get(text(&volume["Name"])).into_iter().flatten();
            json!({
                "name": volume["Name"],
                "project": label("com.docker.compose.project"),
                "short": label("com.docker.compose.volume"),
                "unnamed": label("com.docker.volume.anonymous").is_some(),
                "driver": volume["Driver"],
                "used": used.map(|(name, on)| json!({ "name": name, "on": on })).collect::<Vec<_>>(),
            })
        })
        .collect();
    all.sort_by_key(|v| (v["unnamed"] == true, text(&v["name"]).to_owned()));
    Ok(all.into())
}

/// Docker measures all of them or none.
pub(crate) fn sizes() -> Result<Value> {
    let mut command = docker(None);
    command.args(["system", "df", "-v", "--format", "{{json .Volumes}}"]);
    let (out, _) = run_for(command, MEASURE)?;
    let rows: Vec<Value> = serde_json::from_str(&out).unwrap_or_default();
    let rows = rows.iter().map(|row| {
        let size = text(&row["Size"]);
        let size = size
            .starts_with(|c: char| c.is_ascii_digit())
            .then(|| bytes(size));
        (text(&row["Name"]).to_owned(), json!(size))
    });
    Ok(Value::Object(rows.collect()))
}

/// The size of a folder in a running container: quick for most volumes.
pub(crate) fn size_in(id: &str, folder: &str) -> Result<Value> {
    if !folder.starts_with('/') {
        return Err(Failure::new(
            Code::BadRequest,
            Path::new(folder),
            "not a folder",
        ));
    }
    let out = ask_docker(&["exec", check(id)?, "du", "-sk", folder])?;
    let blocks: Option<u64> = out.split_whitespace().next().and_then(|n| n.parse().ok());
    Ok(json!(blocks.map(|n| n * 1024)))
}

/// Networks by name, with their addresses.
pub(crate) fn networks(names: &[String]) -> Result<Value> {
    if names.is_empty() {
        return Ok(json!([]));
    }
    let mut command = vec!["network", "inspect"];
    for name in names {
        command.push(check(name)?);
    }
    let out = ask_docker(&command)?;
    let raw: Vec<Value> = serde_json::from_str(&out).unwrap_or_default();
    let all = raw.iter().map(|network| {
        let first = &network["IPAM"]["Config"][0];
        json!({
            "name": network["Name"],
            "short": network["Labels"]["com.docker.compose.network"],
            "driver": network["Driver"],
            "subnet": first["Subnet"],
            "gateway": first["Gateway"],
            "internal": network["Internal"],
        })
    });
    Ok(all.collect())
}

pub(crate) fn remove(name: &str) -> Result<Value> {
    ask_docker(&["volume", "rm", check(name)?])?;
    Ok(Value::Null)
}

/// A container that holds the volume and is never started.
struct Helper(String);

impl Helper {
    fn new(volume: &str, image: &str, writes: bool) -> Result<Self> {
        let mount = format!("{volume}:{PLACE}{}", if writes { "" } else { ":ro" });
        let id = ask_docker(&[
            "create",
            "--pull",
            "never",
            "--network",
            "none",
            "--label",
            "pro-file=helper",
            "-v",
            &mount,
            image,
            "true",
        ])?;
        Ok(Self(id.trim().to_owned()))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // With `-v`, or volumes that its image asks for would stay behind.
        let _ = ask_docker(&["rm", "-f", "-v", &self.0]);
    }
}

/// Containers that rest while their data is copied. They start again whatever happens.
struct Resting(Vec<String>);

impl Resting {
    fn new(volume: &str) -> Result<Self> {
        let mut resting = Self(Vec::new());
        let users = users()?.remove(volume).unwrap_or_default();
        for (name, _) in users.into_iter().filter(|(_, on)| *on) {
            let mut command = docker(None);
            command.args(["stop", &name]);
            // Counted before it stops, so that a half stopped one starts too.
            resting.0.push(name);
            run_for(command, SLOW)?;
        }
        Ok(resting)
    }

    fn wake(&mut self) -> Result<()> {
        let mut result = Ok(());
        // The last one stopped may be what the others need.
        while let Some(name) = self.0.pop() {
            let mut command = docker(None);
            command.args(["start", &name]);
            if let Err(e) = run_for(command, SLOW) {
                result = Err(e);
            }
        }
        result
    }
}

impl Drop for Resting {
    fn drop(&mut self) {
        let _ = self.wake();
    }
}

/// Images that are here already: first those that work with this volume.
fn images(volume: &str) -> Result<Vec<String>> {
    let filter = format!("volume={volume}");
    let own = ask_docker(&[
        "ps",
        "-a",
        "--no-trunc",
        "--filter",
        &filter,
        "--format",
        "{{.ID}}",
    ])?;
    let mut all = Vec::new();
    for id in own.lines().take(4) {
        all.push(
            ask_docker(&["container", "inspect", "--format", "{{.Image}}", id])?
                .trim()
                .to_owned(),
        );
    }
    all.extend(
        ask_docker(&["images", "-q", "--no-trunc"])?
            .lines()
            .take(12)
            .map(str::to_owned),
    );
    let mut seen = std::collections::HashSet::new();
    all.retain(|image| seen.insert(image.clone()));
    match all.is_empty() {
        true => Err(Failure::new(
            Code::DockerFailed,
            Path::new(volume),
            "there is no image on this computer",
        )),
        false => Ok(all),
    }
}

/// Says how far a copy is, a few times a second, and ends it when that is wished.
pub(crate) struct Progress<'a> {
    pub(crate) cancelled: &'a AtomicBool,
    pub(crate) tell: &'a dyn Fn(&str, u64),
}

struct Counted<'a, R> {
    inner: R,
    progress: &'a Progress<'a>,
    stage: &'static str,
    done: u64,
    told: Instant,
    may_stop: bool,
}

impl<'a, R> Counted<'a, R> {
    fn new(inner: R, progress: &'a Progress<'a>, stage: &'static str, may_stop: bool) -> Self {
        (progress.tell)(stage, 0);
        Self {
            inner,
            progress,
            stage,
            done: 0,
            told: Instant::now(),
            may_stop,
        }
    }
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        if self.may_stop && self.progress.cancelled.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let read = self.inner.read(into)?;
        self.done += read as u64;
        if self.told.elapsed() > Duration::from_millis(250) {
            self.told = Instant::now();
            (self.progress.tell)(self.stage, self.done);
        }
        Ok(read)
    }
}

fn cancelled(progress: &Progress, at: &Path, error: Failure) -> Failure {
    match progress.cancelled.load(Ordering::Relaxed) {
        true => Failure::new(Code::Cancelled, at, ""),
        false => error,
    }
}

/// Writes the volume into a new file. It gets its name only once it is whole.
fn copy_out(
    volume: &str,
    image: &str,
    to: &Path,
    stage: &'static str,
    progress: &Progress,
) -> Result<PathBuf> {
    let helper = Helper::new(volume, image, false)?;
    let mut part = to.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let file = File::create_new(&part).at(&part)?;
    let written = (|| {
        let mut command = docker(None);
        command.args(["cp", &format!("{}:{PLACE}/.", helper.0), "-"]);
        let mut child = spawn(&mut command)?;
        let said = collect(child.stderr.take().expect("piped"));
        let from = child.stdout.take().expect("piped");
        let mut from = Counted::new(from, progress, stage, true);
        // Quick instead of small: this may be a slow computer and a large database.
        let mut to = GzEncoder::new(BufWriter::new(file), Compression::fast());
        let copied = std::io::copy(&mut from, &mut to).at(&part);
        if copied.is_err() {
            stop(&mut child, false);
        }
        let status = child.wait().at(&part)?;
        copied?;
        if !status.success() {
            return Err(failure(&part, &said.join().unwrap_or_default()));
        }
        let mut file = to.finish().at(&part)?;
        file.flush().at(&part)?;
        file.get_ref().sync_all().at(&part)?;
        let to = free_name(to_path(&part).as_path());
        crate::ops::rename_new(&part, &to).at(&to)?;
        Ok(to)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.map_err(|e| cancelled(progress, to, e))
}

fn to_path(part: &Path) -> PathBuf {
    part.with_extension("")
}

/// A name with the time in it, as `shop_data-2026-12-29-1046.tar.gz`.
fn name_for(volume: &str, middle: &str, stamp: &str) -> String {
    format!("{volume}{middle}-{stamp}.tar.gz")
}

pub(crate) fn save(
    volume: &str,
    to: &Path,
    stamp: &str,
    rest: bool,
    progress: &Progress,
) -> Result<Value> {
    let (volume, stamp) = (check(volume)?, check(stamp)?);
    exists(volume)?;
    let image = images(volume)?.remove(0);
    let mut resting = match rest {
        true => Resting::new(volume)?,
        false => Resting(Vec::new()),
    };
    let file = copy_out(
        volume,
        &image,
        &to.join(name_for(volume, "", stamp)),
        "save",
        progress,
    )?;
    // The copy is good, but the person has to know when something stayed off.
    let asleep = resting.wake().err();
    let size = file.metadata().at(&file)?.len();
    Ok(json!({ "path": token_of(&file), "size": size, "asleep": asleep }))
}

fn exists(volume: &str) -> Result<()> {
    ask_docker(&["volume", "inspect", "--format", "{{.Name}}", volume]).map(drop)
}

/// Opens a `.tar.gz` or a plain `.tar`.
fn open(file: &Path) -> Result<Box<dyn Read>> {
    let mut start = [0; 2];
    let mut from = File::open(file).at(file)?;
    let packed = from.read_exact(&mut start).is_ok() && start == [0x1f, 0x8b];
    let from = BufReader::new(File::open(file).at(file)?);
    Ok(match packed {
        true => Box::new(GzDecoder::new(from)),
        false => Box::new(from),
    })
}

/// Reads all of it before anything is touched: a damaged copy must not replace good data.
fn examine(file: &Path, progress: &Progress) -> Result<()> {
    let bad = |why: &str| Failure::new(Code::BadBackup, file, why);
    let mut from = Counted::new(open(file)?, progress, "check", true);
    let mut head = [0; 512];
    from.read_exact(&mut head)
        .map_err(|_| cancelled(progress, file, bad("not a tar file")))?;
    if &head[257..262] != b"ustar" {
        return Err(bad("not a tar file"));
    }
    let mut last = [0u8; 1024];
    let mut buffer = vec![0; 128 * 1024];
    let mut size = 512u64;
    loop {
        let read = from
            .read(&mut buffer)
            .map_err(|e| cancelled(progress, file, bad(&e.to_string())))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        let keep = read.min(1024);
        last.copy_within(keep.., 0);
        last[1024 - keep..].copy_from_slice(&buffer[read - keep..read]);
    }
    // Every whole tar ends with two empty blocks.
    if !size.is_multiple_of(512) || size < 1536 || last.iter().any(|b| *b != 0) {
        return Err(bad("the file is not complete"));
    }
    Ok(())
}

/// Empties a volume with the shell of an image that has one.
fn empty(volume: &str, images: &[String]) -> Result<()> {
    let mount = format!("{volume}:{PLACE}");
    let script = format!("cd {PLACE} && rm -rf ./..?* ./.[!.]* ./* && [ -z \"$(ls -A)\" ]");
    let mut last = None;
    for image in images {
        let mut command = docker(None);
        command.args([
            "run",
            "--rm",
            "--pull",
            "never",
            "--network",
            "none",
            "--user",
            "0",
            "--label",
            "pro-file=helper",
            "-v",
            &mount,
            "--entrypoint",
            "sh",
            image,
            "-c",
            &script,
        ]);
        match run_for(command, SLOW) {
            Ok(_) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| Failure::new(Code::DockerFailed, Path::new(volume), "no image")))
}

fn copy_in(
    volume: &str,
    image: &str,
    file: &Path,
    stage: &'static str,
    progress: &Progress,
) -> Result<()> {
    let helper = Helper::new(volume, image, true)?;
    let mut command = docker(None);
    command.args(["cp", "-", &format!("{}:{PLACE}", helper.0)]);
    command.stdin(Stdio::piped()).stdout(Stdio::null());
    let mut child = spawn(&mut command)?;
    let said = collect(child.stderr.take().expect("piped"));
    let mut to = child.stdin.take().expect("piped");
    // Half of the data would be worse than a wait, so this is not cut short.
    let copied = std::io::copy(
        &mut Counted::new(open(file)?, progress, stage, false),
        &mut to,
    );
    drop(to);
    let status = child.wait().at(file)?;
    if !status.success() {
        return Err(failure(file, &said.join().unwrap_or_default()));
    }
    copied.at(file).map(drop)
}

/// Replaces what is in the volume. What was there is kept in a file beside the copy,
/// and goes back when something fails.
pub(crate) fn put_back(
    volume: &str,
    file: &Path,
    stamp: &str,
    progress: &Progress,
) -> Result<Value> {
    let (volume, stamp) = (check(volume)?, check(stamp)?);
    exists(volume)?;
    examine(file, progress)?;
    let images = images(volume)?;
    let mut resting = Resting::new(volume)?;
    let beside = file.parent().unwrap_or(Path::new("."));
    let before = beside.join(name_for(volume, "-before", stamp));
    let before = copy_out(volume, &images[0], &before, "keep", progress)?;
    if progress.cancelled.load(Ordering::Relaxed) {
        return Err(Failure::new(Code::Cancelled, file, ""));
    }
    let done =
        empty(volume, &images).and_then(|()| copy_in(volume, &images[0], file, "back", progress));
    if let Err(error) = done {
        let _ = empty(volume, &images);
        copy_in(volume, &images[0], &before, "undo", progress).map_err(|_| {
            let kept = format!("{}\n{}", error.detail, before.display());
            Failure::new(Code::VolumeBroken, &before, kept)
        })?;
        return Err(error);
    }
    let asleep = resting.wake().err();
    Ok(json!({ "path": token_of(&before), "asleep": asleep }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet(cancelled: &AtomicBool) -> Progress<'_> {
        Progress {
            cancelled,
            tell: &|_, _| {},
        }
    }

    /// One small file, as tar writes it.
    fn tar() -> Vec<u8> {
        let mut head = [0u8; 512];
        head[..3].copy_from_slice(b"./a");
        head[257..262].copy_from_slice(b"ustar");
        let mut all = head.to_vec();
        all.extend([b'x'; 512]);
        all.extend([0; 1024]);
        all
    }

    #[test]
    fn a_damaged_copy_is_noticed_before_anything_is_touched() {
        let dir = tempfile::tempdir().unwrap();
        let off = AtomicBool::new(false);
        let look = |bytes: &[u8]| {
            let file = dir.path().join("x");
            std::fs::write(&file, bytes).unwrap();
            examine(&file, &quiet(&off)).map_err(|e| e.code)
        };
        let pack = |bytes: &[u8]| {
            let mut to = GzEncoder::new(Vec::new(), Compression::fast());
            to.write_all(bytes).unwrap();
            to.finish().unwrap()
        };
        let packed = pack(&tar());
        assert_eq!(look(&tar()), Ok(()));
        assert_eq!(look(&packed), Ok(()));
        let bad = Err(Code::BadBackup);
        assert_eq!(look(&packed[..packed.len() - 9]), bad);
        assert_eq!(look(&tar()[..1024]), bad);
        assert_eq!(look(&pack(&tar()[..1536])), bad);
        assert_eq!(look(b"hello"), bad);
        assert_eq!(look(&[b'x'; 4096]), bad);
        assert_eq!(look(b""), bad);
        off.store(true, Ordering::Relaxed);
        assert_eq!(look(&tar()), Err(Code::Cancelled), "the first read ends it");
    }

    #[test]
    fn names_of_copies() {
        assert_eq!(
            name_for("shop_data", "", "2026-12-29-1046"),
            "shop_data-2026-12-29-1046.tar.gz"
        );
        let part = Path::new("/a/shop.db-1.tar.gz.part");
        assert_eq!(to_path(part), Path::new("/a/shop.db-1.tar.gz"));
    }
}
