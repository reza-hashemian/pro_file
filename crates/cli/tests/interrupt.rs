//! Kills a running sync, the way a pulled plug or a crash would.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pro-file-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn partial_files(dir: &Path, source: &Path) -> Vec<String> {
    let mut bad = Vec::new();
    for item in fs::read_dir(dir).unwrap().flatten() {
        let name = item.file_name().into_string().unwrap();
        if name == ".backup-state" {
            continue;
        }
        let original = source.join(&name).metadata().map(|m| m.len()).ok();
        if Some(item.metadata().unwrap().len()) != original {
            bad.push(name);
        }
    }
    bad
}

#[test]
fn killing_a_sync_leaves_no_partial_file() {
    let base = std::env::var_os("PRO_FILE_TEST_DIR").map_or_else(std::env::temp_dir, Into::into);
    let dir = tempfile::tempdir_in(base).unwrap();
    let (source, dest) = (dir.path().join("source"), dir.path().join("dest"));
    fs::create_dir(&source).unwrap();
    fs::create_dir(&dest).unwrap();
    for i in 0..12 {
        fs::write(source.join(format!("{i:02}.mp4")), vec![i as u8; 24 << 20]).unwrap();
    }
    let rules = dir.path().join("rules.toml");
    let text = format!(
        "name='t'\nsource='{}'\n[destination]\npath='{}'\n",
        source.display(),
        dest.display()
    );
    fs::write(&rules, text).unwrap();
    let rules = rules.to_str().unwrap();
    assert!(cli(&["init", rules]).status.success());

    let mut child = Command::new(env!("CARGO_BIN_EXE_pro-file-cli"))
        .args(["sync", "--yes", rules])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !dest.join("02.mp4").exists() && started.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let done = fs::read_dir(&dest).unwrap().count() - 1;
    assert!(
        (3..12).contains(&done),
        "killed too early or too late: {done}"
    );
    assert_eq!(partial_files(&dest, &source), Vec::<String>::new());

    let second = cli(&["sync", "--yes", rules]);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert_eq!(partial_files(&dest, &source), Vec::<String>::new());
    assert_eq!(
        fs::read_dir(dest.join(".backup-state/tmp"))
            .unwrap()
            .count(),
        0
    );
    let third = cli(&["sync", "--yes", rules]);
    assert!(String::from_utf8_lossy(&third.stdout).contains("0 files to copy"));
}
