//! Docker Compose, through Docker's own program: it knows the person's settings,
//! contexts and rights. Nothing here starts by itself except looks.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::api::App;
use crate::error::{Code, Failure, Result};
use crate::volumes::{self, Progress};
use crate::{path_of, places, token_of};

const LOOK: Duration = Duration::from_secs(25);
/// Folders below the one on screen that are looked into.
const DEPTH: usize = 3;
const MOST_FOLDERS: usize = 1500;
const SKIPPED: [&str; 8] = [
    "node_modules",
    "vendor",
    "target",
    "venv",
    "dist",
    "build",
    "site-packages",
    "__pycache__",
];
/// The names Compose looks for by itself, in its own order.
const DEFAULTS: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];
/// A window never needs more of a flood of lines than this at once.
const MOST_LINES: usize = 1500;
const LONGEST_LINE: usize = 4000;
const PROJECT: &str = "com.docker.compose.project";

/// What is running for the window: logs that are followed, builds.
#[derive(Default)]
pub(crate) struct Runs {
    next: AtomicU64,
    all: Mutex<HashMap<u64, Run>>,
}

enum Run {
    Program {
        child: Child,
        /// Only watches, so it may be stopped at any time.
        look: bool,
    },
    /// A copy of a volume, which tidies up after itself.
    Copy(Arc<AtomicBool>),
}

#[derive(Serialize, Debug, PartialEq)]
struct File {
    path: String,
    name: String,
    /// Compose takes this one when nobody names a file.
    default: bool,
}

#[derive(Serialize, Debug)]
struct Folder {
    path: String,
    name: String,
    files: Vec<File>,
}

/// One or more Compose files that belong together.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Stack {
    files: Vec<String>,
    /// A name that was given by hand when it was started.
    project: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Ask {
    path: String,
    stack: Stack,
    act: String,
    services: Vec<String>,
    id: String,
    ids: Vec<String>,
    run: u64,
    tail: u32,
    times: bool,
    command: String,
    port: u16,
    volume: String,
    file: String,
    folder: String,
    stamp: String,
    rest: bool,
}

fn is_compose(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let stem = name.strip_suffix(".yml").or(name.strip_suffix(".yaml"));
    stem.is_some_and(|stem| {
        stem.split(['.', '-', '_']).any(|part| part == "compose") && !stem.ends_with("override")
    })
}

/// The Compose files of one folder, the usual one first.
fn files_in(dir: &Path) -> Option<Folder> {
    let entries = std::fs::read_dir(dir).ok()?.flatten();
    let mut names: Vec<_> = entries
        .filter(|e| e.file_name().to_str().is_some_and(is_compose) && e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    if names.is_empty() {
        return None;
    }
    let rank = |name: &str| DEFAULTS.iter().position(|d| *d == name);
    names.sort_by_key(|name| (rank(name).unwrap_or(DEFAULTS.len()), name.clone()));
    let first = names[0].clone();
    let files = names.into_iter().map(|name| File {
        path: token_of(&dir.join(&name)),
        default: name == first && rank(&name).is_some(),
        name,
    });
    Some(Folder {
        path: token_of(dir),
        name: dir
            .file_name()
            .unwrap_or(dir.as_os_str())
            .to_string_lossy()
            .into_owned(),
        files: files.collect(),
    })
}

/// The folder itself, or the nearest above it that has Compose files.
fn nearest(dir: &Path) -> Option<Folder> {
    let home = dirs::home_dir();
    // What lies in the home folder, or above it, does not belong to all below it.
    let above = dir.ancestors().skip(1).take(8);
    let above = above.take_while(|at| {
        let holds_home = home.as_ref().is_some_and(|home| home.starts_with(at));
        !holds_home && at.parent().is_some()
    });
    files_in(dir).or_else(|| above.into_iter().find_map(files_in))
}

/// The folder on screen and those below it.
fn below(dir: &Path) -> Vec<Folder> {
    let (mut found, mut level, mut seen) = (Vec::new(), vec![dir.to_owned()], 0);
    for depth in 0..=DEPTH {
        let mut next = Vec::new();
        for dir in level {
            seen += 1;
            if seen > MOST_FOLDERS {
                return found;
            }
            found.extend(files_in(&dir));
            if depth == DEPTH {
                continue;
            }
            let entries = std::fs::read_dir(&dir).into_iter().flatten().flatten();
            let mut inside: Vec<PathBuf> = entries
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter(|e| {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    !name.starts_with('.') && !SKIPPED.contains(&name.as_ref())
                })
                .map(|e| e.path())
                .collect();
            inside.sort();
            next.extend(inside);
        }
        level = next;
    }
    found
}

/// Docker's own words, sorted into what the person can do about it.
pub(crate) fn failure(at: &Path, said: &str) -> Failure {
    let has = |part: &str| said.contains(part);
    let code = if has("permission denied") && has("docker") && has("sock") {
        Code::DockerDenied
    } else if has("Cannot connect to the Docker daemon")
        || has("failed to connect to the docker API")
        || has("error during connect")
    {
        Code::DockerOff
    } else if has("'compose' is not a docker command") || has("unknown docker command: \"compose") {
        Code::NoCompose
    } else {
        Code::DockerFailed
    };
    Failure::new(code, at, said.trim())
}

pub(crate) fn docker(dir: Option<&Path>) -> Command {
    let mut command = Command::new("docker");
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command
        .env("DOCKER_CLI_HINTS", "false")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    // Compose runs as a program below `docker`; both have to be stopped together.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}

pub(crate) fn spawn(command: &mut Command) -> Result<Child> {
    let dir = command
        .get_current_dir()
        .unwrap_or(Path::new(""))
        .to_owned();
    command.spawn().map_err(|e| match e.kind() {
        // A folder that is gone gives the same error as a missing program.
        std::io::ErrorKind::NotFound if dir.as_os_str().is_empty() || dir.is_dir() => {
            Failure::new(Code::NoDocker, Path::new(""), e)
        }
        _ => Failure::io(&dir, &e),
    })
}

pub(crate) fn stop(child: &mut Child, gently: bool) {
    #[cfg(unix)]
    if gently {
        let group = libc::pid_t::try_from(child.id()).unwrap_or(0);
        if group > 1 {
            // SAFETY: only sends a signal, to the group this program made.
            unsafe { libc::killpg(group, libc::SIGINT) };
            return;
        }
    }
    #[cfg(unix)]
    if let Ok(group @ 2..) = libc::pid_t::try_from(child.id()) {
        // SAFETY: as above.
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
    let _ = gently;
    let _ = child.kill();
}

/// Runs a short command. Gives what it printed, and what it complained about.
fn run(command: Command) -> Result<(String, String)> {
    run_for(command, LOOK)
}

/// Reads what a program says in a thread of its own, so that neither waits.
pub(crate) fn collect(mut from: impl Read + Send + 'static) -> JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = from.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

pub(crate) fn run_for(mut command: Command, limit: Duration) -> Result<(String, String)> {
    let dir = command
        .get_current_dir()
        .unwrap_or(Path::new(""))
        .to_owned();
    let mut child = spawn(&mut command)?;
    let out = collect(child.stdout.take().expect("piped"));
    let err = collect(child.stderr.take().expect("piped"));
    let end = Instant::now() + limit;
    let status = loop {
        match child.try_wait().map_err(|e| Failure::io(&dir, &e))? {
            Some(status) => break status,
            None if Instant::now() > end => {
                stop(&mut child, false);
                let _ = child.wait();
                return Err(Failure::new(Code::DockerOff, &dir, "no answer in time"));
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    if status.success() {
        return Ok((out, err));
    }
    Err(failure(
        &dir,
        if err.trim().is_empty() { &out } else { &err },
    ))
}

pub(crate) fn ask_docker(arguments: &[&str]) -> Result<String> {
    let mut command = docker(None);
    command.args(arguments);
    Ok(run(command)?.0)
}

/// Names and ids come from the window, and must never be taken for options.
pub(crate) fn check(name: &str) -> Result<&str> {
    let mut chars = name.chars();
    let good = chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    match good {
        true => Ok(name),
        false => Err(Failure::new(
            Code::BadRequest,
            Path::new(name),
            "not a name",
        )),
    }
}

impl Stack {
    fn paths(&self) -> Result<Vec<PathBuf>> {
        self.files.iter().map(|f| path_of(f)).collect()
    }

    /// `docker compose` for these files, in their folder.
    fn compose(&self, options: &[&str]) -> Result<Command> {
        let files = self.paths()?;
        let first = files.first().and_then(|f| f.parent());
        let dir = first.ok_or_else(|| Failure::new(Code::BadRequest, Path::new(""), "no file"))?;
        let mut command = docker(Some(dir));
        command.args(["compose", "--ansi", "never"]).args(options);
        // Compose adds an override file and `.env` settings only by itself.
        let usual = files_in(dir).and_then(|f| f.files.into_iter().find(|f| f.default));
        if files.len() > 1 || usual.is_none_or(|usual| usual.path != self.files[0]) {
            for file in &files {
                command.arg("-f").arg(file);
            }
        }
        if let Some(project) = &self.project {
            command.args(["-p", check(project)?]);
        }
        Ok(command)
    }
}

/// `time="…" level=warning msg="The \"X\" variable is not set."`
fn warnings(said: &str) -> Vec<String> {
    let said = said.lines().filter(|l| l.contains("level=warning"));
    let mut all: Vec<String> = said
        .filter_map(|line| line.split_once("msg=\"")?.1.strip_suffix('"'))
        .map(|text| text.replace("\\\"", "\""))
        // About the first line of nearly every older file, and of no consequence.
        .filter(|text| !text.contains("`version` is obsolete"))
        .collect();
    all.sort();
    all.dedup();
    all.truncate(20);
    all
}

/// What the files describe, without the values of secrets.
fn services(config: &Value) -> Vec<Value> {
    let services = config["services"].as_object().into_iter().flatten();
    let services = services.map(|(name, service)| {
        json!({
            "name": name,
            "image": service["image"],
            "build": service["build"].is_object(),
            "profiles": service["profiles"],
            "needs": service["depends_on"].as_object().map(|all| all.keys().collect::<Vec<_>>()),
        })
    });
    services.collect()
}

pub(crate) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// Times without the parts of a second, which not every browser can read.
fn time(value: &Value) -> Option<String> {
    let text = text(value);
    (text.len() >= 19 && !text.starts_with("0001")).then(|| format!("{}Z", &text[..19]))
}

fn container(raw: &Value) -> Value {
    let (state, config) = (&raw["State"], &raw["Config"]);
    let label = |name: &str| config["Labels"][name].as_str();
    let command = |value: &Value| {
        let words = value.as_array().into_iter().flatten();
        words
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut ports = Vec::new();
    for (inside, hosts) in raw["NetworkSettings"]["Ports"]
        .as_object()
        .into_iter()
        .flatten()
    {
        let (inside, kind) = inside.split_once('/').unwrap_or((inside, "tcp"));
        let hosts = hosts.as_array().into_iter().flatten();
        // Once for IPv4 and once for IPv6. `open` ones can be reached from other computers.
        let mut found: BTreeMap<u16, bool> = BTreeMap::new();
        for host in hosts {
            let address = text(&host["HostIp"]);
            let open = !address.starts_with("127.") && address != "::1";
            if let Ok(port) = text(&host["HostPort"]).parse() {
                *found.entry(port).or_default() |= open;
            }
        }
        let inside: u16 = inside.parse().unwrap_or(0);
        if found.is_empty() {
            ports.push(json!({ "inside": inside, "kind": kind }));
        }
        for (host, open) in found {
            ports.push(json!({ "inside": inside, "kind": kind, "host": host, "open": open }));
        }
    }
    let mounts = raw["Mounts"].as_array().into_iter().flatten().map(|mount| {
        let source = text(&mount["Source"]);
        let folder = text(&mount["Type"]) == "bind" && Path::new(source).exists();
        json!({
            "kind": mount["Type"],
            "name": mount["Name"],
            "from": source,
            "to": mount["Destination"],
            "writes": mount["RW"],
            "path": folder.then(|| token_of(Path::new(source))),
        })
    });
    let networks = raw["NetworkSettings"]["Networks"].as_object();
    let networks = networks
        .into_iter()
        .flatten()
        .map(|(name, network)| json!({ "name": name, "ip": network["IPAddress"] }));
    let running = state["Running"] == true;
    let one_off = label("com.docker.compose.oneoff") == Some("True");
    json!({
        "id": raw["Id"],
        "name": text(&raw["Name"]).trim_start_matches('/'),
        "service": label("com.docker.compose.service").filter(|_| !one_off),
        "files": label("com.docker.compose.project.config_files"),
        "state": state["Status"],
        "health": state["Health"]["Status"],
        "exit": state["ExitCode"],
        "memory_ran_out": state["OOMKilled"],
        "error": state["Error"],
        "since": time(&state[if running { "StartedAt" } else { "FinishedAt" }]),
        "restarts": raw["RestartCount"],
        "image": config["Image"],
        "command": format!("{} {}", command(&config["Entrypoint"]), command(&config["Cmd"])).trim(),
        "ports": ports,
        "mounts": mounts.collect::<Vec<_>>(),
        "networks": networks.collect::<Vec<_>>(),
    })
}

fn inspect(ids: &[&str]) -> Result<Vec<Value>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut command = docker(None);
    command.args(["container", "inspect"]).args(ids);
    // One that has just been removed makes it fail, but the others are still printed.
    let mut child = spawn(&mut command)?;
    let mut out = String::new();
    let err = child.stderr.take().expect("piped");
    let err = collect(err);
    let read = child.stdout.take().expect("piped").read_to_string(&mut out);
    let _ = child.wait();
    let err = err.join().unwrap_or_default();
    match serde_json::from_str::<Vec<Value>>(&out) {
        Ok(all) if read.is_ok() => Ok(all),
        _ => Err(failure(Path::new(""), &err)),
    }
}

/// The containers of a project, or without a name those of no project.
fn containers(project: Option<&str>) -> Result<Vec<Value>> {
    let format = format!("{{{{.ID}}}}\t{{{{.Label \"{PROJECT}\"}}}}");
    let mut command = vec!["ps", "-a", "--no-trunc", "--format", &format];
    let filter = project.map(|name| format!("label={PROJECT}={name}"));
    if let Some(filter) = &filter {
        command.extend(["--filter", filter]);
    }
    let rows = ask_docker(&command)?;
    let rows = rows.lines().filter_map(|row| row.split_once('\t'));
    let ids: Vec<&str> = rows
        .filter(|(_, of)| project.is_some() || of.is_empty())
        .map(|(id, _)| id)
        .collect();
    let mut all: Vec<Value> = inspect(&ids)?.iter().map(container).collect();
    all.sort_by_key(|c| text(&c["name"]).to_owned());
    Ok(all)
}

/// Every project Docker knows on this computer.
fn projects() -> Result<Value> {
    let label = |name: &str| format!("{{{{.Label \"{PROJECT}{name}\"}}}}");
    let format = [
        "{{.State}}".to_owned(),
        label(""),
        label(".working_dir"),
        label(".config_files"),
    ]
    .join("\t");
    let rows = ask_docker(&["ps", "-a", "--format", &format])?;
    let mut all: BTreeMap<&str, (Value, usize, usize)> = BTreeMap::new();
    let (mut loose, mut loose_on) = (0, 0);
    for row in rows.lines() {
        let mut parts = row.split('\t');
        let mut next = || parts.next().unwrap_or_default();
        let (state, name, dir, files) = (next(), next(), next(), next());
        let on = usize::from(state == "running");
        if name.is_empty() {
            loose += 1;
            loose_on += on;
            continue;
        }
        let entry = all.entry(name).or_insert_with(|| {
            let files: Vec<&Path> = files.split(',').map(Path::new).collect();
            let there = !files.is_empty() && files.iter().all(|f| f.is_absolute() && f.is_file());
            let project = json!({
                "name": name,
                "path": token_of(Path::new(dir)),
                "files": files.iter().map(|f| token_of(f)).collect::<Vec<_>>(),
                "there": there,
            });
            (project, 0, 0)
        });
        entry.1 += on;
        entry.2 += 1;
    }
    let all = all.into_values().map(|(mut project, on, count)| {
        project["on"] = on.into();
        project["count"] = count.into();
        project
    });
    Ok(json!({ "projects": all.collect::<Vec<_>>(), "loose": loose, "loose_on": loose_on }))
}

/// `12.3MiB`, `1.2kB` or `0B` in bytes.
pub(crate) fn bytes(text: &str) -> f64 {
    let text = text.trim();
    let end = text
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let unit = match &text[end..] {
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "KiB" => 1024.0,
        "MiB" => 1024f64.powi(2),
        "GiB" => 1024f64.powi(3),
        "TiB" => 1024f64.powi(4),
        _ => 1.0,
    };
    text[..end].trim().parse::<f64>().unwrap_or(0.0) * unit
}

fn usage(row: &Value) -> Value {
    let pair = |key: &str| {
        let (a, b) = text(&row[key]).split_once('/').unwrap_or_default();
        (bytes(a), bytes(b))
    };
    let cpu = text(&row["CPUPerc"]).trim_end_matches('%');
    let (memory, limit) = pair("MemUsage");
    let (net, disk) = (pair("NetIO"), pair("BlockIO"));
    json!({
        "id": row["ID"],
        "cpu": cpu.parse::<f64>().unwrap_or(0.0),
        "memory": memory, "limit": limit,
        "received": net.0, "sent": net.1,
        "read": disk.0, "written": disk.1,
        "tasks": text(&row["PIDs"]).parse::<u32>().unwrap_or(0),
    })
}

fn stats(ids: &[String]) -> Result<Value> {
    if ids.is_empty() {
        return Ok(json!([]));
    }
    let format = "{{json .}}";
    let mut command = vec!["stats", "--no-stream", "--no-trunc", "--format", format];
    for id in ids {
        command.push(check(id)?);
    }
    let out = ask_docker(&command)?;
    let rows = out.lines().filter_map(|l| serde_json::from_str(l).ok());
    Ok(rows.map(|row| usage(&row)).collect())
}

/// What is only wanted when somebody opens one container.
fn details(id: &str) -> Result<Value> {
    let raw = inspect(&[check(id)?])?;
    let raw = raw.first().unwrap_or(&Value::Null);
    let env = raw["Config"]["Env"].as_array().into_iter().flatten();
    let env = env.filter_map(|pair| text(pair).split_once('='));
    let mut env: Vec<_> = env.collect();
    env.sort_unstable();
    let host = &raw["HostConfig"];
    let top = match raw["State"]["Running"] == true {
        // The names of the columns differ between systems; these are always there.
        true => ask_docker(&["top", id, "-eo", "pid,pcpu,rss,args"]).unwrap_or_default(),
        false => String::new(),
    };
    let processes = top.lines().skip(1).filter_map(|line| {
        let mut parts = line.split_whitespace();
        let (pid, cpu, memory) = (parts.next()?, parts.next()?, parts.next()?);
        Some(json!({
            "pid": pid,
            "cpu": cpu.parse::<f64>().ok()?,
            "memory": memory.parse::<u64>().ok()? * 1024,
            "command": parts.collect::<Vec<_>>().join(" "),
        }))
    });
    Ok(json!({
        "env": env,
        "created": time(&raw["Created"]),
        "policy": host["RestartPolicy"]["Name"],
        "memory_limit": host["Memory"],
        "cpu_limit": host["NanoCpus"].as_f64().map(|n| n / 1e9),
        "folder": raw["Config"]["WorkingDir"],
        "user": raw["Config"]["User"],
        "processes": processes.take(60).collect::<Vec<_>>(),
    }))
}

/// Takes the colours and cursor movements out of what programs print.
fn plain(line: &str) -> String {
    // A progress bar draws over itself; only its last state counts.
    let line = line.trim_end_matches(['\r', '\n']);
    let line = line.rsplit('\r').next().unwrap_or(line);
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.next() {
                Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
                Some(']') => while chars.next().is_some_and(|c| c != '\u{7}' && c != '\u{1b}') {},
                _ => {}
            }
        } else if c == '\t' || !c.is_control() {
            out.push(c);
        }
        if out.len() > LONGEST_LINE {
            out.push('…');
            break;
        }
    }
    out
}

/// Sends the lines of `from` one by one. A line is cut before it fills the memory.
fn read_lines(from: impl Read, error: bool, to: &mpsc::Sender<(bool, String)>) {
    let mut from = BufReader::new(from);
    let mut line = Vec::new();
    loop {
        let (used, ended) = match from.fill_buf() {
            Ok([]) | Err(_) => break,
            Ok(part) => match part.iter().position(|b| *b == b'\n') {
                Some(at) => (at + 1, true),
                None => (part.len(), false),
            },
        };
        if line.len() < LONGEST_LINE * 4 {
            line.extend_from_slice(&from.buffer()[..used]);
        }
        from.consume(used);
        if ended {
            if to
                .send((error, plain(&String::from_utf8_lossy(&line))))
                .is_err()
            {
                return;
            }
            line.clear();
        }
    }
    if !line.is_empty() {
        let _ = to.send((error, plain(&String::from_utf8_lossy(&line))));
    }
}

/// The words after `docker compose` for a button.
fn words(act: &str) -> Option<(&'static [&'static str], bool)> {
    // Whether it can be done to single services.
    Some(match act {
        "up" => (&["up", "-d"], true),
        "up-build" => (&["up", "-d", "--build"], true),
        "recreate" => (&["up", "-d", "--force-recreate", "--no-deps"], true),
        "build" => (&["build"], true),
        "build-clean" => (&["build", "--no-cache"], true),
        "pull" => (&["pull"], true),
        "start" => (&["start"], true),
        "stop" => (&["stop"], true),
        "restart" => (&["restart"], true),
        "down" => (&["down"], false),
        "down-volumes" => (&["down", "--volumes"], false),
        _ => return None,
    })
}

impl App {
    pub(crate) fn docker(&self, name: &str, input: Value) -> Result<Value> {
        let ask: Ask = serde_json::from_value(input)
            .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))?;
        let bad = |what: &str| Failure::new(Code::BadRequest, Path::new(what), "unknown");
        match name {
            // Only looks at files, so it is quick and needs no Docker.
            "docker_near" => {
                let folder = nearest(&path_of(&ask.path)?);
                Ok(serde_json::to_value(folder).unwrap_or_default())
            }
            "docker_files" => {
                let dir = path_of(&ask.path)?;
                let mut all = below(&dir);
                if all.is_empty() {
                    all.extend(nearest(&dir));
                }
                Ok(serde_json::to_value(all).unwrap_or_default())
            }
            "docker_count" => {
                let dir = path_of(&ask.path)?;
                let filter = format!("label={PROJECT}.working_dir={}", dir.display());
                let format = "{{.State}}";
                let rows = ask_docker(&["ps", "-a", "--filter", &filter, "--format", format])?;
                let on = rows.lines().filter(|state| *state == "running").count();
                Ok(json!({ "on": on, "count": rows.lines().count() }))
            }
            "docker_all" => projects(),
            "docker_stack" => {
                // Also those that only run when they are asked for by name.
                let options = ["--profile", "*"];
                let mut command = ask.stack.compose(&options)?;
                command.args(["config", "--format", "json"]);
                let (out, said) = run(command)?;
                let config: Value = serde_json::from_str(&out)
                    .map_err(|e| Failure::new(Code::DockerFailed, Path::new(""), e))?;
                let project = text(&config["name"]);
                let volumes = config["volumes"].as_object().into_iter().flatten();
                Ok(json!({
                    "project": project,
                    "services": services(&config),
                    "volumes": volumes.map(|(name, v)| v["name"].as_str().unwrap_or(name)).collect::<Vec<_>>(),
                    "warnings": warnings(&said),
                    "containers": containers(Some(check(project)?))?,
                }))
            }
            "docker_containers" => {
                let project = ask.stack.project.as_deref();
                Ok(containers(project.map(check).transpose()?)?.into())
            }
            "docker_stats" => stats(&ask.ids),
            "docker_networks" => volumes::networks(&ask.ids),
            "docker_volumes" => volumes::list(&ask.ids),
            "docker_volume_sizes" => volumes::sizes(),
            "docker_volume_size" => volumes::size_in(&ask.id, &ask.folder),
            "docker_volume_remove" => volumes::remove(&ask.volume),
            "docker_volume_save" => {
                let to = path_of(&ask.folder)?;
                Ok(self.copy_volume(move |progress| {
                    volumes::save(&ask.volume, &to, &ask.stamp, ask.rest, progress)
                }))
            }
            "docker_volume_back" => {
                let file = path_of(&ask.file)?;
                Ok(self.copy_volume(move |progress| {
                    volumes::put_back(&ask.volume, &file, &ask.stamp, progress)
                }))
            }
            "docker_details" => details(&ask.id),
            "docker_do" => self.docker_do(&ask),
            "docker_logs" => {
                let tail = ask.tail.clamp(1, 10_000).to_string();
                let mut command = if ask.id.is_empty() {
                    let mut command = ask.stack.compose(&[])?;
                    command.args(["logs", "--no-color"]);
                    command
                } else {
                    let mut command = docker(None);
                    command.arg("logs");
                    command
                };
                command.args(["--follow", "--tail", &tail]);
                if ask.times {
                    command.arg("--timestamps");
                }
                if !ask.id.is_empty() {
                    command.arg(check(&ask.id)?);
                }
                self.follow(command, true)
            }
            "docker_exec" => {
                let mut command = docker(None);
                command.args(["exec", check(&ask.id)?, "sh", "-c", &ask.command]);
                self.follow(command, false)
            }
            "docker_shell" => {
                // Bash where the image has it.
                let shell = "command -v bash >/dev/null 2>&1 && exec bash || exec sh";
                let id = check(&ask.id)?;
                let words = ["docker", "exec", "-it", id, "sh", "-c", shell];
                let home = dirs::home_dir().unwrap_or_default();
                places::run_in_terminal(&home, &words)?;
                Ok(Value::Null)
            }
            "docker_port" => {
                let scheme = match ask.port {
                    0 => return Err(bad("port")),
                    443 | 8443 | 9443 => "https",
                    _ => "http",
                };
                let address = format!("{scheme}://localhost:{}", ask.port);
                open::that_detached(address).map_err(|e| Failure::io(Path::new(""), &e))?;
                Ok(Value::Null)
            }
            "docker_stop" => {
                let mut all = self.docker_runs().all.lock().unwrap();
                match all.get_mut(&ask.run) {
                    Some(Run::Program { child, look }) => stop(child, !*look),
                    Some(Run::Copy(cancelled)) => cancelled.store(true, Ordering::Relaxed),
                    None => {}
                }
                Ok(Value::Null)
            }
            _ => Err(bad(name)),
        }
    }

    fn docker_do(&self, ask: &Ask) -> Result<Value> {
        let bad = || Failure::new(Code::BadRequest, Path::new(&ask.act), "unknown");
        if !ask.id.is_empty() {
            // One container by itself, also of a project whose files are gone.
            let act: &[&str] = match ask.act.as_str() {
                "start" => &["start"],
                "stop" => &["stop"],
                "restart" => &["restart"],
                "pause" => &["pause"],
                "unpause" => &["unpause"],
                "kill" => &["kill"],
                "remove" => &["rm"],
                _ => return Err(bad()),
            };
            let mut command = docker(None);
            command.arg("container").args(act).arg(check(&ask.id)?);
            return self.follow(command, false);
        }
        let (act, single) = words(&ask.act).ok_or_else(bad)?;
        if !single && !ask.services.is_empty() {
            return Err(bad());
        }
        let mut command = ask.stack.compose(&["--progress", "plain"])?;
        command.args(act);
        for service in &ask.services {
            command.arg(check(service)?);
        }
        self.follow(command, false)
    }

    /// Starts a command and sends its lines as events, a few times a second.
    fn follow(&self, mut command: Command, look: bool) -> Result<Value> {
        let mut child = spawn(&mut command)?;
        let (out, err) = (child.stdout.take(), child.stderr.take());
        let id = self.docker_runs().next.fetch_add(1, Ordering::Relaxed) + 1;
        let runs = self.docker_runs();
        runs.all
            .lock()
            .unwrap()
            .insert(id, Run::Program { child, look });

        let (to, lines) = mpsc::channel();
        let also = to.clone();
        std::thread::spawn(move || read_lines(out.expect("piped"), false, &to));
        std::thread::spawn(move || read_lines(err.expect("piped"), true, &also));
        let app = self.clone();
        std::thread::spawn(move || {
            let send = |lines: &[(bool, String)], left_out: usize| {
                app.send(json!({
                    "type": "docker", "run": id, "lines": lines, "left_out": left_out,
                }));
            };
            // Ends when both have ended, and with them the program.
            while let Ok(first) = lines.recv() {
                std::thread::sleep(Duration::from_millis(80));
                let mut batch = vec![first];
                let mut left_out = 0;
                // What comes in meanwhile waits for the next time.
                for line in lines.try_iter().take(MOST_LINES * 20) {
                    batch.push(line);
                    if batch.len() >= MOST_LINES * 2 {
                        batch.drain(..MOST_LINES);
                        left_out += MOST_LINES;
                    }
                }
                send(&batch, left_out);
            }
            let code = loop {
                // Not held while waiting, so that it can still be stopped.
                let ended = match app.docker_runs().all.lock().unwrap().get_mut(&id) {
                    Some(Run::Program { child, .. }) => child.try_wait(),
                    _ => break None,
                };
                match ended {
                    Ok(Some(status)) => break status.code(),
                    Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                    Err(_) => break None,
                }
            };
            app.docker_runs().all.lock().unwrap().remove(&id);
            app.send(json!({ "type": "docker", "run": id, "ended": { "code": code } }));
        });
        Ok(id.into())
    }

    /// Copies a volume in the background and tells how far it is.
    fn copy_volume(&self, work: impl FnOnce(&Progress) -> Result<Value> + Send + 'static) -> Value {
        let runs = self.docker_runs();
        let id = runs.next.fetch_add(1, Ordering::Relaxed) + 1;
        let cancelled = Arc::new(AtomicBool::new(false));
        runs.all
            .lock()
            .unwrap()
            .insert(id, Run::Copy(cancelled.clone()));
        let app = self.clone();
        std::thread::spawn(move || {
            let tell = |stage: &str, done: u64| {
                app.send(json!({ "type": "docker", "run": id, "stage": stage, "done": done }));
            };
            let result = work(&Progress {
                cancelled: &cancelled,
                tell: &tell,
            });
            app.docker_runs().all.lock().unwrap().remove(&id);
            let ended = match result {
                Ok(result) => json!({ "code": 0, "result": result }),
                Err(error) => json!({ "code": 1, "error": error }),
            };
            app.send(json!({ "type": "docker", "run": id, "ended": ended }));
        });
        id.into()
    }

    /// Stops what only watches: the window has closed or forgotten it.
    pub fn stop_watching_docker(&self) {
        for run in self.docker_runs().all.lock().unwrap().values_mut() {
            if let Run::Program { child, look: true } = run {
                stop(child, false);
            }
        }
    }

    /// Before the program ends. A copy has to start the containers again that it
    /// has stopped, so it gets a moment for that.
    pub fn leave_docker(&self) {
        self.stop_watching_docker();
        let copies = || {
            let all = self.docker_runs().all.lock().unwrap();
            let copies = all.values().filter_map(|run| match run {
                Run::Copy(cancelled) => Some(cancelled),
                Run::Program { .. } => None,
            });
            copies
                .inspect(|cancelled| cancelled.store(true, Ordering::Relaxed))
                .count()
        };
        let end = Instant::now() + Duration::from_secs(120);
        while copies() > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_files_by_name() {
        for name in [
            "compose.yaml",
            "docker-compose.yml",
            "docker-compose.dev.yml",
            "prod.compose.yml",
        ] {
            assert!(is_compose(name), "{name}");
        }
        for name in [
            "docker-compose.override.yml",
            "composer.yml",
            "compose.json",
            "decompose.yml",
        ] {
            assert!(!is_compose(name), "{name}");
        }
    }

    #[test]
    fn files_around_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let write = |rel: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "services: {}").unwrap();
        };
        for rel in [
            "a/docker-compose.dev.yml",
            "a/docker-compose.yml",
            "a/src/x",
            "a/api/compose.yaml",
            "a/node_modules/m/compose.yaml",
        ] {
            write(rel);
        }
        let all = below(&dir.path().join("a"));
        let names: Vec<_> = all.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a", "api"]);
        let files = &all[0].files;
        assert_eq!(
            (files[0].name.as_str(), files[0].default),
            ("docker-compose.yml", true)
        );
        assert!(!files[1].default);
        assert_eq!(nearest(&dir.path().join("a/src")).unwrap().name, "a");

        let stack = |names: &[&str]| Stack {
            files: names
                .iter()
                .map(|n| token_of(&dir.path().join("a").join(n)))
                .collect(),
            project: None,
        };
        let count = |names: &[&str]| {
            let command = stack(names).compose(&[]).unwrap();
            command.get_args().filter(|a| *a == "-f").count()
        };
        assert_eq!(
            count(&["docker-compose.yml"]),
            0,
            "so that an override file counts"
        );
        assert_eq!(count(&["docker-compose.dev.yml"]), 1);
        assert_eq!(count(&["docker-compose.yml", "docker-compose.dev.yml"]), 2);
        assert!(stack(&[]).compose(&[]).is_err());
    }

    #[test]
    fn sizes_and_lines() {
        assert_eq!(bytes("1.5MiB"), 1_572_864.0);
        assert_eq!(bytes(" 12.3kB"), 12_300.0);
        assert_eq!(bytes("0B"), 0.0);
        let row =
            json!({ "ID": "a", "CPUPerc": "153.20%", "MemUsage": "1GiB / 2GiB", "PIDs": "7" });
        let row = usage(&row);
        assert_eq!(
            (row["cpu"].as_f64(), row["memory"].as_f64()),
            (Some(153.2), Some(1_073_741_824.0))
        );
        assert_eq!(plain("\u{1b}[31mred\u{1b}[0m\r\n"), "red");
        assert_eq!(plain("10%\r20%\r30%"), "30%");
        let (to, lines) = mpsc::channel();
        read_lines(&b"one\n\ntwo"[..], true, &to);
        drop(to);
        let lines: Vec<_> = lines.iter().map(|(_, line)| line).collect();
        assert_eq!(lines, ["one", "", "two"]);
    }

    #[test]
    fn names_are_never_options() {
        assert!(check("web_1.a-b").is_ok());
        for name in ["", "-v", "--volumes", "a b", "a;b"] {
            assert!(check(name).is_err(), "{name}");
        }
        assert_eq!(failure(Path::new(""), "permission denied while trying to connect to the docker API at unix:///var/run/docker.sock").code, Code::DockerDenied);
        let said = "time=\"x\" level=warning msg=\"The \\\"A\\\" variable is not set.\"\n";
        assert_eq!(warnings(said), ["The \"A\" variable is not set."]);
    }
}
