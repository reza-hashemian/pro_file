//! Puts a person's answers into a rules file, without touching their own lines.

use std::path::Path;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike, table, value};

use crate::{Config, ConfigError, config::Ignore};

/// A pattern for exactly this file.
fn pattern_for(rel: &Path) -> String {
    let parts: Vec<_> = rel.iter().map(|p| p.to_string_lossy()).collect();
    // The slash in front ties it to the source folder, also for files right in it.
    let path = format!("/{}", globset::escape(&parts.join("/")));
    // Bytes that are not text cannot be written in a rules file.
    path.replace('\u{FFFD}', "*")
}

fn add(ignore: &mut dyn TableLike, key: &str, start: Vec<String>, files: &[&Path]) -> Option<()> {
    if files.is_empty() {
        return Some(());
    }
    if !ignore.contains_key(key) {
        ignore.insert(key, value(start.into_iter().collect::<Array>()));
    }
    let list = ignore.get_mut(key).and_then(Item::as_array_mut)?;
    for file in files {
        list.push(pattern_for(file));
    }
    Some(())
}

/// Files to keep whatever an ignore file says, and files nobody needs.
/// Paths are relative to the source.
pub fn decide(text: &str, keep: &[&Path], drop: &[&Path]) -> Result<String, ConfigError> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| ConfigError::Invalid(e.to_string()))?;
    let usual = Ignore::default().always_keep;
    doc.entry("ignore")
        .or_insert_with(table)
        .as_table_like_mut()
        .and_then(|ignore| {
            add(ignore, "always_keep", usual, keep)?;
            add(ignore, "not_needed", Vec::new(), drop)
        })
        .ok_or_else(|| ConfigError::Invalid("`ignore` does not look as expected".into()))?;
    let text = doc.to_string();
    Config::parse(&text)?;
    Ok(text)
}

/// Which files are encrypted, and with which key.
pub fn encrypt(text: &str, patterns: &[String], key: &str) -> Result<String, ConfigError> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| ConfigError::Invalid(e.to_string()))?;
    let part = doc.entry("encrypt").or_insert_with(table);
    let part = part
        .as_table_like_mut()
        .ok_or_else(|| ConfigError::Invalid("`encrypt` does not look as expected".into()))?;
    part.insert("match", value(patterns.iter().collect::<Array>()));
    part.insert("key", value(key));
    let text = doc.to_string();
    Config::parse(&text)?;
    Ok(text)
}

fn plain(from: &toml::Value) -> Option<toml_edit::Value> {
    Some(match from {
        toml::Value::String(text) => text.as_str().into(),
        toml::Value::Integer(n) => (*n).into(),
        toml::Value::Float(n) => (*n).into(),
        toml::Value::Boolean(on) => (*on).into(),
        toml::Value::Array(list) => list
            .iter()
            .map(plain)
            .collect::<Option<Array>>()
            .map(toml_edit::Value::Array)?,
        _ => return None,
    })
}

/// Writes a value where the old one was, so a comment behind it stays.
fn put(table: &mut dyn TableLike, key: &str, new: toml_edit::Value) {
    if let Some(old) = table.get_mut(key).and_then(Item::as_value_mut) {
        let around = old.decor().clone();
        *old = new;
        *old.decor_mut() = around;
    } else {
        table.insert(key, value(new));
    }
}

/// The groups of `compare`, each under the comment that stood at its place.
fn groups(old: Option<&Item>, list: &[toml::Value]) -> Option<Item> {
    if list.is_empty() {
        // No group at all would bring the usual ones back.
        return Some(value(Array::new()));
    }
    let old = old.and_then(Item::as_array_of_tables);
    let mut all = ArrayOfTables::new();
    for (i, group) in list.iter().enumerate() {
        let mut made = Table::new();
        for (key, new) in group.as_table()? {
            made.insert(key, value(plain(new)?));
        }
        *made.decor_mut() = match old.and_then(|o| o.get(i)) {
            Some(before) => before.decor().clone(),
            None => toml_edit::Decor::new("\n", ""),
        };
        all.push(made);
    }
    Some(Item::ArrayOfTables(all))
}

/// Changes a rules file until it says the same as `to`. Lines that already do
/// are left alone, with their comments.
pub fn change(text: &str, to: &Config) -> Result<String, ConfigError> {
    let odd = || ConfigError::Invalid("these rules cannot be written".into());
    let read = |config: &Config| match toml::Value::try_from(config) {
        Ok(toml::Value::Table(all)) => Ok(all),
        _ => Err(odd()),
    };
    let (now, to) = (read(&Config::parse(text)?)?, read(to)?);
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| ConfigError::Invalid(e.to_string()))?;
    for (key, new) in &to {
        if now.get(key) == Some(new) {
            continue;
        }
        match new {
            toml::Value::Table(part) => {
                let before = now.get(key).and_then(toml::Value::as_table);
                let place = doc.entry(key).or_insert_with(table);
                let place = place.as_table_like_mut().ok_or_else(odd)?;
                for (key, new) in part {
                    if before.and_then(|b| b.get(key)) != Some(new) {
                        put(place, key, plain(new).ok_or_else(odd)?);
                    }
                }
                for key in before.into_iter().flat_map(|b| b.keys()) {
                    if !part.contains_key(key) {
                        place.remove(key);
                    }
                }
            }
            toml::Value::Array(list) if key == "compare" => {
                let made = groups(doc.get(key), list).ok_or_else(odd)?;
                doc.insert(key, made);
            }
            _ => put(doc.as_table_mut(), key, plain(new).ok_or_else(odd)?),
        }
    }
    let text = doc.to_string();
    Config::parse(&text)?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Decision, Rules, Why, sample};
    use std::fs;

    #[test]
    fn answers_name_one_file_and_keep_the_comments() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("src");
        for folder in ["[02]-work", "2-work"] {
            fs::create_dir_all(source.join(folder)).unwrap();
            fs::write(source.join(folder).join("app.db"), "x").unwrap();
        }
        fs::write(source.join(".gitignore"), "*.db\n").unwrap();
        fs::write(source.join("old.db"), "x").unwrap();
        let start = crate::rules_for("t", &source, &dir.path().join("to"));
        let kept = Path::new("[02]-work").join("app.db");
        let text = decide(&start, &[&kept], &[Path::new("old.db")]).unwrap();
        assert!(
            text.contains("# kept even when .gitignore says no"),
            "{text}"
        );
        let rules = Rules::new(Config::parse(&text).unwrap()).unwrap();
        assert!(matches!(rules.explain(&kept), Decision::Include { .. }));
        let left_out = |rel: &str| match rules.explain(Path::new(rel)) {
            Decision::Exclude { why } => why,
            other => panic!("{other:?}"),
        };
        assert!(matches!(left_out("old.db"), Why::NotNeeded { .. }));
        assert!(matches!(left_out("2-work/app.db"), Why::IgnoreFile { .. }));
    }

    #[test]
    fn a_change_touches_only_its_own_line() {
        use crate::{CompareGroup, GoneFromSource, Method, Rebuildable};
        let start = sample();
        let mut config = Config::parse(&start).unwrap();
        assert_eq!(change(&start, &config).unwrap(), start);

        config.ignore.rebuildable = vec![Rebuildable::Rust];
        config.ignore.not_needed.push("*.log".into());
        config.safety.gone_from_src = GoneFromSource::Leave;
        config.safety.keep_days = 7;
        let text = change(&start, &config).unwrap();
        let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
        let (before, after) = (lines(&start), lines(&text));
        assert_eq!(before.len(), after.len(), "{text}");
        let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 4, "{text}");
        assert!(text.contains("# 0 keeps old versions forever"), "{text}");

        config.compare.push(CompareGroup {
            patterns: vec!["*.raw".into()],
            by: Method::Sample,
        });
        let text = change(&text, &config).unwrap();
        assert!(text.contains("# The first group that matches wins."));
        let same = |text: &str, config: &Config| {
            let read = |c: &Config| toml::Value::try_from(c).unwrap();
            assert_eq!(read(&Config::parse(text).unwrap()), read(config), "{text}");
        };
        same(&text, &config);

        config.compare.clear();
        config.destination.disk = Some("uuid:AB-1".into());
        config.destination.path = "copies".into();
        let text = change(&text, &config).unwrap();
        same(&text, &config);
        config.destination.disk = None;
        config.destination.path = config.source.join("x");
        same(&change(&text, &config).unwrap(), &config);

        // A file that says almost nothing gets only what differs.
        let short = &start[..start.find("[ignore]").unwrap()];
        let mut config = Config::parse(short).unwrap();
        config.ignore.gitignore = false;
        let text = change(short, &config).unwrap();
        let added = text.replace(short.trim_end(), "");
        assert_eq!(added.trim(), "[ignore]\ngitignore = false");
    }

    #[test]
    fn a_short_file_keeps_its_defaults() {
        let start = sample();
        let short = &start[..start.find("[ignore]").unwrap()];
        let text = decide(short, &[Path::new("a.db")], &[]).unwrap();
        let keep = Config::parse(&text).unwrap().ignore.always_keep;
        assert_eq!(keep, [".env*", "*.sqlite", "/a.db"]);
    }
}
