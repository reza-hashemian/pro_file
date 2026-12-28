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
    unsafe { std::env::set_var("XDG_DATA_HOME", dir.path()) };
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
