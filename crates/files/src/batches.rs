//! Lists of folders that are backed up together when a certain disk is connected,
//! to that disk or from it.

use pro_file_rules::{Config, Destination as Target, Rules, change, rules_for};
use pro_file_sync::{self as sync, Destination, Options, Worker, names};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::api::{App, answer};
use crate::backups::{Meter, Shelf, is_question, seconds, with};
use crate::error::{At, Code, Failure, Result};
use crate::places::disks;
use crate::{path_of, token_of, trashcan};

/// Two lists for one disk run after each other.
static TURN: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Folder {
    /// On a disk that is read from: inside that disk. Otherwise a full path.
    path: String,
    /// Its folder in the backup. Stays the same once it was given.
    #[serde(default)]
    name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DiskName {
    id: String,
    name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    name: String,
    disk: DiskName,
    /// The disk is what gets backed up. Otherwise it holds the backups.
    from_disk: bool,
    /// All of the disk, not only `folders`.
    #[serde(default)]
    whole: bool,
    /// Starts by itself when the disk is connected.
    auto: bool,
    /// Where the backups go: inside the disk, or a full path on this computer.
    place: String,
    folders: Vec<Folder>,
    /// For folders without rules of their own.
    rules: String,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct Save {
    id: Option<String>,
    #[serde(flatten)]
    batch: Batch,
}

#[derive(Deserialize)]
struct One {
    id: String,
    /// The name of a folder in the list.
    folder: String,
}

/// A folder of a list, with full paths.
struct Work {
    name: String,
    source: PathBuf,
    dest: PathBuf,
}

fn bad(path: &str, why: &str) -> Failure {
    Failure::new(Code::BadRequest, Path::new(path), why)
}

/// Where the disk is mounted now.
fn mount(id: &str) -> Option<PathBuf> {
    let disk = disks().into_iter().find(|d| d.id.as_deref() == Some(id))?;
    path_of(&disk.path?).ok()
}

/// A path as it is inside the disk, so it still fits when the disk has another place.
fn inside(token: &str, at: Option<&Path>) -> Result<String> {
    let path = PathBuf::from(names::unescape_text(token).ok_or_else(|| bad(token, "not a path"))?);
    let rel = if path.is_absolute() {
        let at = at.ok_or_else(|| Failure::new(Code::NoDisk, &path, "not connected"))?;
        let rel = path.strip_prefix(at);
        rel.map_err(|_| Failure::new(Code::OtherDisk, &path, "not on this disk"))?
    } else {
        &path
    };
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(bad(token, "not a path"));
    }
    Ok(token_of(rel))
}

fn join(at: &Path, rel: &str) -> Result<PathBuf> {
    let rel = names::unescape_text(rel).ok_or_else(|| bad(rel, "not a path"))?;
    // Joining nothing would leave a slash at the end.
    Ok(if rel.is_empty() {
        at.into()
    } else {
        at.join(rel)
    })
}

impl Batch {
    /// Gives every folder a name that is used once, and takes the mount point off paths.
    fn tidy(&mut self) -> Result<()> {
        if self.name.trim().is_empty() || self.disk.id.is_empty() {
            return Err(bad(&self.name, "name or disk is missing"));
        }
        if self.folders.is_empty() && !(self.from_disk && self.whole) {
            return Err(Failure::new(Code::NoFolder, Path::new(""), "no folders"));
        }
        Rules::new(Config::parse(&self.rules)?)?;
        let at = mount(&self.disk.id);
        if self.from_disk {
            path_of(&self.place)?;
        } else {
            self.whole = false;
            self.place = inside(&self.place, at.as_deref())?;
        }
        let mut taken: Vec<String> = Vec::new();
        for folder in &mut self.folders {
            if self.from_disk {
                folder.path = inside(&folder.path, at.as_deref())?;
            } else {
                path_of(&folder.path)?;
            }
            let own = Path::new(&folder.path).file_name();
            let own = own.unwrap_or(OsStr::new(&self.disk.name));
            let plain = match folder.name.trim() {
                "" => names::encode(own),
                name => names::encode(OsStr::new(name)),
            };
            let name = (1..)
                .map(|n| match n {
                    1 => plain.clone(),
                    n => format!("{plain}-{n}"),
                })
                .find(|name| !taken.contains(&name.to_lowercase()))
                .expect("endless");
            taken.push(name.to_lowercase());
            folder.name = name;
        }
        Ok(())
    }

    fn work(&self, at: &Path) -> Result<Vec<Work>> {
        let place = if self.from_disk {
            path_of(&self.place)?
        } else {
            join(at, &self.place)?
        };
        if self.from_disk && self.whole {
            let name = names::encode(OsStr::new(&self.disk.name));
            return Ok(vec![Work {
                source: at.into(),
                dest: place.join(&name),
                name,
            }]);
        }
        let one = |folder: &Folder| {
            Ok(Work {
                source: if self.from_disk {
                    join(at, &folder.path)?
                } else {
                    path_of(&folder.path)?
                },
                dest: place.join(&folder.name),
                name: folder.name.clone(),
            })
        };
        self.folders.iter().map(one).collect()
    }

    /// The rules for one folder, and whether they are its own.
    fn rules_of(
        &self,
        work: &Work,
        at: &Path,
        saved: &[(String, Config)],
    ) -> Result<(Config, bool)> {
        let own = saved.iter().find(|(_, c)| c.source == work.source);
        let mut config = match own {
            Some((_, config)) => config.clone(),
            None => Config::parse(&self.rules)?,
        };
        let stays = own.is_some()
            && (self.from_disk
                || Destination::look(&config).is_ok_and(|(root, _)| root.starts_with(at)));
        if !stays {
            config.name.clone_from(&work.name);
            config.source.clone_from(&work.source);
            config.destination = Target {
                disk: None,
                path: work.dest.clone(),
            };
        }
        Ok((config, own.is_some()))
    }
}

/// The lists are kept beside the backups.
struct Lists(Shelf);

impl Lists {
    fn open() -> Self {
        Self(Shelf::named("lists"))
    }

    fn read(&self, id: &str) -> Result<Batch> {
        let file = self.0.file(id, "json")?;
        let text = fs::read_to_string(&file).at(&file)?;
        serde_json::from_str(&text).map_err(|e| Failure::new(Code::BadRules, &file, e))
    }

    fn save(&self, id: Option<String>, mut batch: Batch) -> Result<String> {
        batch.tidy()?;
        let id = id.unwrap_or_else(|| self.0.free_id(&batch.name, "json"));
        let text = serde_json::to_string_pretty(&batch).unwrap_or_default();
        self.0.write(&self.0.file(&id, "json")?, &text)?;
        Ok(id)
    }

    fn all(&self) -> Vec<Value> {
        let saved = saved_rules();
        let one = |id: String| {
            let last = self.0.file(&id, "last").ok();
            let last = last.and_then(|file| fs::read_to_string(file).ok());
            let last: Option<Value> = last.and_then(|text| serde_json::from_str(&text).ok());
            let batch = match self.read(&id) {
                Ok(batch) => batch,
                Err(problem) => return json!({ "id": id, "name": id, "problem": problem }),
            };
            let at = mount(&batch.disk.id);
            let own: Vec<String> = at
                .as_deref()
                .and_then(|at| batch.work(at).ok())
                .into_iter()
                .flatten()
                .filter(|w| saved.iter().any(|(_, c)| c.source == w.source))
                .map(|w| w.name)
                .collect();
            let base = serde_json::to_value(&batch).unwrap_or_default();
            let more =
                json!({ "id": id, "at": at.as_deref().map(token_of), "own": own, "last": last });
            with(&base, more)
        };
        self.0.ids("json").into_iter().map(one).collect()
    }
}

/// The backups that can be read, each with its id.
fn saved_rules() -> Vec<(String, Config)> {
    let shelf = Shelf::open();
    let read = |id: String| {
        let config = Config::parse(&shelf.text(&id).ok()?).ok()?;
        Some((id, config))
    };
    shelf.ids("toml").into_iter().filter_map(read).collect()
}

/// One folder of a list. Whatever goes wrong here does not stop the others.
fn back_up(config: Config, options: &Options, meter: &Arc<Meter>) -> Result<Value> {
    let rules = Arc::new(Rules::new(config)?);
    Destination::create(rules.config())?;
    let mut dest = Destination::open(rules.config())?;
    let stall = Duration::from_secs(rules.config().safety.stall_seconds);
    let mut worker = Worker::new(stall).with_brake(meter.clone());
    let plan = sync::plan(&rules, &dest, &mut worker, options, &mut |done, total| {
        meter.count(done, total);
    })?;
    let questions = plan.issues.iter().filter(|i| is_question(i)).count();
    // Notes, such as that both are on one disk, need nobody's attention.
    let left = |i: &&sync::Issue| !i.kind.is_note() && !is_question(i);
    let notes = plan.issues.iter().filter(left).count();
    let about = json!({ "questions": questions, "issues": notes, "copied": 0, "bytes": 0 });
    if let Some(blocked) = &plan.blocked {
        return Ok(with(&about, json!({ "blocked": blocked })));
    }
    if plan.is_up_to_date() {
        return Ok(about);
    }
    let report = meter.carry_out(&plan, &rules, &mut dest, &mut worker)?;
    Ok(json!({
        "questions": questions, "issues": report.issues.iter().filter(left).count(),
        "copied": report.copied, "bytes": report.copied_bytes, "moved": report.moved,
    }))
}

impl App {
    pub(crate) fn batch(&self, name: &str, input: Value) -> Result<Value> {
        fn args<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
            serde_json::from_value(value)
                .map_err(|e| Failure::new(Code::BadRequest, Path::new(""), e))
        }
        let lists = Lists::open();
        match name {
            "batch_list" => answer(lists.all()),
            // General rules to start from. The paths in them are never used.
            "batch_rules" => {
                let any = std::env::temp_dir();
                answer(rules_for("list", &any, &any))
            }
            "batch_save" => {
                let save: Save = args(input)?;
                answer(lists.save(save.id, save.batch)?)
            }
            "batch_remove" => {
                let id = args::<Id>(input)?.id;
                trashcan::put(&[lists.0.file(&id, "json")?])?;
                let _ = fs::remove_file(lists.0.file(&id, "last")?);
                Ok(Value::Null)
            }
            "batch_run" => self.run_batch(args::<Id>(input)?.id, lists),
            "batch_own" => own_rules(&args(input)?, &lists),
            _ => Err(bad(name, "unknown command")),
        }
    }

    fn run_batch(&self, id: String, lists: Lists) -> Result<Value> {
        let batch = lists.read(&id)?;
        // Here, so a missing disk is told at once.
        if mount(&batch.disk.id).is_none() {
            return Err(Failure::new(Code::NoDisk, Path::new(""), &batch.disk.name));
        }
        let (job, control) = self.new_job();
        let app = self.clone();
        std::thread::spawn(move || {
            let base = json!({ "type": "job", "id": job, "label": "list", "count": 1 });
            let meter = |n: usize| {
                let base = with(&base, json!({ "count": n }));
                Arc::new(Meter::new(app.clone(), control.clone(), base))
            };
            meter(1).tell(|_| {});
            let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
            let mut results = Vec::new();
            let mut cancelled = false;
            let mut failed = None;
            let folders = match mount(&batch.disk.id) {
                Some(at) => batch.work(&at).map(|work| (at, work)),
                None => Err(Failure::new(Code::NoDisk, Path::new(""), &batch.disk.name)),
            };
            match folders {
                Err(error) => failed = Some(error),
                Ok((at, folders)) => {
                    let saved = saved_rules();
                    let options = Options {
                        full: false,
                        allow_mass_removal: false,
                    };
                    for (i, work) in folders.iter().enumerate() {
                        if control.check().is_err() {
                            cancelled = true;
                            break;
                        }
                        let mut own = false;
                        let result = if mount(&batch.disk.id).as_ref() == Some(&at) {
                            batch
                                .rules_of(work, &at, &saved)
                                .and_then(|(config, is_own)| {
                                    own = is_own;
                                    back_up(config, &options, &meter(i + 1))
                                })
                        } else {
                            Err(Failure::new(Code::DiskLost, &at, "unplugged"))
                        };
                        let about = match result {
                            Ok(about) => about,
                            Err(e) if e.code == Code::Cancelled => {
                                cancelled = true;
                                break;
                            }
                            Err(error) => json!({ "error": error }),
                        };
                        let who = json!({ "name": work.name, "path": token_of(&work.source), "own": own });
                        results.push(with(&who, about));
                    }
                }
            }
            drop(turn);
            app.end_job(job);
            let last = json!({ "time": seconds(), "cancelled": cancelled, "folders": results });
            if failed.is_none()
                && let Ok(file) = lists.0.file(&id, "last")
            {
                let _ = lists.0.write(&file, &last.to_string());
            }
            let about = with(
                &last,
                json!({ "id": id, "name": batch.name, "error": failed }),
            );
            app.send(with(
                &base,
                json!({
                    "state": if cancelled { "cancelled" } else { "done" },
                    "problems": [], "created": [], "batch": about,
                }),
            ));
        });
        answer(job)
    }
}

/// The backup with this folder's own rules. Made from the general ones when there is none.
fn own_rules(input: &One, lists: &Lists) -> Result<Value> {
    let batch = lists.read(&input.id)?;
    let at = mount(&batch.disk.id)
        .ok_or_else(|| Failure::new(Code::NoDisk, Path::new(""), &batch.disk.name))?;
    let work = batch
        .work(&at)?
        .into_iter()
        .find(|w| w.name == input.folder);
    let work = work.ok_or_else(|| bad(&input.folder, "not in the list"))?;
    let saved = saved_rules();
    if let Some((id, config)) = saved.iter().find(|(_, c)| c.source == work.source) {
        return answer(json!({ "id": id, "name": config.name }));
    }
    let (config, _) = batch.rules_of(&work, &at, &saved)?;
    Destination::create(&config)?;
    let id = Shelf::open().save(None, &change(&batch.rules, &config)?)?;
    answer(json!({ "id": id, "name": config.name }))
}
