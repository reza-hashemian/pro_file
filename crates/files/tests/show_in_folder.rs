//! "Show in folder", with the call that browsers and chats make on Windows.
//!
//! This program plays both sides: started without a folder it makes itself the
//! default for folders and asks Windows to show files; Windows then starts it
//! again with the folder, and it writes down what it was told to select.
//! It changes the default of the person, so it runs only on the build servers.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let paths: Vec<std::path::PathBuf> = args.iter().map(Into::into).collect();
    match paths.as_slice() {
        [flag, files @ ..] if flag.as_os_str() == "--ask" => windows_side::ask(files),
        [dir] if dir.is_dir() => windows_side::answer(dir),
        _ if std::env::var_os("CI").is_some() => windows_side::test(),
        _ => println!("skipped: only on the build servers"),
    }
}

#[cfg(windows)]
mod windows_side {
    use pro_file_files::{App, choices, path_of, read_address};
    use serde_json::{Value, json};
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{SHOpenFolderAndSelectItems, SHParseDisplayName};
    use windows::core::HSTRING;

    fn log() -> PathBuf {
        std::env::temp_dir().join("pro-file-shown.log")
    }

    fn app(tell: impl Fn(Value) + Send + Sync + 'static) -> App {
        App::new(std::env::temp_dir().join("pro-file-shown-cache"), tell)
    }

    fn write(line: &Value) {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log())
            .unwrap();
        writeln!(file, "{line}").unwrap();
    }

    /// The side of Pro File, in the order of its `main`.
    pub fn answer(dir: &Path) {
        let choices = choices(dir);
        let app = app(|event| {
            if event["type"] == "show" {
                write(&event);
            }
        });
        app.show(read_address(dir.as_os_str()).unwrap());
        app.show_choices(choices);
        std::thread::sleep(Duration::from_millis(30));
        let start = app.call("start", json!({})).unwrap();
        write(&json!({ "path": start["first"], "select": start["select"] }));
        std::thread::sleep(Duration::from_secs(15));
    }

    /// The side of the browser.
    pub fn ask(files: &[PathBuf]) {
        let ids = |path: &Path| {
            let mut ids: *mut ITEMIDLIST = std::ptr::null_mut();
            unsafe { SHParseDisplayName(&HSTRING::from(path), None, &mut ids, 0, None) }.unwrap();
            ids.cast_const()
        };
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .unwrap();
        let dir = ids(files[0].parent().unwrap());
        let files: Vec<_> = files.iter().map(|f| ids(f)).collect();
        let from = Instant::now();
        let said = unsafe { SHOpenFolderAndSelectItems(dir, Some(&files), 0) };
        println!("windows said {said:?} after {:?}", from.elapsed());
    }

    fn selected() -> Vec<String> {
        let text = fs::read_to_string(log()).unwrap_or_default();
        let last = text
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .rfind(|v| v["select"].as_array().is_some_and(|s| !s.is_empty()));
        let mut names: Vec<_> = last
            .iter()
            .flat_map(|v| v["select"].as_array().unwrap())
            .map(|v| {
                let path = path_of(v.as_str().unwrap()).unwrap();
                path.file_name().unwrap().to_str().unwrap().to_owned()
            })
            .collect();
        names.sort();
        names
    }

    pub fn test() {
        let dir = tempfile::Builder::new()
            .prefix("نمایش [1] ")
            .tempdir()
            .unwrap();
        let mut good = true;
        let me = app(|_| ());
        me.call("default_set", json!({ "on": true })).unwrap();
        for (folder, names) in [
            ("one", &["عکس من.txt"][..]),
            ("two", &["a.txt", "b 100%.txt"]),
        ] {
            let folder = dir.path().join(folder);
            fs::create_dir(&folder).unwrap();
            for name in ["0.txt", "a.txt", "b 100%.txt", "z.txt", "عکس من.txt"] {
                fs::write(folder.join(name), "").unwrap();
            }
            // The first time starts the program; the second finds it in the list.
            for round in 1..=2 {
                let _ = fs::remove_file(log());
                ask(&names.iter().map(|n| folder.join(n)).collect::<Vec<_>>());
                let end = Instant::now() + Duration::from_secs(10);
                while selected() != names && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(50));
                }
                let ok = selected() == names;
                good &= ok;
                println!(
                    "{names:?}, round {round}: {}",
                    if ok { "ok" } else { "FAILED" }
                );
                println!("{}", fs::read_to_string(log()).unwrap_or("nothing".into()));
            }
        }
        me.call("default_set", json!({ "on": false })).unwrap();
        assert!(good, "test show_in_folder ... FAILED");
    }
}
