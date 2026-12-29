use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::backups::Prepared;
use crate::desktop::{self, Show};
use crate::error::{At, Code, Failure, Result};
use crate::ops::{self, Control, OnConflict, Transfer, check_name, check_not_inside, rename_new};
use crate::text::Needle;
use crate::trashcan::{self, Trashed};
use crate::{
    Item, Picture, backdrop, covers, free_name, list, path_of, places, preview, programs, search,
    server, tags, token_of, unpack,
};

type Send_ = dyn Fn(Value) + Send + Sync;

/// One step back. Several belong together when a file was replaced.
enum Undo {
    /// Remove what was created. It goes to the trash, never away for good.
    Created(Vec<PathBuf>),
    Moved(Vec<(PathBuf, PathBuf)>),
    Trashed(Vec<Trashed>),
}

struct Step {
    label: &'static str,
    parts: Vec<Undo>,
}

const UNDO_LIMIT: usize = 100;

struct Inner {
    send: Box<Send_>,
    cache: PathBuf,
    undo: Mutex<Vec<Step>>,
    jobs: Mutex<HashMap<u64, Arc<Control>>>,
    next_job: AtomicU64,
    /// The newest search or measurement; older ones stop when it changes.
    search: AtomicU64,
    measure: AtomicU64,
    /// The long looks at folders that are still wanted.
    looks: Mutex<HashSet<u64>>,
    git: AtomicU64,
    watcher: Mutex<Option<(RecommendedWatcher, HashSet<PathBuf>)>>,
    decoding: Gate,
    drawing: Gate,
    /// What to show first, until the window has asked for it.
    first: Mutex<First>,
    prepared: Mutex<Option<Prepared>>,
    docker: crate::docker::Runs,
    lan: crate::lan::Lan,
    /// Kept while this program answers calls that are meant for a file manager.
    #[cfg(target_os = "linux")]
    calls: Mutex<Option<zbus::blocking::Connection>>,
}

#[derive(Default)]
struct First {
    show: Option<Show>,
    asked: bool,
}

/// Lets a few callers through at a time.
struct Gate {
    room: usize,
    inside: Mutex<usize>,
    left: Condvar,
}

struct Turn<'a>(&'a Gate);

impl Gate {
    fn new(room: usize) -> Self {
        Self {
            room,
            inside: Mutex::default(),
            left: Condvar::new(),
        }
    }

    fn enter(&self) -> Turn<'_> {
        let mut inside = self.inside.lock().unwrap();
        while *inside >= self.room {
            inside = self.left.wait(inside).unwrap();
        }
        *inside += 1;
        Turn(self)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.inside.lock().unwrap() -= 1;
        self.0.left.notify_one();
    }
}

pub(crate) fn decode_bytes(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

/// The one door between the window and the file system.
#[derive(Clone)]
pub struct App(Arc<Inner>);

fn args<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))
}

fn paths(tokens: &[String]) -> Result<Vec<PathBuf>> {
    tokens.iter().map(|t| path_of(t)).collect()
}

pub(crate) fn answer(value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| Failure::new(Code::Other, Path::new(""), e))
}

#[derive(Deserialize)]
struct Site {
    page: Page,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Page {
    Home,
    Releases,
    Issues,
}

impl Page {
    fn address(self) -> &'static str {
        match self {
            Self::Home => "",
            Self::Releases => "releases/latest",
            Self::Issues => "issues",
        }
    }
}

#[derive(Deserialize)]
struct At1 {
    path: String,
}

#[derive(Deserialize)]
struct Many {
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct Named {
    path: String,
    name: String,
}

#[derive(Deserialize)]
struct NewFile {
    path: String,
    name: String,
    /// A file to start from. Without it the new one is empty.
    from: Option<String>,
}

/// The files in the user's folder for templates, as other file managers offer them.
fn templates() -> Vec<Item> {
    let dir = dirs::template_dir().filter(|dir| Some(dir) != dirs::home_dir().as_ref());
    let mut items = dir.and_then(|dir| list(&dir).ok()).unwrap_or_default();
    items.retain(|i| i.kind == crate::ItemKind::File && !i.hidden);
    items.truncate(30);
    items
}

fn tokens(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| token_of(p)).collect()
}

#[derive(Deserialize)]
struct Find {
    path: String,
    text: String,
    id: u64,
}

#[derive(Deserialize)]
struct Into_ {
    paths: Vec<String>,
    to: String,
}

#[derive(Deserialize)]
struct Move {
    paths: Vec<String>,
    to: String,
    copy: bool,
    #[serde(default = "keep")]
    on_conflict: OnConflict,
}

fn keep() -> OnConflict {
    OnConflict::Keep
}

#[derive(Deserialize)]
struct Unpack {
    path: String,
    /// Beside the archive when nothing is said.
    to: Option<String>,
    password: Option<String>,
}

#[derive(Deserialize)]
struct Job {
    id: u64,
    action: String,
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<String>,
}

#[derive(Deserialize)]
struct Device {
    device: String,
}

impl App {
    /// `send` delivers events to the window. `cache` holds small pictures.
    pub fn new(cache: PathBuf, send: impl Fn(Value) + Send + Sync + 'static) -> Self {
        let app = Self(Arc::new(Inner {
            send: Box::new(send),
            cache,
            undo: Mutex::default(),
            jobs: Mutex::default(),
            next_job: AtomicU64::new(1),
            search: AtomicU64::new(0),
            measure: AtomicU64::new(0),
            looks: Mutex::default(),
            git: AtomicU64::new(0),
            watcher: Mutex::new(None),
            // Decoding a photo takes much memory, and drawing a film much time.
            decoding: Gate::new(3),
            drawing: Gate::new(1),
            first: Mutex::default(),
            prepared: Mutex::default(),
            docker: Default::default(),
            lan: Default::default(),
            #[cfg(target_os = "linux")]
            calls: Mutex::default(),
        }));
        app.start_watching();
        app
    }

    /// Runs one command. Some take long, so never call this on the UI thread.
    pub fn call(&self, name: &str, input: Value) -> Result<Value> {
        match name {
            "start" => {
                // A window that starts again has forgotten its old ones.
                self.0.looks.lock().unwrap().clear();
                self.stop_watching_docker();
                let show = {
                    let mut first = self.0.first.lock().unwrap();
                    first.asked = true;
                    first.show.clone().unwrap_or_default()
                };
                let dir = Some(&show.dir).filter(|dir| !dir.as_os_str().is_empty());
                answer(json!({
                    "platform": std::env::consts::OS,
                    "version": env!("CARGO_PKG_VERSION"),
                    "places": places::places(),
                    "first": dir.map(|dir| token_of(dir)),
                    "select": tokens(&show.select),
                }))
            }
            "disks" => {
                let mut disks = places::disks();
                disks.extend(server::connected());
                answer(disks)
            }
            "connect" => answer(server::connect(&args(input)?)?),
            "disconnect" => answer(server::disconnect(&path_of(&args::<At1>(input)?.path)?)?),
            "tag" => {
                #[derive(Deserialize)]
                struct Paint {
                    paths: Vec<String>,
                    color: String,
                    on: bool,
                }
                let paint: Paint = args(input)?;
                tags::set(&paint.paths, &paint.color, paint.on)
            }
            "tagged" => {
                #[derive(Deserialize)]
                struct Color {
                    color: String,
                }
                answer(tags::find(&args::<Color>(input)?.color))
            }
            "tag_own" => answer(tags::own()),
            "tag_make" => answer(tags::make(args(input)?)?),
            "tag_forget" => {
                #[derive(Deserialize)]
                struct Name {
                    name: String,
                }
                answer(tags::forget(&args::<Name>(input)?.name)?)
            }
            "covers" => answer(covers::able()),
            "backdrop" => answer(backdrop::version()),
            "default" => answer(desktop::look()),
            "default_set" => {
                #[derive(Deserialize)]
                struct Wish {
                    on: bool,
                }
                desktop::set(args::<Wish>(input)?.on)?;
                self.answer_calls();
                answer(desktop::look())
            }
            "health_all" => self.health_all(),
            "health" => self.health(&args::<Device>(input)?.device),
            "health_check" => self.health_check(&args::<Device>(input)?.device),
            "health_repair" => self.health_repair(&args(input)?),
            "health_scan" => self.health_scan(args(input)?),
            "health_rescue" => self.health_rescue(&args(input)?),
            "mount" => answer(places::udisks("mount", &args::<Device>(input)?.device)?),
            "unmount" => answer(places::udisks("unmount", &args::<Device>(input)?.device)?),
            "list" => self.list(&path_of(&args::<At1>(input)?.path)?),
            "watch" => {
                self.watch(paths(&args::<Many>(input)?.paths)?);
                Ok(Value::Null)
            }
            "info" => self.info(&path_of(&args::<At1>(input)?.path)?),
            "measure" => self.measure(&paths(&args::<Many>(input)?.paths)?),
            "text" => answer(preview::text(&path_of(&args::<At1>(input)?.path)?)?),
            "search" => self.search(args(input)?),
            "new_folder" => self.new_folder(args(input)?),
            "new_file" => self.new_file(args(input)?),
            "templates" => answer(templates()),
            "rename" => self.rename(args(input)?),
            "conflicts" => self.conflicts(args(input)?),
            "transfer" => self.transfer(args(input)?),
            "job" => self.job(&args(input)?),
            "trash" => self.trash(&paths(&args::<Many>(input)?.paths)?),
            "delete" => self.delete(&paths(&args::<Many>(input)?.paths)?),
            "undo" => self.undo(),
            "trash_list" => answer(trashcan::list()?),
            "trash_restore" => answer(trashcan::restore(&args::<Ids>(input)?.ids)?),
            "trash_purge" => answer(trashcan::purge(&args::<Ids>(input)?.ids)?),
            "open" => {
                let path = path_of(&args::<At1>(input)?.path)?;
                open::that_detached(&path).at(&path)?;
                Ok(Value::Null)
            }
            "programs" => {
                #[derive(Deserialize)]
                struct For {
                    path: Option<String>,
                    persian: bool,
                }
                let For { path, persian } = args(input)?;
                match path {
                    Some(path) => answer(programs::offer(&path_of(&path)?, persian)),
                    None => answer(programs::all(persian)),
                }
            }
            "open_with" => {
                #[derive(Deserialize)]
                struct With {
                    paths: Vec<String>,
                    id: Option<String>,
                    #[serde(default)]
                    always: bool,
                }
                let with: With = args(input)?;
                programs::open(&paths(&with.paths)?, with.id.as_deref(), with.always)?;
                Ok(Value::Null)
            }
            "unpack" => self.unpack(args(input)?),
            "terminal" => answer(places::open_terminal(&path_of(&args::<At1>(input)?.path)?)?),
            _ if name.starts_with("look_") => self.insight(name, input),
            _ if name.starts_with("backup_") => self.backup(name, input),
            _ if name.starts_with("batch_") => self.batch(name, input),
            _ if name.starts_with("git_") => self.git_page(name, input),
            _ if name.starts_with("docker_") => self.docker(name, input),
            _ if name.starts_with("lan_") => self.lan(name, input),
            // Only this address, whatever the window asks for.
            "site" => {
                let page = format!(
                    "{}/{}",
                    env!("CARGO_PKG_REPOSITORY"),
                    args::<Site>(input)?.page.address()
                );
                open::that_detached(page).at(Path::new(""))?;
                Ok(Value::Null)
            }
            _ => Err(Failure::new(
                Code::BadRequest,
                Path::new(name),
                "unknown command",
            )),
        }
    }

    /// Answers `/<token>?edge=<pixels>`, the address used in the window's images.
    pub fn picture(&self, address: &str) -> Result<Picture> {
        let (path, query) = address.split_once('?').unwrap_or((address, ""));
        let token = decode_bytes(path.trim_start_matches('/'));
        // Not a path, those are whole.
        if token == b"backdrop" {
            return backdrop::picture(query.contains("dark=1"), &self.0.cache);
        }
        let path = path_of(&String::from_utf8_lossy(&token))?;
        let edge = query
            .split('&')
            .find_map(|part| part.strip_prefix("edge=")?.parse().ok())
            .unwrap_or(128u32);
        let gate = match covers::kind(&path) {
            Some(_) => &self.0.drawing,
            None => &self.0.decoding,
        };
        let _turn = gate.enter();
        preview::picture(&path, edge.clamp(16, 2400), &self.0.cache)
    }

    /// Shows a folder, or files in it: at first when the window is still starting,
    /// for example for the command line, and otherwise now.
    pub fn show(&self, show: Show) {
        let mut first = self.0.first.lock().unwrap();
        if first.asked {
            drop(first);
            self.send(json!({
                "type": "show", "path": token_of(&show.dir), "select": tokens(&show.select),
                "leave": show.leave,
            }));
        } else {
            first.show = Some(show);
        }
    }

    /// Shows the files that arrive from `choices`, each time some do.
    #[cfg(windows)]
    pub fn show_choices(&self, choices: std::sync::mpsc::Receiver<Vec<PathBuf>>) {
        let app = Arc::downgrade(&self.0);
        std::thread::spawn(move || {
            for select in choices {
                let Some(app) = app.upgrade() else { return };
                let Some(dir) = select[0].parent() else {
                    continue;
                };
                let dir = dir.to_owned();
                Self(app).show(Show {
                    dir,
                    select,
                    leave: String::new(),
                });
            }
        });
    }

    /// Lets other programs show files here, when this is the default for folders.
    /// Takes a moment, so not on the UI thread.
    pub fn answer_calls(&self) {
        // If it fails, folders open where they did before.
        #[cfg(windows)]
        let _ = desktop::keep();
        #[cfg(target_os = "linux")]
        {
            let mut calls = self.0.calls.lock().unwrap();
            if !desktop::look().on {
                *calls = None;
            } else if calls.is_none() {
                let app = Arc::downgrade(&self.0);
                *calls = desktop::answer_calls(move |show| {
                    if let Some(app) = app.upgrade() {
                        Self(app).show(show);
                    }
                });
            }
        }
    }

    pub(crate) fn looks(&self) -> &Mutex<HashSet<u64>> {
        &self.0.looks
    }

    pub(crate) fn git_turn(&self) -> &AtomicU64 {
        &self.0.git
    }

    pub(crate) fn docker_runs(&self) -> &crate::docker::Runs {
        &self.0.docker
    }

    pub(crate) fn lan_shares(&self) -> &crate::lan::Lan {
        &self.0.lan
    }

    pub(crate) fn prepared(&self) -> &Mutex<Option<Prepared>> {
        &self.0.prepared
    }

    pub(crate) fn send(&self, event: Value) {
        (self.0.send)(event);
    }

    fn remember(&self, label: &'static str, parts: Vec<Undo>) {
        let mut undo = self.0.undo.lock().unwrap();
        undo.push(Step { label, parts });
        if undo.len() > UNDO_LIMIT {
            undo.remove(0);
        }
    }

    fn list(&self, dir: &Path) -> Result<Value> {
        let items = list(dir)?;
        tags::note(&items);
        let mut crumbs: Vec<Value> = dir
            .ancestors()
            .map(|p| {
                let name = p.file_name().unwrap_or(p.as_os_str());
                json!({ "name": name.to_string_lossy(), "path": token_of(p) })
            })
            .collect();
        crumbs.reverse();
        answer(json!({
            "path": token_of(dir),
            "crumbs": crumbs,
            "items": items,
            "free": fs4::available_space(dir).unwrap_or(0),
        }))
    }

    fn info(&self, path: &Path) -> Result<Value> {
        let item = Item::read(path).at(path)?;
        let meta = path.symlink_metadata().at(path)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let created = meta
            .created()
            .ok()
            .map(|t| pro_file_sync::time::to_ns(t) / 1_000_000);
        answer(json!({
            "item": item,
            "folder": path.parent().map(|p| p.to_string_lossy()),
            "mode": pro_file_sync::copy::mode(&meta).map(|m| format!("{m:03o}")),
            "created": created,
            "portable": ops::is_portable(&name),
        }))
    }

    /// Size of folders. Stops early when a newer request arrives.
    fn measure(&self, paths: &[PathBuf]) -> Result<Value> {
        let mine = self.0.measure.fetch_add(1, Ordering::SeqCst) + 1;
        let (mut files, mut bytes) = (0, 0);
        for path in paths {
            let sum = ops::measure(path, &mut || self.0.measure.load(Ordering::SeqCst) == mine);
            files += sum.0;
            bytes += sum.1;
        }
        let complete = self.0.measure.load(Ordering::SeqCst) == mine;
        answer(json!({ "files": files, "bytes": bytes, "complete": complete }))
    }

    /// Results arrive as events. An empty text only stops the current search.
    fn search(&self, find: Find) -> Result<Value> {
        self.0.search.store(find.id, Ordering::SeqCst);
        let needle = Needle::new(&find.text);
        let root = path_of(&find.path)?;
        if needle.is_empty() {
            return Ok(Value::Null);
        }
        let go_on = || self.0.search.load(Ordering::SeqCst) == find.id;
        let limited = search::search(&root, &needle, &go_on, &mut |items| {
            self.send(json!({ "type": "found", "id": find.id, "items": items }));
        });
        answer(json!({ "limited": limited, "current": go_on() }))
    }

    fn new_folder(&self, input: Named) -> Result<Value> {
        let dir = path_of(&input.path)?;
        check_name(&dir, &input.name)?;
        let path = free_name(&dir.join(&input.name));
        fs::create_dir(&path).at(&path)?;
        self.remember("new-folder", vec![Undo::Created(vec![path.clone()])]);
        answer(token_of(&path))
    }

    fn new_file(&self, input: NewFile) -> Result<Value> {
        let dir = path_of(&input.path)?;
        check_name(&dir, &input.name)?;
        let path = free_name(&dir.join(&input.name));
        let mut file = fs::File::create_new(&path).at(&path)?;
        if let Some(from) = &input.from {
            let from = path_of(from)?;
            let filled = fs::File::open(&from)
                .and_then(|mut from| std::io::copy(&mut from, &mut file))
                .at(&from);
            if let Err(error) = filled {
                let _ = fs::remove_file(&path);
                return Err(error);
            }
        }
        self.remember("new-file", vec![Undo::Created(vec![path.clone()])]);
        answer(token_of(&path))
    }

    fn rename(&self, input: Named) -> Result<Value> {
        let from = path_of(&input.path)?;
        let dir = from.parent().unwrap_or(&from);
        check_name(dir, &input.name)?;
        let to = dir.join(&input.name);
        if to != from {
            rename_new(&from, &to).at(&to)?;
            self.remember("rename", vec![Undo::Moved(vec![(from, to.clone())])]);
        }
        answer(json!({
            "path": token_of(&to),
            "portable": ops::is_portable(&input.name),
        }))
    }

    /// What the window must ask before `transfer`.
    fn conflicts(&self, input: Into_) -> Result<Value> {
        let to = path_of(&input.to)?;
        let mut names = Vec::new();
        for path in paths(&input.paths)? {
            check_not_inside(&path, &to)?;
            let name = path.file_name().unwrap_or_default();
            if path.parent() != Some(&to) && to.join(name).symlink_metadata().is_ok() {
                names.push(name.to_string_lossy().into_owned());
            }
        }
        answer(json!({ "names": names }))
    }

    fn transfer(&self, input: Move) -> Result<Value> {
        let to = path_of(&input.to)?;
        let mut items = Vec::new();
        let mut in_the_way = Vec::new();
        let mut taken = HashSet::new();
        for from in paths(&input.paths)? {
            check_not_inside(&from, &to)?;
            let Some(name) = from.file_name() else {
                continue;
            };
            let mut target = to.join(name);
            let same_place = from.parent() == Some(&to);
            if same_place && !input.copy {
                continue;
            }
            let exists = target.symlink_metadata().is_ok();
            match input.on_conflict {
                _ if !exists => {}
                OnConflict::Skip if !same_place => continue,
                OnConflict::Replace if !same_place => in_the_way.push(target.clone()),
                _ => target = free_name(&target),
            }
            // Two selected files with one name, for example from search results.
            if !taken.insert(target.clone()) {
                target = free_name(&target.with_file_name(format!(
                    "{} (2)",
                    target.file_name().unwrap_or_default().to_string_lossy()
                )));
                taken.insert(target.clone());
            }
            items.push((from, target));
        }
        if items.is_empty() {
            return Ok(Value::Null);
        }
        let mut parts = Vec::new();
        if !in_the_way.is_empty() {
            parts.push(Undo::Trashed(trashcan::put(&in_the_way)?));
        }
        let label = if input.copy { "copy" } else { "move" };
        let transfer = Transfer {
            items,
            copy: input.copy,
        };
        answer(self.start_job(label, transfer, Some(parts)).0)
    }

    /// Takes an archive apart as a job. A missing password is a problem of the job; the
    /// window asks for it and starts another one.
    fn unpack(&self, input: Unpack) -> Result<Value> {
        // One after the other, however many were chosen.
        static TURN: Mutex<()> = Mutex::new(());
        const LABEL: &str = "unpack";
        let path = path_of(&input.path)?;
        let to = match &input.to {
            Some(to) => path_of(to)?,
            None => path.parent().unwrap_or(&path).into(),
        };
        let (id, control) = self.new_job();
        let app = self.clone();
        std::thread::spawn(move || {
            let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
            let password = input.password.as_deref();
            let done = unpack::unpack(&path, &to, password, &control, &mut |progress| {
                app.send(json!({
                    "type": "job", "id": id, "label": LABEL, "count": 1,
                    "state": "running", "progress": progress,
                }));
            });
            drop(turn);
            app.end_job(id);
            let (state, problems, created) = match done {
                Ok(done) => {
                    let made = vec![done.made];
                    let created = tokens(&made);
                    app.remember(LABEL, vec![Undo::Created(made)]);
                    ("done", done.problems, created)
                }
                Err(unpack::Stop::Cancelled) => ("cancelled", vec![], vec![]),
                Err(unpack::Stop::Failed(failure)) => ("done", vec![failure], vec![]),
            };
            app.send(json!({
                "type": "job", "id": id, "label": LABEL, "count": 1, "state": state,
                "problems": problems, "created": created,
                "archive": { "path": input.path, "to": input.to },
            }));
        });
        answer(id)
    }

    /// Registers a job, so that the pause and cancel buttons reach it.
    pub(crate) fn new_job(&self) -> (u64, Arc<Control>) {
        let id = self.0.next_job.fetch_add(1, Ordering::SeqCst);
        let control = Arc::new(Control::default());
        self.0.jobs.lock().unwrap().insert(id, control.clone());
        (id, control)
    }

    pub(crate) fn end_job(&self, id: u64) {
        self.0.jobs.lock().unwrap().remove(&id);
    }

    /// `undo` holds steps already done for this job. `None`: the job is an undo itself.
    fn start_job(
        &self,
        label: &'static str,
        transfer: Transfer,
        undo: Option<Vec<Undo>>,
    ) -> (u64, JoinHandle<()>) {
        let (id, control) = self.new_job();
        let app = self.clone();
        let thread = std::thread::spawn(move || {
            let count = transfer.items.len();
            let outcome = transfer.run(&control, &mut |progress| {
                app.send(json!({
                    "type": "job", "id": id, "label": label, "count": count,
                    "state": "running", "progress": progress,
                }));
            });
            app.end_job(id);
            let created: Vec<String> = outcome.done.iter().map(|(_, to)| token_of(to)).collect();
            if let Some(mut parts) = undo {
                if !outcome.done.is_empty() {
                    parts.push(if transfer.copy {
                        Undo::Created(outcome.done.into_iter().map(|(_, to)| to).collect())
                    } else {
                        Undo::Moved(outcome.done)
                    });
                }
                if !parts.is_empty() {
                    app.remember(label, parts);
                }
            }
            app.send(json!({
                "type": "job", "id": id, "label": label, "count": count,
                "state": if outcome.cancelled { "cancelled" } else { "done" },
                "problems": outcome.problems, "created": created,
            }));
        });
        (id, thread)
    }

    fn job(&self, input: &Job) -> Result<Value> {
        if let Some(control) = self.0.jobs.lock().unwrap().get(&input.id) {
            match input.action.as_str() {
                "pause" => control.pause(),
                "resume" => control.resume(),
                _ => control.cancel(),
            }
        }
        Ok(Value::Null)
    }

    fn trash(&self, paths: &[PathBuf]) -> Result<Value> {
        let trashed = trashcan::put(paths)?;
        let can_undo = !trashed.is_empty();
        if can_undo {
            self.remember("trash", vec![Undo::Trashed(trashed)]);
        }
        answer(json!({ "can_undo": can_undo }))
    }

    /// Cannot be undone; the window asks first.
    fn delete(&self, paths: &[PathBuf]) -> Result<Value> {
        for path in paths {
            ops::remove(path).at(path)?;
        }
        Ok(Value::Null)
    }

    fn undo(&self) -> Result<Value> {
        let Some(step) = self.0.undo.lock().unwrap().pop() else {
            return Ok(Value::Null);
        };
        for part in step.parts.into_iter().rev() {
            match part {
                Undo::Created(mut made) => {
                    made.retain(|p| p.symlink_metadata().is_ok());
                    if !made.is_empty() {
                        trashcan::put(&made)?;
                    }
                }
                Undo::Trashed(items) => {
                    trashcan::put_back(items)?;
                }
                Undo::Moved(moved) => {
                    let back: Vec<_> = moved.into_iter().map(|(a, b)| (b, a)).collect();
                    let transfer = Transfer {
                        items: back,
                        copy: false,
                    };
                    // Moving back may mean copying to another disk, so it runs as a
                    // job that the window shows. The steps before it must wait.
                    let (_, thread) = self.start_job("undo", transfer, None);
                    let _ = thread.join();
                }
            }
        }
        answer(json!({ "label": step.label }))
    }

    /// Tells the window which folders changed, at most a few times a second.
    fn start_watching(&self) {
        let (tell, told) = mpsc::channel::<PathBuf>();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if event.kind.is_access() {
                return;
            }
            for path in event.paths {
                let _ = tell.send(path);
            }
        });
        // Without a watcher everything works, only F5 is needed to see changes.
        *self.0.watcher.lock().unwrap() = watcher.ok().map(|w| (w, HashSet::new()));
        let app = Arc::downgrade(&self.0);
        std::thread::spawn(move || {
            while let Ok(first) = told.recv() {
                let mut changed = HashSet::from([first]);
                let until = Instant::now() + Duration::from_millis(200);
                while let Ok(path) =
                    told.recv_timeout(until.saturating_duration_since(Instant::now()))
                {
                    changed.insert(path);
                }
                let Some(app) = app.upgrade() else { return };
                let watched = match &*app.watcher.lock().unwrap() {
                    Some((_, dirs)) => dirs.clone(),
                    None => return,
                };
                let dirs: HashSet<String> = changed
                    .iter()
                    .flat_map(|p| [Some(p.as_path()), p.parent()])
                    .flatten()
                    .filter(|p| watched.contains(*p))
                    .map(token_of)
                    .collect();
                if !dirs.is_empty() {
                    (app.send)(json!({ "type": "changed", "paths": dirs }));
                }
            }
        });
    }

    fn watch(&self, dirs: Vec<PathBuf>) {
        let mut guard = self.0.watcher.lock().unwrap();
        let Some((watcher, current)) = &mut *guard else {
            return;
        };
        let wanted: HashSet<PathBuf> = dirs.into_iter().collect();
        for old in current.difference(&wanted) {
            let _ = watcher.unwatch(old);
        }
        let mut now: HashSet<PathBuf> = current.intersection(&wanted).cloned().collect();
        for new in wanted.difference(current) {
            if watcher.watch(new, RecursiveMode::NonRecursive).is_ok() {
                now.insert(new.clone());
            }
        }
        *current = now;
    }
}
