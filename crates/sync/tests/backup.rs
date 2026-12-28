//! Whole backups on real folders. Set `PRO_FILE_TEST_DIR` to run them on another disk.
#![cfg(unix)]

use pro_file_rules::{Config, Rules};
use pro_file_sync::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

struct Setup {
    _dir: tempfile::TempDir,
    source: PathBuf,
    dest: PathBuf,
    extra: String,
}

impl Setup {
    fn new() -> Self {
        let base =
            std::env::var_os("PRO_FILE_TEST_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = tempfile::Builder::new()
            .prefix("pro-file-test [02] ")
            .tempdir_in(base)
            .unwrap();
        let (source, dest) = (dir.path().join("[02]-کار"), dir.path().join("backup"));
        fs::create_dir(&source).unwrap();
        fs::create_dir(&dest).unwrap();
        let setup = Self {
            _dir: dir,
            source,
            dest,
            extra: String::new(),
        };
        Destination::init(setup.rules().config()).unwrap();
        setup
    }

    fn rules(&self) -> Arc<Rules> {
        let text = format!(
            "name='t'\nsource='{}'\n[destination]\npath='{}'\n{}",
            self.source.display(),
            self.dest.display(),
            self.extra
        );
        Arc::new(Rules::new(Config::parse(&text).unwrap()).unwrap())
    }

    fn write(&self, rel: &str, text: impl AsRef<[u8]>) {
        let path = self.source.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn plan_with(&self, options: &Options) -> Plan {
        let rules = self.rules();
        let dest = Destination::open(rules.config()).unwrap();
        let mut worker = Worker::new(Duration::from_secs(5));
        plan(&rules, &dest, &mut worker, options, &mut |_, _| {}).unwrap()
    }

    fn try_sync(&self, options: &Options) -> Result<Report, Error> {
        let rules = self.rules();
        let mut dest = Destination::open(rules.config())?;
        let mut worker = Worker::new(Duration::from_secs(5));
        let plan = plan(&rules, &dest, &mut worker, options, &mut |_, _| {})?;
        execute(&plan, &rules, &mut dest, &mut worker, &mut |_| {})
    }

    fn sync(&self) -> Report {
        self.try_sync(&Options::default()).unwrap()
    }

    fn stored(&self, rel: &str) -> String {
        fs::read_to_string(self.dest.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    fn has(&self, rel: &str) -> bool {
        self.dest.join(rel).symlink_metadata().is_ok()
    }

    /// The single file with this name below `versions` or `archive`.
    fn aside(&self, kind: &str, rel: &str) -> Option<String> {
        let runs = fs::read_dir(self.dest.join(".backup-state").join(kind)).ok()?;
        runs.flatten()
            .find_map(|run| fs::read_to_string(run.path().join(rel)).ok())
    }
}

fn set_time(path: &Path, time: SystemTime) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

/// Same size, same time, different content: only reading the file reveals it.
fn change_secretly(path: &Path, text: &str) {
    let before = path.metadata().unwrap();
    assert_eq!(before.len(), text.len() as u64);
    fs::write(path, text).unwrap();
    set_time(path, before.modified().unwrap());
}

#[test]
fn everything_that_used_to_get_stuck() {
    let s = Setup::new();
    s.write("app/package.json", "{}");
    s.write("app/node_modules/a/index.js", "x");
    s.write("app/.gitignore", ".env\nprivate/\ncache/\n");
    s.write("app/.env", "KEY=1");
    s.write("app/private/.env", "KEY=2");
    s.write("app/private/other", "x");
    s.write("app/cache/big", "x");
    s.write("py/env/pyvenv.cfg", "");
    s.write("py/main.py", "print()");
    s.write("[02]-work/a.txt", "a");
    s.write("نام | نام/متن.txt", "سلام");
    s.write("end /x", "x");
    s.write("con.txt", "x");
    symlink("..", s.source.join("app/loop")).unwrap();
    symlink("nowhere", s.source.join("broken")).unwrap();
    symlink("/proc/self", s.source.join("absolute")).unwrap();
    let fifo = std::ffi::CString::new(s.source.join("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc_mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let _socket = std::os::unix::net::UnixListener::bind(s.source.join("sock"));

    let report = s.sync();
    assert!(report.is_complete(), "{:#?}", report.issues);
    assert!(report.issues.iter().any(|i| i.path.ends_with("pipe")));
    assert_eq!(report.links, 3);

    assert!(!s.has("app/node_modules") && !s.has("py/env") && !s.has("app/cache"));
    assert!(!s.has("app/private/other"));
    assert_eq!(s.stored("app/.env"), "KEY=1");
    assert_eq!(s.stored("app/private/.env"), "KEY=2");
    assert_eq!(s.stored("[02]-work/a.txt"), "a");
    assert_eq!(s.stored("نام %7C نام/متن.txt"), "سلام");
    assert_eq!(s.stored("end%20/x"), "x");
    assert_eq!(s.stored("%63on.txt"), "x");
    assert_eq!(
        fs::read_link(s.dest.join("app/loop")).unwrap(),
        Path::new("..")
    );
    assert!(!s.has("pipe"));

    let again = s.sync();
    assert_eq!((again.copied, again.links, again.archived), (0, 0, 0));
    assert!(s.plan_with(&Options::default()).is_up_to_date());
}

unsafe extern "C" {
    #[link_name = "mkfifo"]
    fn libc_mkfifo(path: *const std::ffi::c_char, mode: u32) -> i32;
}

#[test]
fn text_is_compared_by_content_and_video_is_not() {
    let s = Setup::new();
    s.write("a.py", "one");
    s.write("film.mp4", "one");
    s.write("data.csv", "one");
    s.sync();
    for name in ["a.py", "film.mp4", "data.csv"] {
        change_secretly(&s.source.join(name), "two");
    }
    let report = s.sync();
    assert_eq!((report.copied, report.replaced), (1, 1));
    assert_eq!(s.stored("a.py"), "two");
    assert_eq!(s.stored("film.mp4"), "one");
    assert_eq!(s.aside("versions", "a.py").unwrap(), "one");

    let full = Options {
        full: true,
        ..Options::default()
    };
    assert_eq!(s.try_sync(&full).unwrap().copied, 2);
    assert_eq!(s.stored("film.mp4"), "two");
}

#[test]
fn video_can_be_sampled() {
    let mut s = Setup::new();
    s.extra = "[[compare]]\nmatch=['*.mp4']\nby='sample'".into();
    let mut film = vec![7u8; 9 << 20];
    s.write("film.mp4", &film);
    s.sync();
    assert_eq!(s.sync().copied, 0);
    let time = s
        .source
        .join("film.mp4")
        .metadata()
        .unwrap()
        .modified()
        .unwrap();
    *film.last_mut().unwrap() = 8;
    s.write("film.mp4", &film);
    set_time(&s.source.join("film.mp4"), time);
    assert_eq!(s.sync().copied, 1);
}

#[test]
fn damage_in_the_backup_is_found_and_repaired() {
    let s = Setup::new();
    s.write("a.py", "good");
    s.sync();
    change_secretly(&s.dest.join("a.py"), "evil");
    let rules = s.rules();
    let dest = Destination::open(rules.config()).unwrap();
    let mut worker = Worker::new(Duration::from_secs(5));
    let checked = verify(&dest, &mut worker, &mut |_, _| {}).unwrap();
    assert_eq!(checked.issues[0].kind, IssueKind::Damaged);
    drop(dest);

    let full = Options {
        full: true,
        ..Options::default()
    };
    let plan = s.plan_with(&full);
    let damaged = Action::Copy {
        reason: Reason::Damaged,
    };
    assert!(plan.steps.iter().any(|step| step.action == damaged));
    s.try_sync(&full).unwrap();
    assert_eq!(s.stored("a.py"), "good");
}

#[test]
fn files_already_in_the_destination_are_adopted_or_left_alone() {
    let s = Setup::new();
    s.write("a.py", "same");
    fs::write(s.dest.join("a.py"), "same").unwrap();
    fs::write(s.dest.join("mine.txt"), "not from the source").unwrap();
    let report = s.sync();
    assert_eq!((report.copied, report.same), (0, 1));
    assert_eq!(s.stored("mine.txt"), "not from the source");
}

#[test]
fn removed_files_go_to_the_archive() {
    let s = Setup::new();
    s.write("dir/a.txt", "a");
    s.write("b.txt", "b");
    s.sync();
    fs::remove_dir_all(s.source.join("dir")).unwrap();
    assert_eq!(s.sync().archived, 1);
    assert!(!s.has("dir"));
    assert_eq!(s.aside("archive", "dir/a.txt").unwrap(), "a");
}

#[test]
fn newly_excluded_files_keep_their_old_copy() {
    let s = Setup::new();
    s.write("a.log", "a");
    s.write("b.txt", "b");
    s.sync();
    s.write(".backupignore", "*.log\n");
    assert_eq!(s.plan_with(&Options::default()).kept_despite_rules, 1);
    s.sync();
    assert_eq!(s.stored("a.log"), "a");
}

#[test]
fn an_empty_or_mostly_missing_source_changes_nothing() {
    let s = Setup::new();
    for i in 0..30 {
        s.write(&format!("d/{i}.txt"), "x");
    }
    s.write("keep.txt", "x");
    s.sync();
    fs::remove_dir_all(s.source.join("d")).unwrap();
    assert!(matches!(
        s.plan_with(&Options::default()).blocked,
        Some(Blocked::MassRemoval {
            gone: 30,
            known: 31
        })
    ));
    fs::remove_file(s.source.join("keep.txt")).unwrap();
    assert!(matches!(
        s.try_sync(&Options::default()),
        Err(Error::Refused(..))
    ));
    assert_eq!(s.stored("d/7.txt"), "x");

    let allow = Options {
        allow_mass_removal: true,
        ..Options::default()
    };
    assert_eq!(s.try_sync(&allow).unwrap().archived, 31);
}

#[test]
fn an_unreadable_folder_is_not_a_deleted_folder() {
    let s = Setup::new();
    s.write("locked/a.txt", "a");
    s.write("b.txt", "b");
    s.sync();
    let locked = s.source.join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let enforced = fs::read_dir(&locked).is_err();
    let report = s.sync();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(report.archived, 0);
    assert_eq!(s.stored("locked/a.txt"), "a");
    // Some disks ignore permissions; then there is no error to report.
    assert_eq!(report.is_complete(), !enforced);
}

#[test]
fn a_folder_that_was_a_link_is_not_written_through() {
    let s = Setup::new();
    s.write("lib/a.txt", "a");
    symlink("lib", s.source.join("lib64")).unwrap();
    s.sync();
    fs::remove_file(s.source.join("lib64")).unwrap();
    s.write("lib64/a.txt", "different");
    s.sync();
    assert_eq!(s.stored("lib/a.txt"), "a");
    assert_eq!(s.stored("lib64/a.txt"), "different");

    // And back again: a folder replaced by a link.
    fs::remove_dir_all(s.source.join("lib64")).unwrap();
    symlink("lib", s.source.join("lib64")).unwrap();
    s.sync();
    assert!(s.dest.join("lib64").is_symlink());
    assert_eq!(s.stored("lib/a.txt"), "a");
    assert_eq!(s.aside("versions", "lib64/a.txt").unwrap(), "different");
    assert!(s.plan_with(&Options::default()).is_up_to_date());
}

#[test]
fn only_a_prepared_destination_is_used() {
    let s = Setup::new();
    fs::remove_dir_all(s.dest.join(".backup-state")).unwrap();
    assert!(matches!(
        s.try_sync(&Options::default()),
        Err(Error::Refused(..))
    ));
    let mut inside = Config::clone(s.rules().config());
    inside.destination.path = s.source.join("backup");
    fs::create_dir(&inside.destination.path).unwrap();
    assert!(matches!(
        Destination::init(&inside),
        Err(Error::Refused(..))
    ));
    inside.destination.path = "/media/nobody/Missing Disk".into();
    assert!(matches!(
        Destination::init(&inside),
        Err(Error::Refused(..))
    ));
}

#[test]
fn two_backups_cannot_share_a_destination() {
    let s = Setup::new();
    let rules = s.rules();
    let first = Destination::open(rules.config()).unwrap();
    assert!(matches!(
        Destination::open(rules.config()),
        Err(Error::Refused(..))
    ));
    drop(first);
    let mut other = rules.config().clone();
    other.name = "other".into();
    assert!(matches!(Destination::open(&other), Err(Error::Refused(..))));
}

#[test]
fn restore_gives_back_the_original() {
    let s = Setup::new();
    s.write("README", "upper");
    // Disks of a Mac usually hold these two for the same name.
    let both = !s.source.join("Readme").exists();
    if both {
        s.write("Readme", "lower");
    }
    s.write("a|b?/x: y.py", "x");
    s.write("50%25.txt", "x");
    s.write("run.sh", "#!/bin/sh");
    fs::create_dir(s.source.join("empty")).unwrap();
    fs::set_permissions(s.source.join("run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
    symlink("a|b?", s.source.join("link")).unwrap();
    s.sync();
    let names: Vec<String> = fs::read_dir(&s.dest)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap().to_lowercase())
        .collect();
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        names.len(),
        "names clash on Windows: {names:?}"
    );

    let back = s.source.with_file_name("back");
    let dest = Destination::open_existing(&s.dest).unwrap();
    let mut worker = Worker::new(Duration::from_secs(5));
    let report = restore(&dest, &back, None, &mut worker, &mut |_, _| {}).unwrap();
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    let read = |rel: &str| fs::read_to_string(back.join(rel)).unwrap();
    assert_eq!(read("README"), "upper");
    assert_eq!(read("Readme"), if both { "lower" } else { "upper" });
    assert_eq!(read("a|b?/x: y.py"), "x");
    assert_eq!(read("50%25.txt"), "x");
    assert!(back.join("empty").is_dir());
    assert_eq!(fs::read_link(back.join("link")).unwrap(), Path::new("a|b?"));
    let mode = back.join("run.sh").metadata().unwrap().permissions().mode();
    let original = s
        .source
        .join("run.sh")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode, original);
    assert!(restore(&dest, &back, None, &mut worker, &mut |_, _| {}).is_err());
}

/// Cancels when the run reaches a file with this name.
struct StopAt(std::sync::atomic::AtomicBool);

impl Brake for StopAt {
    fn go_on(&self) -> bool {
        !self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn is_paused(&self) -> bool {
        false
    }
}

#[test]
fn a_cancelled_backup_keeps_what_is_done_and_goes_on_later() {
    let s = Setup::new();
    for name in ["1.txt", "2.txt", "3.txt"] {
        s.write(name, name);
    }
    let rules = s.rules();
    let stop = Arc::new(StopAt(false.into()));
    let mut dest = Destination::open(rules.config()).unwrap();
    let mut worker = Worker::new(Duration::from_secs(5)).with_brake(stop.clone());
    let made = plan(
        &rules,
        &dest,
        &mut worker,
        &Options::default(),
        &mut |_, _| {},
    )
    .unwrap();
    let result = execute(&made, &rules, &mut dest, &mut worker, &mut |e| {
        if e.path == Path::new("2.txt") {
            stop.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(s.has("1.txt") && !s.has("2.txt") && !s.has("3.txt"));
    // Planning can be cancelled too, and never takes files it did not see for removed.
    let result = plan(
        &rules,
        &dest,
        &mut worker,
        &Options::default(),
        &mut |_, _| {},
    );
    assert!(matches!(result, Err(Error::Cancelled)));
    drop(dest);

    let report = s.sync();
    assert_eq!((report.copied, report.same, report.archived), (2, 1, 0));
}

#[test]
fn a_person_can_have_the_folder_made() {
    let s = Setup::new();
    let text = pro_file_rules::rules_for("photo's \"best\"", &s.source, &s.dest.join("new/one"));
    let config = Config::parse(&text).unwrap();
    assert_eq!(config.name, "photo's \"best\"");
    assert_eq!(config.source, s.source);
    let folder = s.dest.join("new/one");
    assert_eq!(Destination::look(&config).unwrap(), (folder.clone(), false));
    assert!(matches!(
        Destination::init(&config),
        Err(Error::Refused(Refusal::NoFolder, _))
    ));
    Destination::create(&config).unwrap();
    assert_eq!(Destination::look(&config).unwrap(), (folder, true));
}

#[test]
fn a_renamed_folder_is_moved_and_not_copied_again() {
    let s = Setup::new();
    for i in 0..30 {
        s.write(&format!("old name/sub/{i}.txt"), format!("content {i}"));
    }
    s.write("other.txt", "same size");
    s.sync();
    fs::rename(s.source.join("old name"), s.source.join("new name")).unwrap();
    // Same size and time as a file that is gone, but other content.
    let time = s.source.join("other.txt").metadata().unwrap();
    fs::remove_file(s.source.join("other.txt")).unwrap();
    s.write("different.txt", "SAME SIZE");
    set_time(&s.source.join("different.txt"), time.modified().unwrap());

    let plan = s.plan_with(&Options::default());
    assert_eq!((plan.moved_files, plan.copy_files), (30, 1), "{plan:?}");
    assert!(
        plan.blocked.is_none(),
        "a renamed folder is no mass removal"
    );
    let report = s.sync();
    assert_eq!((report.moved, report.copied, report.archived), (30, 1, 1));
    assert_eq!(s.stored("new name/sub/7.txt"), "content 7");
    assert!(!s.has("old name") && s.aside("archive", "old name/sub/7.txt").is_none());
    assert_eq!(s.aside("archive", "other.txt").unwrap(), "same size");
    assert!(s.plan_with(&Options::default()).is_up_to_date());
    let full = Options {
        full: true,
        ..Options::default()
    };
    assert!(s.plan_with(&full).is_up_to_date(), "the hashes moved along");
}

#[test]
fn a_damaged_copy_is_not_moved() {
    let s = Setup::new();
    s.write("a.txt", "good");
    s.sync();
    fs::rename(s.source.join("a.txt"), s.source.join("b.txt")).unwrap();
    fs::write(s.dest.join("a.txt"), "evil").unwrap();
    set_time(
        &s.dest.join("a.txt"),
        SystemTime::now() + Duration::from_secs(60),
    );
    assert_eq!(s.sync().moved, 0);
    assert_eq!(s.stored("b.txt"), "good");
}

#[test]
fn a_restored_project_knows_its_libraries() {
    let s = Setup::new();
    let package = "bot/.venv/lib/python3.13/site-packages/aiogram-3.1.dist-info/METADATA";
    s.write("bot/main.py", "x");
    s.write("bot/.venv/pyvenv.cfg", "version = 3.13.5");
    s.write(package, "x");
    s.write("web/package.json", "{}");
    s.write("web/package-lock.json", "{}");
    s.sync();
    assert!(!s.has("bot/.venv") && !s.source.join("bot/requirements.txt").exists());
    assert!(s.plan_with(&Options::default()).is_up_to_date());
    // Deleting the environment must not delete what is known about it.
    fs::remove_dir_all(s.source.join("bot/.venv")).unwrap();
    s.write("bot/main.py", "xy");
    s.sync();

    let to = s.source.with_file_name("restored");
    let dest = Destination::open(s.rules().config()).unwrap();
    let mut worker = Worker::new(Duration::from_secs(5));
    let report = restore(&dest, &to, None, &mut worker, &mut |_, _| {}).unwrap();
    let list = fs::read_to_string(to.join("bot/requirements.txt")).unwrap();
    assert_eq!(list, "# Python 3.13.5\naiogram==3.1\n");
    let commands: Vec<_> = report.setup.iter().map(|s| s.command.as_str()).collect();
    assert_eq!(commands.len(), 2, "{commands:?}");
    assert!(commands[0].contains("pip install -r requirements.txt"));
    assert_eq!(commands[1], "npm ci");
}

/// Every file of the destination that holds this text, the index included.
fn leaks(dir: &Path, text: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for item in fs::read_dir(dir).unwrap().flatten() {
        let path = item.path();
        if item.file_type().unwrap().is_dir() {
            found.extend(leaks(&path, text));
        } else if item.file_type().unwrap().is_file() {
            let bytes = fs::read(&path).unwrap();
            if bytes.windows(text.len()).any(|w| w == text.as_bytes()) {
                found.push(path);
            }
        }
    }
    found
}

impl Setup {
    fn encrypt(&mut self, password: &str) {
        let dest = Destination::open(self.rules().config()).unwrap();
        let key = dest.set_password(password).unwrap();
        self.extra = format!("[encrypt]\nmatch=['.env*']\nkey='{key}'");
    }
}

#[test]
fn secrets_are_unreadable_in_the_backup_and_come_back() {
    let mut s = Setup::new();
    s.write("app/.env", "TOKEN=first-secret");
    s.write("app/main.py", "x");
    s.sync();
    s.write("app/.env", "TOKEN=other-secret!");
    s.sync();
    assert_eq!(
        leaks(&s.dest, "secret").len(),
        2,
        "readable, one old version"
    );

    s.encrypt("a long password");
    let report = s.sync();
    assert_eq!((report.copied, report.issues.len()), (1, 1), "{report:?}");
    assert_eq!(leaks(&s.dest, "secret"), Vec::<PathBuf>::new());
    assert!(s.plan_with(&Options::default()).is_up_to_date());
    s.write("app/.env", "TOKEN=third-secret-value");
    fs::set_permissions(s.source.join("app/.env"), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(s.sync().copied, 1);
    assert_eq!(leaks(&s.dest, "secret"), Vec::<PathBuf>::new());

    let rules = s.rules();
    let dest = Destination::open(rules.config()).unwrap();
    let mut worker = Worker::new(Duration::from_secs(5));
    let to = s.source.with_file_name("back");
    let refused = |r: Result<RestoreReport, Error>| match r {
        Err(Error::Refused(why, _)) => why,
        other => panic!("{other:?}"),
    };
    let blind = restore(&dest, &to, None, &mut worker, &mut |_, _| {});
    assert_eq!(refused(blind), Refusal::Locked);
    assert!(!to.exists());
    assert!(matches!(
        dest.unlock("a wrong password"),
        Err(Error::Refused(Refusal::WrongPassword, _))
    ));
    assert_eq!(
        verify(&dest, &mut worker, &mut |_, _| {}).unwrap().good,
        2,
        "checking needs no password"
    );
    let key = dest.unlock("a long password").unwrap();
    let report = restore(&dest, &to, Some(key), &mut worker, &mut |_, _| {}).unwrap();
    assert!(report.issues.is_empty(), "{report:?}");
    let (old, new) = (s.source.join("app/.env"), to.join("app/.env"));
    assert_eq!(fs::read(&old).unwrap(), fs::read(&new).unwrap());
    let (old, new) = (old.metadata().unwrap(), new.metadata().unwrap());
    assert_eq!(old.modified().unwrap(), new.modified().unwrap());
    assert_eq!(new.permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_damaged_or_foreign_key_never_costs_a_secret() {
    let mut s = Setup::new();
    s.write(".env", "TOKEN=secret");
    s.encrypt("a long password");
    s.sync();
    let state = s.dest.join(".backup-state");
    // Asking again keeps the key, and does not take another password.
    let locked = fs::read(state.join("key.age")).unwrap();
    {
        let dest = Destination::open(s.rules().config()).unwrap();
        assert!(dest.set_password("another password").is_err());
        dest.set_password("a long password").unwrap();
    }
    assert_eq!(fs::read(state.join("key.age")).unwrap(), locked);

    // Damage in the stored file is seen by reading it, and repaired.
    let stored = s.dest.join(".env");
    let mut bytes = fs::read(&stored).unwrap();
    let time = stored.metadata().unwrap().modified().unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&stored, bytes).unwrap();
    set_time(&stored, time);
    let full = Options {
        full: true,
        ..Options::default()
    };
    assert_eq!(s.try_sync(&full).unwrap().copied, 1);
    assert!(s.plan_with(&full).is_up_to_date());

    // Someone puts their own key there: nothing is encrypted for them.
    let other = Setup::new();
    let theirs = Destination::open(other.rules().config()).unwrap();
    theirs.set_password("their password").unwrap();
    fs::copy(
        other.dest.join(".backup-state/key.pub"),
        state.join("key.pub"),
    )
    .unwrap();
    s.write(".env", "TOKEN=new-secret");
    match s.try_sync(&Options::default()) {
        Err(Error::Refused(why, _)) => assert_eq!(why, Refusal::NoKey),
        other => panic!("{other:?}"),
    }
    assert!(leaks(&s.dest, "new-secret").is_empty());
}
