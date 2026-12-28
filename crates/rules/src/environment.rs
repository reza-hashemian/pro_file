//! A Python environment can be rebuilt only if someone wrote down what was in it.

use std::fs;
use std::path::Path;

const LISTS: [&str; 9] = [
    "requirements.txt",
    "pyproject.toml",
    "Pipfile",
    "Pipfile.lock",
    "poetry.lock",
    "uv.lock",
    "setup.py",
    "environment.yml",
    "environment.yaml",
];

/// Whether the project says itself which libraries it needs.
pub fn has_library_list(project: &Path) -> bool {
    LISTS
        .iter()
        .any(|name| project.join(name).symlink_metadata().is_ok())
}

/// The installed libraries in the form `pip install -r` reads. `None` if this is
/// not a Python environment or nothing is installed in it.
pub fn installed_libraries(venv: &Path) -> Option<String> {
    let folders = |dir: &Path| {
        let items = fs::read_dir(dir).into_iter().flatten().flatten();
        items.map(|e| e.path()).collect::<Vec<_>>()
    };
    let mut places = vec![venv.join("Lib/site-packages")];
    places.extend(
        folders(&venv.join("lib"))
            .iter()
            .map(|p| p.join("site-packages")),
    );
    let mut lines: Vec<String> = places
        .iter()
        .flat_map(|place| folders(place))
        .filter_map(|info| {
            let name = info.file_name()?.to_str()?.strip_suffix(".dist-info")?;
            let (name, version) = name.rsplit_once('-')?;
            if matches!(name, "pip" | "setuptools" | "wheel") {
                return None;
            }
            // Installed from a folder or an address, so the name alone finds something else.
            let elsewhere = info.join("direct_url.json").exists();
            let mark = if elsewhere { "# not from PyPI: " } else { "" };
            Some(format!("{mark}{}=={version}", name.replace('_', "-")))
        })
        .collect();
    lines.sort_by_key(|line| line.to_lowercase());
    lines.dedup();
    let config = fs::read_to_string(venv.join("pyvenv.cfg")).unwrap_or_default();
    let version = config.lines().find_map(|line| {
        let (key, version) = line.split_once('=')?;
        matches!(key.trim(), "version" | "version_info").then(|| version.trim())
    });
    let head = version.map_or(String::new(), |v| format!("# Python {v}\n"));
    (!lines.is_empty()).then(|| head + &lines.join("\n") + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_of_an_environment() {
        let dir = tempfile::tempdir().unwrap();
        let site = dir.path().join(".venv/lib/python3.13/site-packages");
        for name in [
            "typing_extensions-4.15.0",
            "Django-5.2",
            "pip-25.1",
            "mine-0.1",
        ] {
            fs::create_dir_all(site.join(format!("{name}.dist-info"))).unwrap();
        }
        fs::write(site.join("mine-0.1.dist-info/direct_url.json"), "{}").unwrap();
        fs::write(
            dir.path().join(".venv/pyvenv.cfg"),
            "home = /usr/bin\nversion = 3.13.5\n",
        )
        .unwrap();
        assert_eq!(
            installed_libraries(&dir.path().join(".venv")).unwrap(),
            "# Python 3.13.5\n# not from PyPI: mine==0.1\nDjango==5.2\ntyping-extensions==4.15.0\n"
        );
        assert!(installed_libraries(dir.path()).is_none());
        assert!(!has_library_list(dir.path()));
        fs::write(dir.path().join("pyproject.toml"), "").unwrap();
        assert!(has_library_list(dir.path()));
    }
}
