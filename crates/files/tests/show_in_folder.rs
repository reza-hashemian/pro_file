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
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        ILCreateFromPathW, SHGetDesktopFolder, SHOpenFolderAndSelectItems,
    };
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
        write(&json!({ "started": true }));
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
        std::thread::sleep(Duration::from_secs(6));
    }

    /// How three programs name the folder and the files, from their sources.
    #[derive(Debug, Clone, Copy)]
    enum Like {
        Chrome,
        Firefox,
        Telegram,
    }

    fn ask(like: Like, files: &[PathBuf]) {
        let from_path = |path: &Path| unsafe { ILCreateFromPathW(&HSTRING::from(path)) };
        let parsed = |path: &Path| {
            let (mut ids, mut nothing) = (std::ptr::null_mut(), 0);
            let path = HSTRING::from(path);
            let desktop = unsafe { SHGetDesktopFolder() }.unwrap();
            unsafe {
                desktop.ParseDisplayName(HWND::default(), None, &path, None, &mut ids, &mut nothing)
            }
            .unwrap();
            ids
        };
        let dir = files[0].parent().unwrap();
        let (dir, files): (_, Vec<*const ITEMIDLIST>) = match like {
            Like::Chrome => (
                parsed(&dir.join("")),
                files.iter().map(|f| parsed(f).cast_const()).collect(),
            ),
            Like::Firefox => (
                from_path(dir),
                files.iter().map(|f| from_path(f).cast_const()).collect(),
            ),
            Like::Telegram => (from_path(&files[0]), Vec::new()),
        };
        let from = Instant::now();
        let some = (!files.is_empty()).then_some(&files[..]);
        let said = unsafe { SHOpenFolderAndSelectItems(dir, some, 0) };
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
        // As after an update that went to another folder: the old copy is asked.
        let key = r"HKCU\Software\Classes\Directory\shell\pro-file\command";
        let old = r#""C:\old\pro-file.exe" "%1""#;
        let done = std::process::Command::new("reg")
            .args(["add", key, "/ve", "/d", old, "/f"])
            .status();
        assert!(done.unwrap().success());
        me.answer_calls();
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .unwrap();
        // Downloads has more than one name inside Windows.
        let downloads = PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("Downloads");
        let (one, two) = (&["عکس من.txt"][..], &["a.txt", "b 100%.txt"][..]);
        for (folder, like, names) in [
            (dir.path().join("chrome"), Like::Chrome, two),
            (dir.path().join("firefox"), Like::Firefox, two),
            (dir.path().join("telegram"), Like::Telegram, one),
            (downloads.clone(), Like::Chrome, one),
            (downloads.clone(), Like::Firefox, two),
            (downloads, Like::Telegram, one),
        ] {
            fs::create_dir_all(&folder).unwrap();
            for name in ["0.txt", "a.txt", "b 100%.txt", "z.txt", "عکس من.txt"] {
                fs::write(folder.join(name), "").unwrap();
            }
            // The first time starts the program; the second finds it in the list.
            for round in 1..=2 {
                let _ = fs::remove_file(log());
                ask(
                    like,
                    &names.iter().map(|n| folder.join(n)).collect::<Vec<_>>(),
                );
                let end = Instant::now() + Duration::from_secs(8);
                while selected() != names && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(50));
                }
                let text = fs::read_to_string(log()).unwrap_or_default();
                // Started again would mean that Windows did not find it.
                let ok = selected() == names && (round == 1) == text.contains("started");
                good &= ok;
                let said = if ok { "ok" } else { "FAILED" };
                println!(
                    "{like:?} {}, round {round}: {said}\n{text}",
                    folder.display()
                );
            }
            // The one that answers for this folder has to be gone for the next.
            std::thread::sleep(Duration::from_secs(7));
        }
        me.call("default_set", json!({ "on": false })).unwrap();
        assert!(good, "test show_in_folder ... FAILED");
    }
}
