//! Environment variables of a project: the process's own, then those of its `.env` files.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// The `.env` files read, in order: a later file overrides an earlier one. `{mode}` is
/// `NODE_ENV` when it is set.
const FILES: [&str; 4] = [".env", ".env.local", ".env.{mode}", ".env.{mode}.local"];

/// The variables of the `.env` files of `root`. Variables of the process are not included.
pub fn dotenv(root: &Path) -> BTreeMap<String, String> {
    let mode = std::env::var("NODE_ENV").ok().filter(|mode| !mode.is_empty());
    let mut values = BTreeMap::new();
    for name in FILES {
        let name = match (&mode, name.contains("{mode}")) {
            (_, false) => name.to_owned(),
            (Some(mode), true) => name.replace("{mode}", mode),
            (None, true) => continue,
        };
        if let Ok(text) = fs::read_to_string(root.join(name)) {
            values.extend(parse(&text));
        }
    }
    values
}

/// The value of the variable `name`: the process's, or else the one of the `.env` files of
/// `root`. Empty values count as unset.
pub fn var(root: &Path, name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty()).or_else(|| dotenv(root).remove(name).filter(|value| !value.is_empty()))
}

/// Parses the text of a `.env` file: `KEY=value` lines, with optional `export`, quotes and
/// comments.
pub fn parse(text: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        let valid = key.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if valid {
            values.insert(key.to_owned(), value_of(value));
        }
    }
    values
}

fn value_of(raw: &str) -> String {
    let value = raw.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        }
        return out;
    }
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].to_owned();
    }
    // An unquoted value ends at a comment.
    let end = value
        .char_indices()
        .find(|&(index, c)| c == '#' && value[..index].ends_with(char::is_whitespace))
        .map_or(value.len(), |(index, _)| index);
    value[..end].trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dotenv_files() {
        let values =
            parse("# comment\nexport OPENAI_API_KEY=sk-1 # key\nQUOTED=\"a\\nb\"\nSINGLE='x # y'\n1BAD=no\nEMPTY=\nURL=http://x/#frag\n");
        assert_eq!(values["OPENAI_API_KEY"], "sk-1");
        assert_eq!(values["QUOTED"], "a\nb");
        assert_eq!(values["SINGLE"], "x # y");
        assert_eq!(values["EMPTY"], "");
        assert_eq!(values["URL"], "http://x/#frag");
        assert!(!values.contains_key("1BAD"));
    }

    #[test]
    fn later_files_override_earlier_ones() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), "A=1\nB=1\n").unwrap();
        fs::write(dir.path().join(".env.local"), "B=2\n").unwrap();
        let values = dotenv(dir.path());
        assert_eq!((values["A"].as_str(), values["B"].as_str()), ("1", "2"));
        assert_eq!(var(dir.path(), "B").as_deref(), Some("2"));
        assert_eq!(var(dir.path(), "TRANSLIFY_TEST_UNSET_VARIABLE"), None);
    }
}
