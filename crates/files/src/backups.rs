//! The backup page: rules files kept for the window, plans, runs, and the rule tester.

use pro_file_rules::{
    Config, ConfigError, Decision, Rules, Why, change, decide, encrypt, rules_for,
};
use pro_file_sync::{
    self as sync, Action, Brake, Destination, Issue, IssueKind, Options, Plan, Refusal, Worker,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::api::{App, answer};
use crate::error::{At, Code, Failure, Result};
use crate::ops::{Control, Progress};
use crate::{path_of, token_of, trashcan};

/// The window gets this many lines of each list; the numbers are always complete.
const SHOWN: usize = 300;
const STALL: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
pub struct Id {
    id: String,
}

#[derive(Deserialize)]
pub struct Draft {
    name: String,
    source: String,
    /// The folder that will hold the backup.
    to: String,
}

#[derive(Deserialize)]
pub struct Save {
    /// Missing for a new one.
    id: Option<String>,
    text: String,
}

/// Rules as the pages with boxes to tick show them, and what they became there.
#[derive(Deserialize)]
pub struct Edit {
    text: String,
    /// Missing to only read them.
    rules: Option<Value>,
}

#[derive(Deserialize)]
pub struct Test {
    text: String,
    /// Full, or inside the source folder.
    file: String,
}

/// Answers to the files a plan was not sure about.
#[derive(Deserialize)]
pub struct Answers {
    id: String,
    keep: Vec<PathBuf>,
    #[serde(rename = "drop")]
    leave: Vec<PathBuf>,
}

#[derive(Deserialize)]
pub struct Look {
    id: String,
    #[serde(default)]
    full: bool,
    #[serde(default)]
    allow_mass_removal: bool,
}

#[derive(Deserialize)]
pub struct Rebuild {
    id: String,
    to: String,
    /// Only for backups with encrypted files.
    password: Option<String>,
}

#[derive(Deserialize)]
pub struct Encrypt {
    id: String,
    patterns: Vec<String>,
    password: String,
}

/// A plan the person is looking at. Exactly this one runs when they agree.
pub(crate) struct Prepared {
    job: u64,
    id: String,
    plan: Plan,
    rules: Arc<Rules>,
    dest: Destination,
}

#[derive(Serialize)]
struct Entry {
    id: String,
    name: String,
    source: Option<String>,
    to: Option<String>,
    ready: bool,
    /// What is stored encrypted; empty when nothing is.
    encrypt: Vec<String>,
    problem: Option<Failure>,
    /// What the last run reported, with its time.
    last: Option<Value>,
}

impl From<sync::Error> for Failure {
    fn from(error: sync::Error) -> Self {
        let detail = error.to_string();
        let (code, path) = match &error {
            sync::Error::Io { path, source } => return Self::io(path, source),
            sync::Error::Refused(why, _) => (
                match why {
                    Refusal::NoDisk => Code::NoDisk,
                    Refusal::NoFolder => Code::NoFolder,
                    Refusal::Overlap => Code::Overlap,
                    Refusal::NotReady => Code::NotReady,
                    Refusal::OtherBackup => Code::OtherBackup,
                    Refusal::InUse => Code::BackupBusy,
                    Refusal::Unknown => Code::BadBackup,
                    Refusal::NotEmpty => Code::NotEmpty,
                    Refusal::InsideBackup => Code::IntoItself,
                    Refusal::NoKey => Code::NoKey,
                    Refusal::WrongPassword => Code::WrongPassword,
                    Refusal::ShortPassword => Code::ShortPassword,
                    Refusal::Locked => Code::Locked,
                    Refusal::Blocked => Code::Other,
                },
                Path::new(""),
            ),
            sync::Error::Cancelled => (Code::Cancelled, Path::new("")),
            sync::Error::Index(_) => (Code::BadBackup, Path::new("")),
            sync::Error::DiskNotResponding(at) => (Code::DiskStuck, at.as_path()),
            sync::Error::DestinationLost(_) => (Code::DiskLost, Path::new("")),
        };
        Self::new(code, path, detail)
    }
}

impl From<ConfigError> for Failure {
    fn from(error: ConfigError) -> Self {
        Self::new(Code::BadRules, Path::new(""), error)
    }
}

fn parse(text: &str) -> Result<Arc<Rules>> {
    Ok(Arc::new(Rules::new(Config::parse(text)?)?))
}

/// Where the rules files live. They are plain files, so they can also be edited by hand
/// and used with the command line tool.
pub(crate) struct Shelf(PathBuf);

impl Shelf {
    pub(crate) fn open() -> Self {
        Self::named("backups")
    }

    pub(crate) fn named(name: &str) -> Self {
        let base = dirs::config_dir().unwrap_or_else(std::env::temp_dir);
        Self(base.join("pro-file").join(name))
    }

    pub(crate) fn file(&self, id: &str, ending: &str) -> Result<PathBuf> {
        let plain = !id.is_empty()
            && !id.starts_with('.')
            && !id.contains(|c: char| matches!(c, '/' | '\\' | ':') || c.is_control());
        if !plain {
            return Err(Failure::new(Code::BadRequest, Path::new(id), "bad id"));
        }
        Ok(self.0.join(format!("{id}.{ending}")))
    }

    pub(crate) fn text(&self, id: &str) -> Result<String> {
        let path = self.file(id, "toml")?;
        fs::read_to_string(&path).at(&path)
    }

    pub(crate) fn ids(&self, ending: &str) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_suffix(ending)?.strip_suffix('.')?;
                Some(id.to_owned())
            })
            .filter(|id| self.file(id, ending).is_ok())
            .collect();
        ids.sort();
        ids
    }

    /// Never leaves half a file behind.
    pub(crate) fn write(&self, path: &Path, text: &str) -> Result<()> {
        fs::create_dir_all(&self.0).at(&self.0)?;
        let part = path.with_extension("part");
        fs::write(&part, text).at(&part)?;
        fs::rename(&part, path).at(path)
    }

    /// An id made of the name, which no other file has yet.
    pub(crate) fn free_id(&self, name: &str, ending: &str) -> String {
        let plain: String = name
            .trim()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .take(60)
            .collect();
        let taken = self.ids(ending);
        (1..)
            .map(|n| match n {
                1 => plain.clone(),
                n => format!("{plain}-{n}"),
            })
            .find(|id| !taken.contains(id))
            .expect("endless")
    }

    pub(crate) fn save(&self, id: Option<String>, text: &str) -> Result<String> {
        let rules = parse(text)?;
        let id = id.unwrap_or_else(|| self.free_id(&rules.config().name, "toml"));
        self.write(&self.file(&id, "toml")?, text)?;
        Ok(id)
    }

    fn entry(&self, id: String) -> Entry {
        let last = self
            .file(&id, "json")
            .ok()
            .and_then(|path| serde_json::from_str(&fs::read_to_string(path).ok()?).ok());
        let mut entry = Entry {
            name: id.clone(),
            id,
            source: None,
            to: None,
            ready: false,
            encrypt: Vec::new(),
            problem: None,
            last,
        };
        let rules = match self.text(&entry.id).and_then(|text| parse(&text)) {
            Ok(rules) => rules,
            Err(problem) => {
                entry.problem = Some(problem);
                return entry;
            }
        };
        let config = rules.config();
        entry.name.clone_from(&config.name);
        entry.encrypt.clone_from(&config.encrypt.patterns);
        entry.source = Some(token_of(&config.source));
        entry.to = Some(token_of(&config.destination.path));
        match Destination::look(config) {
            Ok((to, ready)) => (entry.to, entry.ready) = (Some(token_of(&to)), ready),
            Err(problem) => entry.problem = Some(problem.into()),
        }
        entry
    }
}

/// Shows a run in the window, and carries its pause and cancel buttons to the engine.
pub(crate) struct Meter {
    app: App,
    control: Arc<Control>,
    base: Value,
    now: Mutex<(Progress, Option<Instant>)>,
}

impl Meter {
    pub(crate) fn new(app: App, control: Arc<Control>, base: Value) -> Self {
        Self {
            app,
            control,
            base,
            now: Mutex::default(),
        }
    }

    pub(crate) fn tell(&self, change: impl FnOnce(&mut Progress)) {
        let mut now = self.now.lock().unwrap();
        change(&mut now.0);
        let last = now.0.files == now.0.total_files;
        let recent = |t: Instant| t.elapsed() < Duration::from_millis(120);
        if !last && now.1.is_some_and(recent) {
            return;
        }
        now.1 = Some(Instant::now());
        self.app.send(with(
            &self.base,
            json!({ "state": "running", "progress": now.0 }),
        ));
    }

    pub(crate) fn count(&self, done: usize, total: usize) {
        self.tell(|p| (p.files, p.total_files) = (done as u64, total as u64));
    }

    /// Runs a plan and shows how far it is.
    pub(crate) fn carry_out(
        &self,
        plan: &Plan,
        rules: &Arc<Rules>,
        dest: &mut Destination,
        worker: &mut Worker,
    ) -> Result<sync::Report> {
        let report = sync::execute(plan, rules, dest, worker, &mut |e| {
            self.tell(|p| {
                *p = Progress {
                    bytes: e.bytes_done,
                    total_bytes: e.bytes_total,
                    files: e.done as u64,
                    total_files: e.total as u64,
                    current: e.path.to_string_lossy().into_owned(),
                }
            });
        })?;
        Ok(report)
    }
}

impl Brake for Meter {
    fn go_on(&self) -> bool {
        self.control.check().is_ok()
    }
    fn is_paused(&self) -> bool {
        self.control.is_paused()
    }
    fn copied(&self, bytes: u64) {
        self.tell(|p| p.bytes += bytes);
    }
}

pub(crate) fn with(base: &Value, more: Value) -> Value {
    let mut all = base.clone();
    for (key, value) in more.as_object().into_iter().flatten() {
        all[key] = value.clone();
    }
    all
}

/// The same reason once, with how many files it left out and an example.
fn left_out(plan: &Plan) -> Vec<Value> {
    let mut groups: Vec<(&Why, usize, &Path)> = Vec::new();
    for item in &plan.excluded {
        match groups.iter_mut().find(|(why, ..)| **why == item.why) {
            Some(group) => group.1 += 1,
            None => groups.push((&item.why, 1, &item.rel)),
        }
    }
    groups.sort_by_key(|(_, count, _)| std::cmp::Reverse(*count));
    let shown = groups.into_iter().take(SHOWN);
    shown
        .map(|(why, count, example)| {
            json!({ "why": why, "count": count, "example": example.to_string_lossy() })
        })
        .collect()
}

fn issues<'a>(all: impl Iterator<Item = &'a Issue>) -> Value {
    let all: Vec<&Issue> = all.collect();
    json!({ "count": all.len(), "list": all.iter().take(SHOWN).collect::<Vec<_>>() })
}

/// Only a person can know whether this file matters.
pub(crate) fn is_question(issue: &Issue) -> bool {
    matches!(
        issue.kind,
        IssueKind::IgnoredButUnique | IssueKind::NeedsDecision
    )
}

fn summary(plan: &Plan) -> Value {
    let questions = plan.issues.iter().filter(|i| is_question(i));
    let copies = plan.steps.iter().filter_map(|step| match step.action {
        Action::Copy { reason } => {
            Some(json!({ "path": step.entry.rel.to_string_lossy(), "reason": reason }))
        }
        _ => None,
    });
    let gone: Vec<&str> = plan
        .gone
        .iter()
        .filter(|g| !g.is_dir)
        .map(|g| g.dest.as_str())
        .collect();
    json!({
        "files": plan.copy_files,
        "bytes": plan.copy_bytes,
        "same": plan.same_files,
        "up_to_date": plan.is_up_to_date(),
        "copies": copies.take(SHOWN).collect::<Vec<_>>(),
        "gone": { "count": gone.len(), "list": gone.iter().take(SHOWN).collect::<Vec<_>>() },
        "left_out": left_out(plan),
        "kept_despite_rules": plan.kept_despite_rules,
        "moved": plan.moved_files,
        "environments": plan.environments.len(),
        "questions": questions.take(SHOWN).map(|i| i.path.to_string_lossy()).collect::<Vec<_>>(),
        "issues": issues(plan.issues.iter().filter(|i| !is_question(i))),
        "blocked": plan.blocked,
    })
}

pub(crate) fn seconds() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

impl App {
    pub(crate) fn backup(&self, name: &str, input: Value) -> Result<Value> {
        fn args<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
            serde_json::from_value(value)
                .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))
        }
        let shelf = Shelf::open();
        match name {
            "backup_list" => {
                let ids = shelf.ids("toml").into_iter();
                answer(ids.map(|id| shelf.entry(id)).collect::<Vec<_>>())
            }
            "backup_text" => answer(shelf.text(&args::<Id>(input)?.id)?),
            "backup_draft" => {
                let draft: Draft = args(input)?;
                let (source, to) = (path_of(&draft.source)?, path_of(&draft.to)?);
                answer(rules_for(&draft.name, &source, &to))
            }
            "backup_edit" => edit_rules(&args(input)?),
            "backup_save" => {
                let save: Save = args(input)?;
                self.drop_plan();
                answer(shelf.save(save.id, &save.text)?)
            }
            "backup_remove" => {
                let id = args::<Id>(input)?.id;
                self.drop_plan();
                trashcan::put(&[shelf.file(&id, "toml")?])?;
                let _ = fs::remove_file(shelf.file(&id, "json")?);
                Ok(Value::Null)
            }
            "backup_decide" => {
                fn all(paths: &[PathBuf]) -> Vec<&Path> {
                    paths.iter().map(PathBuf::as_path).collect()
                }
                let answers: Answers = args(input)?;
                self.drop_plan();
                let text = shelf.text(&answers.id)?;
                let text = decide(&text, &all(&answers.keep), &all(&answers.leave))?;
                shelf.save(Some(answers.id), &text)?;
                Ok(Value::Null)
            }
            "backup_encrypt" => {
                let ask: Encrypt = args(input)?;
                self.drop_plan();
                let text = shelf.text(&ask.id)?;
                let config = parse(&text)?.config().clone();
                Destination::create(&config)?;
                let key = Destination::open(&config)?.set_password(&ask.password)?;
                shelf.save(Some(ask.id), &encrypt(&text, &ask.patterns, &key)?)?;
                Ok(Value::Null)
            }
            "backup_test" => test_rules(&args(input)?),
            "backup_prepare" => {
                let rules = parse(&shelf.text(&args::<Id>(input)?.id)?)?;
                answer(token_of(&Destination::create(rules.config())?))
            }
            "backup_plan" => self.make_plan(args(input)?, &shelf),
            "backup_drop" => {
                self.drop_plan();
                Ok(Value::Null)
            }
            "backup_run" => {
                #[derive(Deserialize)]
                struct Agreed {
                    plan: u64,
                }
                self.run_plan(args::<Agreed>(input)?.plan, shelf)
            }
            "backup_verify" => self.verify(&args::<Id>(input)?.id, &shelf),
            "backup_restore" => self.rebuild(&args(input)?, &shelf),
            _ => Err(Failure::new(
                Code::BadRequest,
                Path::new(name),
                "unknown command",
            )),
        }
    }

    /// Also lets go of the destination, which only one program can hold.
    fn drop_plan(&self) {
        *self.prepared().lock().unwrap() = None;
    }

    /// Runs `work` as a job. Its answer reaches the window as the `backup` of the last event.
    fn backup_job(
        &self,
        label: &'static str,
        backup: &str,
        stall: Duration,
        work: impl FnOnce(u64, &mut Worker, &Meter) -> Result<Value> + Send + 'static,
    ) -> Result<Value> {
        let (id, control) = self.new_job();
        let base = json!({ "type": "job", "id": id, "label": label, "count": 1 });
        let meter = Arc::new(Meter::new(self.clone(), control.clone(), base.clone()));
        let (app, backup) = (self.clone(), backup.to_owned());
        std::thread::spawn(move || {
            meter.tell(|_| {});
            let mut worker = Worker::new(stall).with_brake(meter.clone());
            let result = work(id, &mut worker, &meter);
            app.end_job(id);
            let (state, about) = match result {
                Ok(value) => ("done", json!({ "result": value })),
                Err(e) if e.code == Code::Cancelled => ("cancelled", json!({})),
                Err(e) => ("done", json!({ "error": e })),
            };
            let about = with(&about, json!({ "id": backup, "step": label, "job": id }));
            app.send(with(
                &base,
                json!({ "state": state, "problems": [], "created": [], "backup": about }),
            ));
        });
        answer(id)
    }

    fn make_plan(&self, input: Look, shelf: &Shelf) -> Result<Value> {
        self.drop_plan();
        let rules = parse(&shelf.text(&input.id)?)?;
        let stall = Duration::from_secs(rules.config().safety.stall_seconds);
        // Here, so a missing disk or folder is told at once.
        let dest = Destination::open(rules.config())?;
        let (app, id) = (self.clone(), input.id.clone());
        let options = Options {
            full: input.full,
            allow_mass_removal: input.allow_mass_removal,
        };
        self.backup_job("plan", &input.id, stall, move |job, worker, meter| {
            let plan = sync::plan(&rules, &dest, worker, &options, &mut |done, total| {
                meter.count(done, total);
            })?;
            let shown = summary(&plan);
            *app.prepared().lock().unwrap() = Some(Prepared {
                job,
                id,
                plan,
                rules,
                dest,
            });
            Ok(shown)
        })
    }

    /// Runs the plan that was shown, and no other.
    fn run_plan(&self, job: u64, shelf: Shelf) -> Result<Value> {
        let ready = {
            let mut prepared = self.prepared().lock().unwrap();
            prepared.take_if(|p| p.job == job)
        };
        let Some(mut ready) = ready else {
            return Err(Failure::new(
                Code::PlanGone,
                Path::new(""),
                "make a new plan",
            ));
        };
        let stall = Duration::from_secs(ready.rules.config().safety.stall_seconds);
        let id = ready.id.clone();
        self.backup_job("backup", &id, stall, move |_, worker, meter| {
            let report = meter.carry_out(&ready.plan, &ready.rules, &mut ready.dest, worker)?;
            let result = json!({
                "time": seconds(), "complete": report.is_complete(),
                "copied": report.copied, "bytes": report.copied_bytes,
                "replaced": report.replaced, "same": report.same,
                "links": report.links, "archived": report.archived, "moved": report.moved,
                "issues": issues(report.issues.iter().filter(|i| !i.kind.is_note())),
            });
            let mut last = result.clone();
            last["issues"] = result["issues"]["count"].clone();
            if let Ok(path) = shelf.file(&ready.id, "json") {
                let _ = shelf.write(&path, &last.to_string());
            }
            Ok(result)
        })
    }

    fn verify(&self, id: &str, shelf: &Shelf) -> Result<Value> {
        self.drop_plan();
        let rules = parse(&shelf.text(id)?)?;
        let dest = Destination::open(rules.config())?;
        self.backup_job("verify", id, STALL, move |_, worker, meter| {
            let report = sync::verify(&dest, worker, &mut |i, n| meter.count(i, n))?;
            Ok(json!({
                "good": report.good, "without_hash": report.without_hash,
                "issues": issues(report.issues.iter()),
            }))
        })
    }

    fn rebuild(&self, input: &Rebuild, shelf: &Shelf) -> Result<Value> {
        self.drop_plan();
        let rules = parse(&shelf.text(&input.id)?)?;
        let dest = Destination::open(rules.config())?;
        let password = input.password.as_deref();
        // Told here, before anything is made.
        let key = match password {
            Some(password) if dest.is_locked() => Some(dest.unlock(password)?),
            None if dest.is_locked() => {
                return Err(Failure::new(Code::Locked, &dest.root, "password needed"));
            }
            _ => None,
        };
        let to = path_of(&input.to)?;
        let name = format!(
            "{} - restored",
            rules.config().name.replace(['/', '\\'], "_")
        );
        let to = crate::free_name(&to.join(name));
        self.backup_job("restore", &input.id, STALL, move |_, worker, meter| {
            let report = sync::restore(&dest, &to, key, worker, &mut |i, n| meter.count(i, n))?;
            Ok(json!({
                "to": token_of(&to), "files": report.files, "links": report.links,
                "setup": report.setup,
                "issues": issues(report.issues.iter()),
            }))
        })
    }
}

/// The text, and what it says in parts. Paths are written as the window writes them.
fn edit_rules(input: &Edit) -> Result<Value> {
    let bad = |e| Failure::new(Code::BadRequest, Path::new(""), e);
    let mut text = input.text.clone();
    if let Some(rules) = &input.rules {
        let mut config: Config = serde_json::from_value(rules.clone()).map_err(bad)?;
        config.source = path_of(&config.source.to_string_lossy())?;
        if config.destination.disk.is_none() {
            config.destination.path = path_of(&config.destination.path.to_string_lossy())?;
        }
        text = change(&text, &config)?;
    }
    let rules = parse(&text)?;
    let config = rules.config();
    let mut shown = serde_json::to_value(config).map_err(bad)?;
    shown["source"] = token_of(&config.source).into();
    if config.destination.disk.is_none() {
        shown["destination"]["path"] = token_of(&config.destination.path).into();
    }
    Ok(json!({ "text": text, "rules": shown }))
}

/// Which rule decides about one file, also for rules that are not saved yet.
fn test_rules(input: &Test) -> Result<Value> {
    let rules = parse(&input.text)?;
    let source = &rules.config().source;
    let file = path_of(&input.file).unwrap_or_else(|_| PathBuf::from(&input.file));
    let rel = file.strip_prefix(source).unwrap_or(&file);
    let inside = rel
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if !inside {
        return Err(Failure::new(Code::Outside, &file, "not in the source"));
    }
    let exists = source.join(rel).symlink_metadata().is_ok();
    let decision: Decision = rules.explain(rel);
    let mut out = serde_json::to_value(&decision).unwrap_or_default();
    out["exists"] = exists.into();
    Ok(out)
}
