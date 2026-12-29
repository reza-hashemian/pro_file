#![cfg(target_os = "linux")]

use pro_file_files::*;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

/// All tests share one private trash, so the real one is never touched.
static TRASH: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
    let dir = tempfile::tempdir_in(base()).unwrap();
    // SAFETY: every test goes through here before it starts any thread that reads the environment.
    unsafe {
        std::env::set_var("XDG_DATA_HOME", dir.path());
        // The real list of backups must not change either.
        std::env::set_var("XDG_CONFIG_HOME", dir.path().join("config"));
    }
    dir
});

fn base() -> PathBuf {
    std::env::var_os("PRO_FILE_TEST_DIR").map_or_else(std::env::temp_dir, PathBuf::from)
}

struct Lab {
    dir: tempfile::TempDir,
    app: App,
    events: mpsc::Receiver<Value>,
}

impl Lab {
    fn new() -> Self {
        LazyLock::force(&TRASH);
        let dir = tempfile::Builder::new()
            .prefix("pro-file [02] پوشه ")
            .tempdir_in(base())
            .unwrap();
        let (send, events) = mpsc::channel();
        let send = std::sync::Mutex::new(send);
        let app = App::new(dir.path().join(".cache"), move |event| {
            let _ = send.lock().unwrap().send(event);
        });
        Self { dir, app, events }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn token(&self, rel: &str) -> String {
        token_of(&self.path(rel))
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    fn has(&self, rel: &str) -> bool {
        self.path(rel).symlink_metadata().is_ok()
    }

    fn call(&self, name: &str, input: Value) -> Value {
        self.app
            .call(name, input)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    fn fails(&self, name: &str, input: Value) -> Code {
        self.app.call(name, input).unwrap_err().code
    }

    fn finish(&self) -> Value {
        loop {
            let event = self.events.recv_timeout(Duration::from_secs(10)).unwrap();
            if event["type"] == "job" && event["state"] != "running" {
                return event;
            }
        }
    }

    fn transfer(&self, from: &str, to: &str, copy: bool, on_conflict: &str) -> Value {
        self.call(
            "transfer",
            json!({ "paths": [self.token(from)], "to": self.token(to), "copy": copy, "on_conflict": on_conflict }),
        );
        self.finish()
    }
}

fn mkfifo(path: &Path) {
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
}

fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.file_name().as_bytes().ends_with(b".part") {
            found.push(entry.path());
        }
        if entry.file_type().unwrap().is_dir() {
            found.extend(leftovers(&entry.path()));
        }
    }
    found
}

#[test]
fn copying_a_tree() {
    let lab = Lab::new();
    lab.write("a/run.sh", "echo");
    lab.write("a/deep/x.txt", "x");
    fs::set_permissions(lab.path("a/run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
    symlink("..", lab.path("a/loop")).unwrap();
    symlink("nowhere", lab.path("a/broken")).unwrap();
    mkfifo(&lab.path("a/pipe"));
    fs::create_dir(lab.path("to")).unwrap();
    let end = lab.transfer("a", "to", true, "keep");
    let problems = end["problems"].as_array().unwrap();
    assert_eq!(
        (problems.len(), &problems[0]["code"]),
        (1, &json!("special"))
    );
    assert_eq!(lab.read("to/a/deep/x.txt"), "x");
    assert_eq!(lab.read("a/deep/x.txt"), "x");
    assert_eq!(
        fs::read_link(lab.path("to/a/loop")).unwrap(),
        Path::new("..")
    );
    let meta = |rel| lab.path(rel).metadata().unwrap();
    assert_eq!(
        meta("a/run.sh").modified().unwrap(),
        meta("to/a/run.sh").modified().unwrap()
    );
    assert_eq!(
        meta("a/run.sh").mode_bits(),
        meta("to/a/run.sh").mode_bits()
    );
    assert!(leftovers(lab.dir.path()).is_empty());
}

trait ModeBits {
    fn mode_bits(&self) -> u32;
}
impl ModeBits for fs::Metadata {
    fn mode_bits(&self) -> u32 {
        self.permissions().mode() & 0o777
    }
}

#[test]
fn nothing_is_ever_overwritten() {
    let lab = Lab::new();
    lab.write("one/a.txt", "new");
    lab.write("two/a.txt", "old");
    lab.transfer("one/a.txt", "two", true, "keep");
    assert_eq!(
        (lab.read("two/a.txt"), lab.read("two/a (2).txt")),
        ("old".into(), "new".into())
    );
    assert!(lab.call("transfer", json!({ "paths": [lab.token("one/a.txt")], "to": lab.token("two"), "copy": true, "on_conflict": "skip" })).is_null());
    // Copying next to the original makes a second one.
    lab.transfer("two/a.txt", "two", true, "replace");
    assert_eq!(lab.read("two/a (3).txt"), "old");
    assert_eq!(
        lab.fails(
            "rename",
            json!({ "path": lab.token("two/a (2).txt"), "name": "a.txt" })
        ),
        Code::Exists
    );

    let direct = Transfer {
        items: vec![(lab.path("one/a.txt"), lab.path("two/a.txt"))],
        copy: false,
    };
    let outcome = direct.run(&Control::default(), &mut |_| {});
    assert_eq!(outcome.problems[0].code, Code::Exists);
    assert_eq!(
        (lab.read("one/a.txt"), lab.read("two/a.txt")),
        ("new".into(), "old".into())
    );
}

#[test]
fn replacing_can_be_undone() {
    let lab = Lab::new();
    lab.write("one/a.txt", "new");
    lab.write("two/a.txt", "old");
    let ask = json!({ "paths": [lab.token("one/a.txt")], "to": lab.token("two") });
    assert_eq!(lab.call("conflicts", ask)["names"], json!(["a.txt"]));
    lab.transfer("one/a.txt", "two", false, "replace");
    assert_eq!(lab.read("two/a.txt"), "new");
    assert!(!lab.has("one/a.txt"));
    assert_eq!(lab.call("undo", json!({}))["label"], "move");
    assert_eq!(
        (lab.read("one/a.txt"), lab.read("two/a.txt")),
        ("new".into(), "old".into())
    );
    assert!(lab.call("undo", json!({})).is_null());
}

#[test]
fn small_steps_can_be_undone() {
    let lab = Lab::new();
    lab.write("a.txt", "a");
    let made = lab.call("new_folder", json!({ "path": lab.token(""), "name": "نو" }));
    assert_eq!(made, json!(lab.token("نو")));
    lab.call(
        "rename",
        json!({ "path": lab.token("a.txt"), "name": "ب.txt" }),
    );
    lab.call("trash", json!({ "paths": [lab.token("ب.txt")] }));
    assert!(!lab.has("ب.txt"));
    lab.call("undo", json!({}));
    assert_eq!(lab.read("ب.txt"), "a");
    lab.call("undo", json!({}));
    assert_eq!(lab.read("a.txt"), "a");
    lab.call("undo", json!({}));
    assert!(!lab.has("نو"));
}

#[test]
fn trash_can_be_listed_restored_and_emptied() {
    let lab = Lab::new();
    lab.write("x/keep.txt", "k");
    lab.write("x/lose.txt", "l");
    lab.call(
        "trash",
        json!({ "paths": [lab.token("x/keep.txt"), lab.token("x/lose.txt")] }),
    );
    let mine = || -> Vec<(String, String)> {
        let all = lab.call("trash_list", json!({}));
        let from = lab.path("x").to_string_lossy().into_owned();
        let ours = |i: &&Value| i["from"] == json!(from);
        let pair = |i: &Value| {
            (
                i["name"].as_str().unwrap().into(),
                i["id"].as_str().unwrap().into(),
            )
        };
        all.as_array()
            .unwrap()
            .iter()
            .filter(ours)
            .map(pair)
            .collect()
    };
    let id = |name: &str| mine().into_iter().find(|i| i.0 == name).unwrap().1;
    lab.call("trash_restore", json!({ "ids": [id("keep.txt")] }));
    assert_eq!(lab.read("x/keep.txt"), "k");
    lab.call("trash_purge", json!({ "ids": [id("lose.txt")] }));
    assert!(mine().is_empty());
}

/// /dev/shm is another file system, so a move there really copies.
#[test]
fn moving_to_another_disk() {
    let lab = Lab::new();
    let other = tempfile::tempdir_in("/dev/shm").unwrap();
    lab.write("clean/b/c.txt", "c");
    symlink("b/c.txt", lab.path("clean/link")).unwrap();
    lab.write("odd/d.txt", "d");
    mkfifo(&lab.path("odd/pipe"));
    let to = token_of(other.path());
    lab.call(
        "transfer",
        json!({ "paths": [lab.token("clean"), lab.token("odd")], "to": to, "copy": false }),
    );
    let end = lab.finish();
    assert!(!lab.has("clean"));
    assert_eq!(
        fs::read_to_string(other.path().join("clean/link")).unwrap(),
        "c"
    );
    // Something was not copied, so nothing of the original is removed.
    assert_eq!(lab.read("odd/d.txt"), "d");
    let codes: Vec<_> = end["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["code"].clone())
        .collect();
    assert_eq!(codes, [json!("special"), json!("original-kept")]);
    lab.call("undo", json!({}));
    assert_eq!(lab.read("clean/b/c.txt"), "c");
    assert!(!other.path().join("clean").exists());
}

#[test]
fn pause_and_cancel() {
    let lab = Lab::new();
    lab.write("big/small.txt", "s");
    fs::write(lab.path("big/z.bin"), vec![1; 40 << 20]).unwrap();
    let transfer = Transfer {
        items: vec![(lab.path("big"), lab.path("copy"))],
        copy: true,
    };
    let control = Control::default();
    let mut paused = Duration::ZERO;
    let mut calls = 0;
    std::thread::scope(|scope| {
        let outcome = transfer.run(&control, &mut |_| {
            calls += 1;
            if calls == 1 {
                control.pause();
                scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    control.resume();
                });
                paused = Instant::now().elapsed();
            } else {
                control.cancel();
            }
        });
        assert!(outcome.cancelled && outcome.done.is_empty());
    });
    assert!(!lab.has("copy") && lab.has("big/z.bin"));
}

#[test]
fn a_folder_cannot_go_into_itself() {
    let lab = Lab::new();
    lab.write("a/b/c.txt", "c");
    symlink("a/b", lab.path("shortcut")).unwrap();
    for to in ["a", "a/b", "shortcut"] {
        let input = json!({ "paths": [lab.token("a")], "to": lab.token(to), "copy": true });
        assert_eq!(lab.fails("transfer", input), Code::IntoItself, "{to}");
    }
}

#[test]
fn names() {
    let lab = Lab::new();
    lab.write("a.txt", "a");
    let rename = |name: &str| json!({ "path": lab.token("a.txt"), "name": name });
    for bad in ["", ".", "..", "x/y", "../x"] {
        assert_eq!(lab.fails("rename", rename(bad)), Code::InvalidName, "{bad}");
    }
    assert_eq!(lab.call("rename", rename("a: b.txt"))["portable"], false);
    lab.call("undo", json!({}));
    assert_eq!(lab.call("rename", rename("A.txt"))["portable"], true);
    assert_eq!(lab.read("A.txt"), "a");
    assert_eq!(
        lab.fails("list", json!({ "path": "relative" })),
        Code::BadRequest
    );
}

#[test]
fn names_that_are_not_text_still_work() {
    let lab = Lab::new();
    let odd = lab.dir.path().join(OsStr::from_bytes(b"100%25 \xff.txt"));
    if fs::write(&odd, "odd").is_err() {
        return; // NTFS stores only valid text.
    }
    let items = lab.call("list", json!({ "path": lab.token("") }));
    let token = items["items"][0]["path"].clone();
    assert_eq!(path_of(token.as_str().unwrap()).unwrap(), odd);
    assert_eq!(lab.call("text", json!({ "path": token }))["text"], "odd");
    lab.call("rename", json!({ "path": token, "name": "fine.txt" }));
    assert_eq!(lab.read("fine.txt"), "odd");
}

#[test]
fn search_reaches_everything_once() {
    let lab = Lab::new();
    lab.write("app/package.json", "");
    lab.write("app/node_modules/کتاب.js", "");
    lab.write("deep/er/كتاب من.txt", "");
    lab.write("کتاب‌ها/x", "");
    symlink("..", lab.path("deep/loop")).unwrap();
    let find = json!({ "path": lab.token(""), "text": "کتاب", "id": 1 });
    assert_eq!(lab.call("search", find)["limited"], false);
    let mut names: Vec<String> = lab
        .events
        .try_iter()
        .filter(|e| e["type"] == "found")
        .flat_map(|e| e["items"].as_array().unwrap().clone())
        .map(|i| i["name"].as_str().unwrap().into())
        .collect();
    names.sort();
    assert_eq!(names, ["كتاب من.txt", "کتاب‌ها"]);
}

#[test]
fn changes_are_noticed() {
    let lab = Lab::new();
    lab.write("seen/a", "");
    lab.call("watch", json!({ "paths": [lab.token("seen")] }));
    lab.write("seen/b", "");
    let event = lab.events.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        event,
        json!({ "type": "changed", "paths": [lab.token("seen")] })
    );
}

#[test]
fn a_huge_folder_lists_quickly() {
    let lab = Lab::new();
    fs::create_dir(lab.path("many")).unwrap();
    let count = 5_000;
    let fill = || {
        for i in 0..count {
            fs::File::create(lab.path(&format!("many/فایل {i}.txt"))).unwrap();
        }
    };
    fill();
    let started = Instant::now();
    let listed = lab.call("list", json!({ "path": lab.token("many") }));
    let took = started.elapsed();
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), count);
    assert_eq!(
        (&items[2]["name"], &items[10]["name"]),
        (&json!("فایل 2.txt"), &json!("فایل 10.txt"))
    );
    println!("{count} files in {took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");

    // On NTFS a single pass leaves files behind.
    lab.call("delete", json!({ "paths": [lab.token("many")] }));
    assert!(!lab.has("many"));

    fs::create_dir(lab.path("many")).unwrap();
    fill();
    lab.call("trash", json!({ "paths": [lab.token("many")] }));
    let listed = lab.call("trash_list", json!({}));
    let here = json!(lab.dir.path().to_string_lossy());
    let mine = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["from"] == here);
    lab.call("trash_purge", json!({ "ids": [mine.unwrap()["id"]] }));
}

impl Lab {
    fn ok(&self, name: &str, input: Value) -> Value {
        let result = self.app.call(name, input);
        result.unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    fn code(&self, name: &str, input: Value) -> Code {
        self.app.call(name, input).unwrap_err().code
    }

    /// The `backup` part of the event that ends a job.
    fn ended(&self, job: &Value) -> Value {
        let end = self
            .events
            .iter()
            .find(|e| e["type"] == "job" && e["id"] == *job && e["state"] != "running");
        end.unwrap()["backup"].clone()
    }

    fn new_backup(&self, name: &str) -> String {
        let text = self.ok(
            "backup_draft",
            json!({ "name": name, "source": self.token("work"), "to": self.token("disk/copy") }),
        );
        let id = self.ok("backup_save", json!({ "id": null, "text": text }));
        id.as_str().unwrap().to_owned()
    }
}

#[test]
fn a_backup_from_the_window() {
    let lab = Lab::new();
    lab.write("work/app/package.json", "{}");
    lab.write("work/app/node_modules/x.js", "x");
    lab.write("work/app/.gitignore", ".env\n*.log\n");
    lab.write("work/app/.env", "KEY");
    lab.write("work/app/a.log", "log");
    lab.write("work/سلام.txt", "سلام");
    let id = lab.new_backup("a window/backup");
    assert_eq!(id, "a-window-backup");

    let mine = |lab: &Lab| {
        let all = lab.ok("backup_list", json!({}));
        let all = all.as_array().unwrap();
        all.iter().find(|b| b["id"] == id).unwrap().clone()
    };
    assert_eq!(mine(&lab)["ready"], false);
    assert_eq!(lab.code("backup_plan", json!({ "id": id })), Code::NotReady);
    assert!(!lab.path("disk").exists(), "nothing is made before asking");
    lab.ok("backup_prepare", json!({ "id": id }));
    assert_eq!(mine(&lab)["ready"], true);

    let job = lab.ok("backup_plan", json!({ "id": id }));
    let plan = lab.ended(&job)["result"].clone();
    assert_eq!(plan["files"], 4, "{plan}");
    let rules: Vec<&str> = plan["left_out"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["why"]["rule"].as_str().unwrap())
        .collect();
    assert!(
        rules.contains(&"rebuildable") && rules.contains(&"ignore-file"),
        "{plan}"
    );
    assert!(!lab.path("disk/copy/app").exists(), "a plan copies nothing");

    let run = lab.ok("backup_run", json!({ "plan": job }));
    let report = lab.ended(&run)["result"].clone();
    assert_eq!(
        (&report["copied"], &report["complete"]),
        (&json!(4), &json!(true)),
        "{report}"
    );
    assert_eq!(
        fs::read_to_string(lab.path("disk/copy/سلام.txt")).unwrap(),
        "سلام"
    );
    assert!(!lab.path("disk/copy/app/node_modules").exists());
    assert_eq!(mine(&lab)["last"]["copied"], 4);
    // One plan runs once.
    assert_eq!(
        lab.code("backup_run", json!({ "plan": job })),
        Code::PlanGone
    );

    fs::write(lab.path("disk/copy/سلام.txt"), "????????").unwrap();
    let job = lab.ok("backup_verify", json!({ "id": id }));
    let found = lab.ended(&job)["result"].clone();
    assert_eq!(
        (&found["good"], &found["issues"]["list"][0]["kind"]),
        (&json!(3), &json!("damaged"))
    );

    fs::create_dir(lab.path("back")).unwrap();
    let job = lab.ok(
        "backup_restore",
        json!({ "id": id, "to": lab.token("back") }),
    );
    let result = lab.ended(&job)["result"].clone();
    assert_eq!(result["files"], 4);
    let to = path_of(result["to"].as_str().unwrap()).unwrap();
    assert_eq!(fs::read_to_string(to.join("app/.env")).unwrap(), "KEY");

    lab.ok("backup_remove", json!({ "id": id }));
    assert!(lab.path("disk/copy/app/.env").exists(), "the copies stay");
}

#[test]
fn a_plan_that_is_dropped_or_outdated_never_runs() {
    let lab = Lab::new();
    lab.write("work/a.txt", "a");
    let id = lab.new_backup("dropped");
    lab.ok("backup_prepare", json!({ "id": id }));
    for forget in ["drop", "save"] {
        let job = lab.ok("backup_plan", json!({ "id": id }));
        assert_eq!(lab.ended(&job)["result"]["files"], 1);
        let text = lab.ok("backup_text", json!({ "id": id }));
        lab.ok(
            &format!("backup_{forget}"),
            json!({ "id": id, "text": text }),
        );
        assert_eq!(
            lab.code("backup_run", json!({ "plan": job })),
            Code::PlanGone
        );
    }
    assert!(!lab.path("disk/copy/a.txt").exists());
}

#[test]
fn rules_are_checked_and_tested_before_saving() {
    let lab = Lab::new();
    lab.write("work/.gitignore", "*.log\n");
    lab.write("work/a.log", "x");
    let text = lab.ok(
        "backup_draft",
        json!({ "name": "t", "source": lab.token("work"), "to": lab.token("copy") }),
    );
    let text = text.as_str().unwrap();
    let test = |file: &str| {
        lab.app
            .call("backup_test", json!({ "text": text, "file": file }))
    };
    let left_out = test("a.log").unwrap();
    assert_eq!(
        (&left_out["decision"], &left_out["why"]["pattern"]),
        (&json!("exclude"), &json!("*.log"))
    );
    // A full path means the same, and a file does not have to exist.
    assert_eq!(test(&lab.token("work/a.log")).unwrap(), left_out);
    assert_eq!(test("new/b.py").unwrap()["method"], "hash");
    assert_eq!(test("new/b.py").unwrap()["exists"], false);
    for outside in ["../secret", "/etc/passwd"] {
        assert_eq!(test(outside).unwrap_err().code, Code::Outside);
    }

    let wrong = text.replace("gitignore ", "gitingore ");
    let failure = lab
        .app
        .call("backup_save", json!({ "id": null, "text": wrong }))
        .unwrap_err();
    assert_eq!(failure.code, Code::BadRules);
    assert!(failure.detail.contains("gitingore"), "{failure:?}");
    for id in ["../x", "", ".x", "a/b"] {
        assert_eq!(
            lab.code("backup_text", json!({ "id": id })),
            Code::BadRequest
        );
    }
}

#[test]
fn what_fills_a_folder() {
    let lab = Lab::new();
    lab.write("work/big/a.bin", &"x".repeat(300_000));
    lab.write("work/small.txt", "x");
    fs::hard_link(lab.path("work/big/a.bin"), lab.path("work/big/same.bin")).unwrap();
    symlink(lab.path("work"), lab.path("work/big/loop")).unwrap();
    let ask = json!({ "path": lab.token("work"), "id": 1 });
    let found = lab.ok("look_space", ask);
    assert_eq!(found["items"][0]["item"]["name"], "big", "{found}");
    let bytes = found["items"][0]["bytes"].as_u64().unwrap();
    assert!(
        (300_000..500_000).contains(&bytes),
        "counted twice: {bytes}"
    );
    assert_eq!(found["complete"], true);
}

#[test]
fn only_rebuildable_folders_can_be_cleaned() {
    let lab = Lab::new();
    lab.write("work/app/package.json", "{}");
    lab.write("work/app/node_modules/x/i.js", "x");
    lab.write("work/target/my-notes.txt", "mine");
    lab.write("work/py/main.py", "x");
    lab.write("work/py/.venv/pyvenv.cfg", "");
    lab.write(
        "work/py/.venv/lib/python3.13/site-packages/Django-5.2.dist-info/METADATA",
        "x",
    );
    let found = lab.ok(
        "look_leftovers",
        json!({ "path": lab.token("work"), "id": 1 }),
    );
    let items = found["items"].as_array().unwrap();
    let mut kinds: Vec<_> = items.iter().map(|i| i["kind"].as_str().unwrap()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["node", "python-venv"], "{found}");
    let venv = items.iter().find(|i| i["kind"] == "python-venv").unwrap();
    assert_eq!(venv["unlisted"], true);
    assert!(venv["used"].as_i64().unwrap() > 0);

    let bad = json!({ "paths": [lab.token("work/target")] });
    assert_eq!(lab.code("look_remove", bad), Code::BadRequest);
    // A link with the right name is not the folder itself.
    fs::create_dir_all(lab.path("other")).unwrap();
    lab.write("other/package.json", "{}");
    symlink(
        lab.path("work/app/node_modules"),
        lab.path("other/node_modules"),
    )
    .unwrap();
    let link = json!({ "paths": [lab.token("other/node_modules")] });
    assert_eq!(lab.code("look_remove", link), Code::BadRequest);
    assert!(lab.path("work/target/my-notes.txt").exists());

    let paths: Vec<_> = items.iter().map(|i| &i["path"]).collect();
    let done = lab.ok("look_remove", json!({ "paths": paths }));
    assert_eq!(done["saved"].as_array().unwrap().len(), 1);
    assert!(!lab.path("work/py/.venv").exists() && !lab.path("work/app/node_modules").exists());
    assert!(lab.path("work/py/main.py").exists() && lab.path("work/app/package.json").exists());
    let list = fs::read_to_string(lab.path("work/py/requirements.txt")).unwrap();
    assert_eq!(list, "Django==5.2\n");
}

#[test]
fn duplicates_are_compared_to_the_last_byte() {
    let lab = Lab::new();
    // Same size, same start, middle and end; only one byte elsewhere differs.
    let mut text = "x".repeat(200_000);
    lab.write("work/one.bin", &text);
    lab.write("work/deep/two.bin", &text);
    text.replace_range(50_000..50_001, "y");
    lab.write("work/almost.bin", &text);
    fs::hard_link(lab.path("work/one.bin"), lab.path("work/alias.bin")).unwrap();
    lab.write("work/empty1", "");
    lab.write("work/empty2", "");
    let found = lab.ok("look_twins", json!({ "path": lab.token("work"), "id": 1 }));
    assert_eq!(found["count"], 1, "{found}");
    let items = found["groups"][0]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "a second name is not a copy: {found}");
    assert!(items.iter().any(|i| i["name"] == "two.bin"));
}

#[test]
fn git_projects_show_what_is_not_saved() {
    let lab = Lab::new();
    lab.write("work/project/a.txt", "a");
    lab.write("work/plain/a.txt", "a");
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        command
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .arg("-C");
        let done = command
            .arg(lab.path("work/project"))
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    let state = || {
        let all = lab.ok("look_git", json!({ "path": lab.token("work") }));
        assert_eq!(all.as_object().unwrap().len(), 1, "{all}");
        all[lab.token("work/project")].clone()
    };
    assert_eq!(
        state(),
        json!({ "branch": "main", "changed": 1, "ahead": null })
    );
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "x"]);
    assert_eq!(state()["changed"], 0);

    // Opening a folder must never run what a repository asks for.
    git(&["config", "core.fsmonitor", "touch ran; false"]);
    let all = lab.ok("look_git", json!({ "path": lab.token("work") }));
    assert_eq!(all, json!({}));
    assert!(!lab.path("work/project/ran").exists());
}

#[test]
fn a_backup_asks_about_files_nothing_can_make_again() {
    let lab = Lab::new();
    lab.write("work/.gitignore", "*.db\n");
    lab.write("work/notes.db", "mine");
    lab.write("work/[02]/junk.db", "junk");
    lab.write("work/web/package.json", "{}");
    let id = lab.new_backup("asks");
    lab.ok("backup_prepare", json!({ "id": id }));
    let plan = || {
        let job = lab.ok("backup_plan", json!({ "id": id }));
        (job.clone(), lab.ended(&job)["result"].clone())
    };
    let (old, first) = plan();
    assert_eq!(first["questions"], json!(["[02]/junk.db", "notes.db"]));
    lab.ok(
        "backup_decide",
        json!({ "id": id, "keep": ["notes.db"], "drop": ["[02]/junk.db"] }),
    );
    assert_eq!(
        lab.code("backup_run", json!({ "plan": old })),
        Code::PlanGone
    );
    let (job, second) = plan();
    assert_eq!(second["questions"], json!([]), "{second}");
    let run = lab.ok("backup_run", json!({ "plan": job }));
    assert_eq!(lab.ended(&run)["result"]["complete"], true);
    assert!(lab.path("disk/copy/notes.db").exists());
    assert!(!lab.path("disk/copy/[02]/junk.db").exists());

    fs::rename(lab.path("work/notes.db"), lab.path("work/kept.sqlite")).unwrap();
    assert_eq!(plan().1["moved"], 1);
    fs::create_dir(lab.path("back")).unwrap();
    let to = lab.token("back");
    let job = lab.ok("backup_restore", json!({ "id": id, "to": to }));
    let setup = lab.ended(&job)["result"]["setup"].clone();
    assert_eq!(
        setup,
        json!([{ "folder": "web", "command": "npm install" }])
    );
}

#[test]
fn tags_follow_a_file_and_can_be_found() {
    let lab = Lab::new();
    lab.write("work/a.txt", "a");
    lab.write("work/b.txt", "b");
    lab.write("else/x", "x");
    let tag = |name: &str, color: &str, on: bool| {
        let input = json!({ "paths": [lab.token(name)], "color": color, "on": on });
        lab.app.call("tag", input).map_err(|e| e.code)
    };
    if tag("work/a.txt", "red", true) == Err(Code::NoTags) {
        return; // Not on this disk.
    }
    tag("work/a.txt", "blue", true).unwrap();
    assert_eq!(tag("work/a.txt", "pink", true), Err(Code::BadRequest));
    let tagged = |color: &str| -> Vec<String> {
        let found = lab.ok("tagged", json!({ "color": color }));
        let mine = |p: &&str| p.contains(lab.token("").trim_end_matches('/'));
        let all = found.as_array().unwrap().iter();
        let all = all.map(|i| i["path"].as_str().unwrap());
        all.filter(mine).map(str::to_owned).collect()
    };
    assert_eq!(tagged("red"), [lab.token("work/a.txt")]);
    assert!(tagged("green").is_empty());

    lab.transfer("work/a.txt", "else", false, "keep");
    assert!(tagged("red").is_empty(), "nobody looked there yet");
    lab.transfer("else/a.txt", "work", true, "keep");
    for folder in ["else", "work"] {
        let list = lab.ok("list", json!({ "path": lab.token(folder) }));
        let items = list["items"].as_array().unwrap();
        let a = items.iter().find(|i| i["name"] == "a.txt").unwrap();
        assert_eq!(a["tags"], json!(["red", "blue"]), "{folder}");
        let other = items.iter().find(|i| i["name"] != "a.txt").unwrap();
        assert_eq!(other.get("tags"), None);
    }
    assert_eq!(tagged("red").len(), 2);
    tag("else/a.txt", "red", false).unwrap();
    assert_eq!(tagged("red"), [lab.token("work/a.txt")]);
    assert_eq!(tagged("blue").len(), 2);
}

/// Runs the real Git, with none of the settings of this computer.
#[test]
fn git_page_from_first_commit_to_a_conflict() {
    let lab = Lab::new();
    let run = |args: &[&str]| {
        let mut git = std::process::Command::new("git");
        let done = git.arg("-C").arg(lab.path("repo")).args(args).output();
        assert!(done.unwrap().status.success(), "{args:?}");
    };
    let ask = |name: &str, more: Value| {
        let mut input = json!({ "path": lab.token("repo/src") });
        input
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        lab.app.call(name, input)
    };
    lab.write("repo/src/[1] نام.txt", "one\n");
    assert_eq!(ask("git_state", json!({})).unwrap(), Value::Null);
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.name", "t"]);
    run(&["config", "user.email", "t@t"]);

    let state = ask("git_state", json!({})).unwrap();
    assert_eq!(
        (&state["fresh"], &state["remote"]),
        (&json!(true), &json!(false))
    );
    let file = "src/[1] نام.txt";
    assert_eq!(state["files"][0]["path"], file);
    assert_eq!(state["files"][0]["at"], lab.token("repo/src/[1] نام.txt"));
    assert_eq!(ask("git_log", json!({})).unwrap(), json!([]));
    let diff = ask("git_diff", json!({ "files": [file] })).unwrap();
    assert_eq!(
        (&diff["text"], &diff["new"]),
        (&json!("one\n"), &json!(true))
    );

    // Out of the first commit again, then in.
    ask("git_stage", json!({ "files": [file] })).unwrap();
    let state = ask("git_unstage", json!({ "files": [file] })).unwrap();
    assert_eq!(state["files"][0]["unstaged"], "?");
    ask("git_stage", json!({ "files": [file] })).unwrap();
    let state = ask("git_commit", json!({ "message": "-m first" })).unwrap();
    assert_eq!(state["files"], json!([]));
    assert_eq!(ask("git_push", json!({})).unwrap_err().code, Code::NoRemote);

    // Set aside, new files as well, and back.
    lab.write("repo/src/[1] نام.txt", "changed\n");
    lab.write("repo/new.txt", "new\n");
    let state = ask("git_discard", json!({ "files": [file, "new.txt"] })).unwrap();
    assert_eq!(
        (
            state["files"].as_array().unwrap().len(),
            lab.path("repo/new.txt").exists()
        ),
        (0, false)
    );
    let name = &state["stashes"][0]["name"];
    let state = ask("git_stash_back", json!({ "name": name })).unwrap();
    assert_eq!(
        (state["files"].as_array().unwrap().len(), &state["stashes"]),
        (2, &json!([]))
    );
    assert_eq!(
        fs::read_to_string(lab.path("repo/new.txt")).unwrap(),
        "new\n"
    );

    // Names that would be switches or do not exist.
    for bad in ["-D", "--force", "a b", ""] {
        assert_eq!(
            ask("git_branch", json!({ "name": bad })).unwrap_err().code,
            Code::BadBranchName,
            "{bad}"
        );
    }
    assert!(ask("git_switch", json!({ "name": "--detach" })).is_err());
    assert!(ask("git_show", json!({ "name": "--output=x" })).is_err());

    // A new branch can start from another one than the current.
    for from in ["--orphan", "nowhere"] {
        assert!(ask("git_branch", json!({ "name": "y", "from": from })).is_err());
    }
    run(&["commit", "-q", "--allow-empty", "-m", "only here"]);
    ask("git_branch", json!({ "name": "one" })).unwrap();
    run(&["switch", "-q", "main"]);
    run(&["reset", "-q", "--soft", "HEAD~1"]);
    ask("git_branch", json!({ "name": "two", "from": "one" })).unwrap();
    let log = ask("git_log", json!({})).unwrap();
    assert_eq!(log[0]["subject"], "only here");
    let refs = log[0]["refs"].to_string();
    assert!(refs.contains("HEAD -> refs/heads/two"), "{refs}");
    run(&["switch", "-q", "main"]);
    run(&["branch", "-D", "one", "two"]);

    // Both sides change one line.
    run(&["commit", "-qam", "main side"]);
    run(&["switch", "-qc", "side", "HEAD~1"]);
    lab.write("repo/src/[1] نام.txt", "other\n");
    run(&["commit", "-qam", "other side"]);
    let failed = ask("git_merge", json!({ "name": "main" })).unwrap_err();
    assert_eq!(failed.code, Code::GitFailed);
    let state = ask("git_state", json!({})).unwrap();
    assert_eq!(
        (&state["doing"], &state["files"][0]["conflict"]),
        (&json!("merge"), &json!(true))
    );
    let state = ask("git_abort", json!({})).unwrap();
    assert_eq!(state["doing"], Value::Null);
    assert_eq!(
        fs::read_to_string(lab.path("repo/src/[1] نام.txt")).unwrap(),
        "other\n"
    );
    // A branch with commits that are nowhere else stays.
    assert_eq!(
        ask("git_branch_remove", json!({ "name": "main" }))
            .unwrap_err()
            .code,
        Code::GitFailed
    );
    let log = ask("git_log", json!({})).unwrap();
    assert_eq!(log.as_array().unwrap().len(), 3);
    let shown = ask("git_show", json!({ "name": log[2]["id"] })).unwrap();
    assert_eq!(
        (&shown["message"], &shown["files"][0]["path"]),
        (&json!("-m first"), &json!(file))
    );

    // Hooks run only with a yes.
    let hook = lab.write("repo/.git/hooks/pre-commit", "#!/bin/sh\ntouch ran\n");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    lab.write("repo/more.txt", "x");
    let add = json!({ "files": ["more.txt", "new.txt"] });
    assert_eq!(ask("git_stage", add.clone()).unwrap()["ask"], json!(true));
    assert_eq!(ask("git_state", json!({})).unwrap()["ask"], Value::Null);
    let mut sure = add;
    sure["trusted"] = true.into();
    ask("git_stage", sure).unwrap();
    assert!(!lab.path("repo/ran").exists());
    ask("git_commit", json!({ "message": "x", "trusted": true })).unwrap();
    assert!(lab.path("repo/ran").exists());
}

#[test]
fn new_files_are_empty_or_from_a_template() {
    let lab = Lab::new();
    lab.write("work/x", "");
    let form = lab.write("form.txt", "Dear");
    let make = |name: &str, from: Option<&Path>| {
        let from = from.map(token_of);
        let input = json!({ "path": lab.token("work"), "name": name, "from": from });
        lab.app.call("new_file", input).map_err(|e| e.code)
    };
    assert_eq!(make("a.txt", None).unwrap(), lab.token("work/a.txt"));
    assert_eq!(
        make("a.txt", Some(&form)).unwrap(),
        lab.token("work/a (2).txt")
    );
    assert_eq!(
        (lab.read("work/a.txt"), lab.read("work/a (2).txt")),
        (String::new(), "Dear".into())
    );
    assert_eq!(make("a/b", None), Err(Code::InvalidName));
    assert_eq!(make("c", Some(&lab.path("none"))), Err(Code::NotFound));
    assert!(!lab.has("work/c"), "nothing half made stays");
    assert_eq!(lab.ok("undo", json!({}))["label"], "new-file");
    assert!(lab.has("work/a.txt") && !lab.has("work/a (2).txt"));
}

#[test]
fn own_tags_are_made_painted_and_forgotten() {
    let lab = Lab::new();
    lab.write("work/a.txt", "a");
    let make = |name: &str, color: &str| {
        let input = json!({ "name": name, "color": color });
        lab.app.call("tag_make", input).map_err(|e| e.code)
    };
    for (name, color) in [
        ("", "#112233"),
        ("Red", "#112233"),
        ("a,b", "#112233"),
        ("x", "blue"),
    ] {
        assert_eq!(make(name, color), Err(Code::InvalidName), "{name}");
    }
    make("مشتری", "#112233").unwrap();
    let all = make("مشتری", "#445566").unwrap();
    let mine = |all: &Value| {
        let all = all.as_array().unwrap().iter();
        all.filter(|t| t["name"] == "مشتری")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(mine(&all), [json!({ "name": "مشتری", "color": "#445566" })]);
    let paint = json!({ "paths": [lab.token("work/a.txt")], "color": "مشتری", "on": true });
    if lab.app.call("tag", paint).is_err() {
        return; // Not on this disk.
    }
    let tags = || {
        let list = lab.ok("list", json!({ "path": lab.token("work") }));
        list["items"][0].get("tags").cloned()
    };
    assert_eq!(tags(), Some(json!(["مشتری"])));
    assert_eq!(
        lab.ok("tagged", json!({ "color": "مشتری" }))
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(mine(&lab.ok("tag_forget", json!({ "name": "مشتری" }))).is_empty());
    assert_eq!(tags(), None);
}

#[test]
fn rules_are_changed_in_parts() {
    let lab = Lab::new();
    let text = lab.ok(
        "backup_draft",
        json!({ "name": "p", "source": lab.token("work"), "to": lab.token("to") }),
    );
    let read = lab.ok("backup_edit", json!({ "text": text }));
    assert_eq!(read["text"], text);
    assert_eq!(read["rules"]["source"], lab.token("work"));
    let mut rules = read["rules"].clone();
    rules["ignore"]["not_needed"] = json!(["*.log"]);
    rules["destination"] = json!({ "disk": null, "path": lab.token("else") });
    let made = lab.ok("backup_edit", json!({ "text": text, "rules": rules }));
    assert_eq!(made["rules"], rules);
    assert!(made["text"].as_str().unwrap().contains("# kept even when"));
    rules["ignore"]["not_needed"] = json!(["a{"]);
    let input = json!({ "text": text, "rules": rules });
    assert_eq!(lab.code("backup_edit", input), Code::BadRules);
}

#[test]
fn a_list_backs_up_many_folders_to_a_disk_and_from_it() {
    let lab = Lab::new();
    // The disk that this very folder is on plays the part of the one that is plugged in.
    let disks = lab.ok("disks", json!({}));
    let here = lab.token("");
    let disks = disks.as_array().unwrap().iter();
    let disk = disks
        .filter(|d| d["id"].is_string())
        .filter(|d| d["path"].as_str().is_some_and(|p| here.starts_with(p)))
        .max_by_key(|d| d["path"].as_str().unwrap().len());
    let Some(disk) = disk else {
        return; // A container without disks.
    };
    let disk = json!({ "id": disk["id"], "name": "Test disk" });
    lab.write("one/work/a.txt", "a");
    lab.write("one/work/b.log", "b");
    lab.write("two/work/c.log", "c");
    lab.write("two/work/local.db", "db");
    lab.write("two/work/.gitignore", "*.db\n");
    let general = lab.ok("batch_rules", json!({}));
    let general = general.as_str().unwrap();
    let general = general.replace("not_needed   = []", "not_needed = [\"*.log\"]");
    let list = |more: Value| {
        let mut all = json!({
            "id": null, "name": "my list", "disk": disk, "from_disk": false, "auto": true,
            "place": lab.token("disk"), "rules": general,
            "folders": [{ "path": lab.token("one/work") }, { "path": lab.token("two/work") }],
        });
        for (key, value) in more.as_object().unwrap() {
            all[key] = value.clone();
        }
        all
    };
    let run = |id: &Value| {
        let job = lab.ok("batch_run", json!({ "id": id }));
        let end = lab.events.iter();
        let mut end = end.filter(|e| e["id"] == job && e["state"] != "running");
        end.next().unwrap()["batch"].clone()
    };
    let shown = |id: &Value| {
        let all = lab.ok("batch_list", json!({}));
        let all = all.as_array().unwrap();
        all.iter().find(|l| l["id"] == *id).unwrap().clone()
    };
    assert_eq!(
        lab.code("batch_save", list(json!({ "folders": [] }))),
        Code::NoFolder
    );
    assert_eq!(
        lab.code("batch_save", list(json!({ "place": "../x" }))),
        Code::BadRequest
    );

    // To the disk. Both folders have one name, and one has rules of its own.
    let own = general.replace("[\"*.log\"]", "[]");
    let own = own.lines().map(|line| match line {
        l if l.starts_with("name =") => "name = \"own\"".to_owned(),
        l if l.starts_with("source =") => format!("source = {:?}", lab.path("two/work")),
        l if l.starts_with("path =") => format!("path = {:?}", lab.path("own")),
        l => l.to_owned(),
    });
    let own = own.collect::<Vec<_>>().join("\n");
    let own = lab.ok("backup_save", json!({ "id": null, "text": own }));
    let id = lab.ok("batch_save", list(json!({})));
    let saved = shown(&id);
    assert_eq!(saved["folders"][1]["name"], "work-2");
    assert_eq!(saved["own"], json!(["work-2"]));
    assert!(!saved["place"].as_str().unwrap().starts_with('/'));
    let end = run(&id);
    assert_eq!(end["error"], Value::Null, "{end}");
    let of = |end: &Value, i: usize, key: &str| end["folders"][i][key].clone();
    assert_eq!(
        (of(&end, 0, "copied"), of(&end, 0, "own")),
        (json!(1), json!(false)),
        "{end}"
    );
    assert_eq!(
        (of(&end, 1, "copied"), of(&end, 1, "own")),
        (json!(2), json!(true)),
        "{end}"
    );
    assert_eq!(of(&end, 1, "questions"), 1);
    assert!(lab.has("disk/work/a.txt") && !lab.has("disk/work/b.log"));
    assert!(
        lab.has("own/c.log") && !lab.has("disk/work-2"),
        "it goes where its own rules say"
    );
    assert_eq!(shown(&id)["last"]["folders"][0]["copied"], 1);

    // Again: nothing to do, except for a folder that has vanished.
    fs::remove_dir_all(lab.path("two")).unwrap();
    let end = run(&id);
    assert_eq!(of(&end, 0, "copied"), 0, "{end}");
    assert_eq!(of(&end, 1, "error")["code"], "not-found", "{end}");
    assert!(lab.has("own/c.log"));

    // A folder gets rules of its own, and the next run uses that same backup.
    let ask = json!({ "id": id, "folder": "work" });
    let made = lab.ok("batch_own", ask.clone());
    assert_eq!(lab.ok("batch_own", ask), made);
    let job = lab.ok("backup_plan", json!({ "id": made["id"] }));
    assert_eq!(lab.ended(&job)["result"]["up_to_date"], true);
    lab.ok("backup_drop", json!({}));
    lab.ok("batch_remove", json!({ "id": id }));
    for id in [&own, &made["id"]] {
        lab.ok("backup_remove", json!({ "id": id }));
    }

    // From the disk to this computer.
    let from = json!({
        "from_disk": true, "place": lab.token("home"), "folders": [{ "path": lab.token("one/work") }],
    });
    let id = lab.ok("batch_save", list(from));
    assert!(
        !shown(&id)["folders"][0]["path"]
            .as_str()
            .unwrap()
            .starts_with('/')
    );
    let end = run(&id);
    assert_eq!(of(&end, 0, "copied"), 1, "{end}");
    assert_eq!(lab.read("home/work/a.txt"), "a");
    lab.ok("batch_remove", json!({ "id": id }));
    assert!(lab.has("home/work/a.txt"), "the copies stay");
}
