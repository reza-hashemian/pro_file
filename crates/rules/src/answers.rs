//! Puts a person's answers into a rules file, without touching their own lines.

use std::path::Path;
use toml_edit::{Array, DocumentMut, Item, TableLike, table, value};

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
    fn a_short_file_keeps_its_defaults() {
        let start = sample();
        let short = &start[..start.find("[ignore]").unwrap()];
        let text = decide(short, &[Path::new("a.db")], &[]).unwrap();
        let keep = Config::parse(&text).unwrap().ignore.always_keep;
        assert_eq!(keep, [".env*", "*.sqlite", "/a.db"]);
    }
}
