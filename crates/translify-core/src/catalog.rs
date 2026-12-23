//! Translation catalogs: finding the JSON files of each language, loading them, flattening their
//! keys to dot keys, and changing their text without reformatting it.
//!
//! A language has one file (`messages/en.json`) or one directory (`messages/en/auth.json`, the
//! file name being the file's group). In both layouts a file holds full dot keys: the keys of
//! `messages/en/auth.json` start with `auth.` only if its JSON does.
//!
//! Commands that change catalogs return a [`Plan`] (the files to write and remove) that
//! [`Plan::apply`] carries out, so that `--dry-run` and tests need no disk access.

mod edit;
mod pairing;
mod raw;

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::io;
use std::path::{Component, Path, PathBuf};

use globset::{GlobBuilder, GlobSetBuilder};
use indexmap::IndexMap;
use serde_json::{Map, Value};
use translify_config::Translations;

pub(crate) use edit::duplicate_declarations;
pub use edit::{Added, Style, add_keys, blank_values, quote, remove_duplicate_keys, remove_keys, render, set_values, sort_keys, utf16_cmp};
pub use pairing::{KeyConflict, References, key_conflicts};
pub use raw::SyntaxError;
pub(crate) use raw::{BYTE_ORDER_MARK, Lines};

/// A problem with catalogs.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file or directory could not be read.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// A file could not be written or removed.
    #[error("cannot write {}: {source}", path.display())]
    Write {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// A catalog is not valid JSON.
    #[error("{}: invalid JSON: {source}", path.display())]
    InvalidJson {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: SyntaxError,
    },
    /// A catalog's root value is not an object.
    #[error("{}: the root value must be an object", path.display())]
    NotAnObject {
        /// The file.
        path: PathBuf,
    },
    /// A pattern of `translations.files` is not a valid glob.
    #[error("invalid glob pattern `{pattern}`: {message}")]
    Glob {
        /// The pattern.
        pattern: String,
        /// Why it is invalid.
        message: String,
    },
    /// The default language has no catalog.
    #[error("no translation files found for the default language \"{0}\"")]
    NoDefaultFiles(String),
    /// A translated file has no source beside it, and the project has several catalogs.
    #[error(
        "{file}: cannot tell which source texts it translates. {expected} does not exist, and the project has several catalogs: {}. \
         Create {expected}, or leave the file out with `!{file}` in translations.files",
        preview(sources)
    )]
    UnpairedCatalog {
        /// The translated file, relative to the project root.
        file: String,
        /// Where its source would be.
        expected: String,
        /// The default language's files.
        sources: Vec<String>,
    },
    /// `audit-fix` was asked for a fix it does not have.
    #[error("unsupported fix \"{0}\"; supported: missing, unused, duplicate-keys, locale-consistency")]
    UnsupportedFix(String),
    /// `split-translations` was given a depth of 0.
    #[error("the split depth must be an integer greater than 0")]
    InvalidDepth,
}

/// The first files of a list, with a count of the rest.
fn preview(files: &[String]) -> String {
    const LIMIT: usize = 5;
    let shown = files.iter().take(LIMIT).map(String::as_str).collect::<Vec<_>>().join(", ");
    match files.len().saturating_sub(LIMIT) {
        0 => shown,
        rest => format!("{shown} and {rest} more"),
    }
}

/// A loaded catalog file.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogFile {
    /// The file: the project root joined with [`relative`](Self::relative).
    pub path: PathBuf,
    /// The path relative to the project root, with `/` separators.
    pub relative: String,
    /// The language, as a BCP 47 tag such as `en` or `pt-BR`.
    pub language: String,
    /// With one directory per language, the file's path inside it without `.json` (`auth`,
    /// `auth/login`); `None` for a language's single file.
    pub group: Option<String>,
    /// The raw text.
    pub text: String,
    /// The parsed content. Of a key declared twice, the last value stays, at the place of the
    /// first, as `JSON.parse` does.
    pub data: Map<String, Value>,
}

impl CatalogFile {
    /// Parses a catalog's text. Its language and group come from its relative path, as
    /// [`language_from_path`] and [`group_from_path`] read it.
    pub fn parse(root: &Path, relative: &str, text: String) -> Result<Self, Error> {
        let relative = relative.replace('\\', "/");
        let path = root.join(&relative);
        let json = text.strip_prefix(raw::BYTE_ORDER_MARK).unwrap_or(&text);
        let data = match serde_json::from_str::<Value>(json) {
            Ok(Value::Object(data)) => data,
            Ok(_) => return Err(Error::NotAnObject { path }),
            Err(error) => {
                let source = raw::parse(&text).err().unwrap_or(SyntaxError { offset: 0, message: error.to_string() });
                return Err(Error::InvalidJson { path, source });
            }
        };
        let language = language_from_path(&relative);
        let group = group_from_path(&relative, &language);
        Ok(Self { path, relative, language, group, text, data })
    }

    /// The flattened content: dot keys and their values as strings.
    pub fn flat(&self) -> IndexMap<String, String> {
        flatten(&self.data)
    }

    /// The file's formatting.
    pub fn style(&self) -> Style {
        Style::detect(&self.text)
    }
}

/// Finds and loads the catalogs of a project: the files matching `translations.files`, sorted
/// by path. A file whose path has a directory named after the default language marks that
/// directory's parent as holding one directory per language, so that group files with short
/// names (`messages/en/faq.json`) are not taken for languages.
pub fn load(root: &Path, translations: &Translations) -> Result<Vec<CatalogFile>, Error> {
    let mut files = Vec::new();
    for path in discover(root, &translations.files)? {
        let text = std::fs::read_to_string(&path).map_err(|source| Error::Read { path: path.clone(), source })?;
        let relative = relative_to(root, &path);
        files.push(CatalogFile::parse(root, &relative, text)?);
    }
    apply_language_directories(&mut files, &translations.default_language);
    Ok(files)
}

/// Finds the files matching glob patterns relative to `root`, sorted. As in Translify 1,
/// `*` and `**` skip names starting with a dot unless the pattern names them, and a pattern
/// starting with `!` excludes files.
pub fn discover(root: &Path, patterns: &[String]) -> Result<Vec<PathBuf>, Error> {
    let mut excludes = GlobSetBuilder::new();
    let mut includes = Vec::new();
    for pattern in patterns {
        let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
        if let Some(excluded) = pattern.strip_prefix('!') {
            excludes.add(glob(excluded.strip_prefix("./").unwrap_or(excluded))?);
        } else {
            includes.push(pattern.to_owned());
        }
    }
    let excludes = excludes.build().map_err(|error| Error::Glob { pattern: patterns.join(", "), message: error.to_string() })?;

    // Sorted as strings, as Translify 1 sorts them: `en.json` before `en/auth.json`.
    let mut found: BTreeSet<String> = BTreeSet::new();
    for pattern in &includes {
        let matcher = glob(pattern)?.compile_matcher();
        let base = root.join(literal_base(pattern));
        if !base.exists() {
            continue;
        }
        let walker = ignore::WalkBuilder::new(&base).standard_filters(false).hidden(false).follow_links(true).build();
        for entry in walker {
            let entry = entry.map_err(|error| Error::Read { path: base.clone(), source: io::Error::other(error.to_string()) })?;
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            let relative = relative_to(root, entry.path());
            if matcher.is_match(&relative) && !excludes.is_match(&relative) && dots_allowed(&relative, pattern) {
                found.insert(relative);
            }
        }
    }
    Ok(found.into_iter().map(|relative| root.join(relative)).collect())
}

fn glob(pattern: &str) -> Result<globset::Glob, Error> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .map_err(|error| Error::Glob { pattern: pattern.to_owned(), message: error.to_string() })
}

/// The directories of a pattern before its first wildcard.
fn literal_base(pattern: &str) -> String {
    let segments: Vec<&str> = pattern.split('/').collect();
    let literal = segments
        .iter()
        .take(segments.len().saturating_sub(1))
        .take_while(|segment| !segment.contains(['*', '?', '[', ']', '{', '}', '\\']))
        .copied()
        .collect::<Vec<_>>();
    literal.join("/")
}

fn dots_allowed(relative: &str, pattern: &str) -> bool {
    let named: Vec<&str> = pattern.split('/').collect();
    relative.split('/').all(|segment| !segment.starts_with('.') || named.contains(&segment))
}

fn relative_to(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.components().map(|component| component.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The language of a catalog path, as Translify 1 infers it: the file name without `.json` if
/// it looks like a language tag, otherwise the nearest directory that does, otherwise the
/// file name.
pub fn language_from_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|part| !part.is_empty()).collect();
    let basename = parts.last().copied().unwrap_or(&normalized);
    let stem = basename.strip_suffix(".json").unwrap_or(basename);
    if is_language_tag(stem) {
        return stem.to_owned();
    }
    parts.iter().rev().skip(1).find(|part| is_language_tag(part)).map_or_else(|| stem.to_owned(), |part| (*part).to_owned())
}

/// The group of a catalog path in a language's directory: the path after the language's
/// directory, without `.json`; `None` when the file name is the language.
pub fn group_from_path(path: &str, language: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|part| !part.is_empty()).collect();
    let (basename, directories) = parts.split_last()?;
    if basename.strip_suffix(".json").unwrap_or(basename) == language {
        return None;
    }
    let position = directories.iter().rposition(|part| *part == language)?;
    let rest = parts[position + 1..].join("/");
    Some(rest.strip_suffix(".json").unwrap_or(&rest).to_owned())
}

/// Whether a string looks like a BCP 47 language tag, as Translify 1 checks it: two or three
/// lowercase letters, then subtags of 2 to 8 letters or digits after `-` or `_`.
pub fn is_language_tag(value: &str) -> bool {
    let mut parts = value.split(['-', '_']);
    let primary = parts.next().unwrap_or_default();
    (2..=3).contains(&primary.len())
        && primary.bytes().all(|byte| byte.is_ascii_lowercase())
        && parts.all(|part| (2..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

fn apply_language_directories(files: &mut [CatalogFile], default_language: &str) {
    let mut roots = BTreeSet::new();
    for file in files.iter() {
        let parts: Vec<&str> = file.relative.split('/').collect();
        for (position, part) in parts.iter().enumerate().take(parts.len().saturating_sub(1)) {
            if *part == default_language {
                roots.insert(parts[..position].join("/"));
            }
        }
    }
    for file in files.iter_mut() {
        let parts: Vec<&str> = file.relative.split('/').collect();
        for root in roots.iter().rev() {
            let depth = if root.is_empty() { 0 } else { root.split('/').count() };
            let under_root = root.is_empty() || file.relative.starts_with(&format!("{root}/"));
            if under_root && depth + 1 < parts.len() && is_language_tag(parts[depth]) {
                let rest = parts[depth + 1..].join("/");
                file.language = parts[depth].to_owned();
                file.group = Some(rest.strip_suffix(".json").unwrap_or(&rest).to_owned());
                break;
            }
        }
    }
}

/// Flattens nested objects to dot keys, in document order. Values that are not objects become
/// strings as JavaScript's `String()` makes them; `null` becomes `""`.
pub fn flatten(data: &Map<String, Value>) -> IndexMap<String, String> {
    fn walk(data: &Map<String, Value>, prefix: &str, out: &mut IndexMap<String, String>) {
        for (key, value) in data {
            let dot_key = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
            match value {
                Value::Object(child) => walk(child, &dot_key, out),
                other => {
                    out.insert(dot_key, js_string(other));
                }
            }
        }
    }
    let mut out = IndexMap::new();
    walk(data, "", &mut out);
    out
}

/// Rebuilds nested objects from dot keys. A key whose parent holds a string replaces it, as in
/// Translify 1.
pub fn unflatten(flat: &IndexMap<String, String>) -> Map<String, Value> {
    let mut out = Map::new();
    'keys: for (key, value) in flat {
        let parts: Vec<&str> = key.split('.').collect();
        let Some((last, parents)) = parts.split_last() else { continue };
        let mut current = &mut out;
        for part in parents {
            let slot = current.entry((*part).to_owned()).or_insert_with(|| Value::Object(Map::new()));
            if !slot.is_object() {
                *slot = Value::Object(Map::new());
            }
            let Value::Object(child) = slot else { continue 'keys };
            current = child;
        }
        current.insert((*last).to_owned(), Value::String(value.clone()));
    }
    out
}

/// Merges `source` into `target`: objects merge recursively, anything else replaces. New keys
/// go last; existing keys keep their place.
pub fn deep_merge(target: &mut Map<String, Value>, source: &Map<String, Value>) {
    for (key, value) in source {
        match (target.get_mut(key), value) {
            (Some(Value::Object(existing)), Value::Object(incoming)) => deep_merge(existing, incoming),
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

/// The files of each language, languages in the order they first appear.
pub fn by_language(files: &[CatalogFile]) -> IndexMap<&str, Vec<&CatalogFile>> {
    let mut out: IndexMap<&str, Vec<&CatalogFile>> = IndexMap::new();
    for file in files {
        out.entry(file.language.as_str()).or_default().push(file);
    }
    out
}

/// The merged content of files, in order.
pub fn merge(files: &[&CatalogFile]) -> Map<String, Value> {
    let mut merged = Map::new();
    for file in files {
        deep_merge(&mut merged, &file.data);
    }
    merged
}

/// The flattened, merged content of one language's files.
pub fn language_flat(files: &[CatalogFile], language: &str) -> IndexMap<String, String> {
    let files: Vec<&CatalogFile> = files.iter().filter(|file| file.language == language).collect();
    flatten(&merge(&files))
}

/// A JSON value as JavaScript's `String()` writes it, `null` giving `""`.
pub fn js_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(string) => string.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => js_number(number),
        Value::Array(elements) => elements.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

fn js_number(number: &serde_json::Number) -> String {
    if number.is_i64() || number.is_u64() {
        return number.to_string();
    }
    match number.as_f64() {
        Some(float) if float.trunc() == float && float.abs() < 1e21 => format!("{float:.0}"),
        Some(float) => float.to_string(),
        None => number.to_string(),
    }
}

/// Orders strings as `String.prototype.localeCompare` does with the root collation, for the
/// characters keys and paths use: whitespace, then punctuation and symbols, then digits, then
/// letters, case-insensitively first and lowercase before uppercase on ties.
pub fn locale_compare(a: &str, b: &str) -> Ordering {
    let primary = |text: &str| text.chars().map(collation_weight).collect::<Vec<_>>();
    primary(a)
        .cmp(&primary(b))
        .then_with(|| {
            let case = |text: &str| text.chars().map(char::is_uppercase).collect::<Vec<_>>();
            case(a).cmp(&case(b))
        })
        .then_with(|| utf16_cmp(a, b))
}

/// The ASCII punctuation and symbols in the order of the root collation.
const PUNCTUATION_ORDER: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn collation_weight(character: char) -> (u8, u32) {
    if character.is_whitespace() {
        return (0, u32::from(character));
    }
    if let Some(position) = PUNCTUATION_ORDER.find(character) {
        return (1, u32::try_from(position).unwrap_or(u32::MAX));
    }
    if character.is_ascii_digit() {
        return (3, u32::from(character));
    }
    if character.is_alphabetic() {
        return (4, character.to_lowercase().next().map_or(u32::from(character), u32::from));
    }
    (2, u32::from(character))
}

/// Files to write and remove.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Files to write, sorted by path.
    pub writes: Vec<FileWrite>,
    /// Files to remove, sorted by path.
    pub removals: Vec<PathBuf>,
}

/// A file to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileWrite {
    /// The file.
    pub path: PathBuf,
    /// Its new content.
    pub text: String,
    /// Whether the file does not exist yet.
    pub created: bool,
}

impl Plan {
    /// Whether the plan changes nothing.
    pub fn is_empty(&self) -> bool {
        self.writes.is_empty() && self.removals.is_empty()
    }

    /// Writes and removes the files, creating missing directories.
    pub fn apply(&self) -> Result<(), Error> {
        for write in &self.writes {
            if let Some(parent) = write.path.parent() {
                std::fs::create_dir_all(parent).map_err(|source| Error::Write { path: parent.to_path_buf(), source })?;
            }
            std::fs::write(&write.path, &write.text).map_err(|source| Error::Write { path: write.path.clone(), source })?;
        }
        for path in &self.removals {
            match std::fs::remove_file(path) {
                Err(source) if source.kind() != io::ErrorKind::NotFound => return Err(Error::Write { path: path.clone(), source }),
                _ => {}
            }
        }
        Ok(())
    }
}

/// Catalog texts being changed in memory, so that several fixes compose before anything is
/// written.
#[derive(Debug, Default)]
pub(crate) struct Workspace {
    files: IndexMap<PathBuf, Working>,
}

#[derive(Debug)]
struct Working {
    original: Option<String>,
    text: String,
    style: Style,
}

impl Workspace {
    pub fn new(files: &[CatalogFile]) -> Self {
        let mut workspace = Self::default();
        for file in files {
            let working = Working { original: Some(file.text.clone()), text: file.text.clone(), style: file.style() };
            workspace.files.insert(normalize(&file.path), working);
        }
        workspace
    }

    /// The working copy of a file: loaded, read from disk, or a new empty catalog in `style`.
    fn entry(&mut self, path: &Path, style: &Style) -> Result<&mut Working, Error> {
        let path = normalize(path);
        if !self.files.contains_key(&path) {
            let working = match std::fs::read_to_string(&path) {
                Ok(text) => Working { original: Some(text.clone()), style: Style::detect(&text), text },
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let text = if style.final_newline { format!("{{}}{}", style.eol) } else { "{}".to_owned() };
                    Working { original: None, text, style: style.clone() }
                }
                Err(source) => return Err(Error::Read { path, source }),
            };
            self.files.insert(path.clone(), working);
        }
        self.files.get_mut(&path).ok_or_else(|| Error::Read { path, source: io::ErrorKind::NotFound.into() })
    }

    /// Adds keys to a file, creating it in `style` if needed.
    pub fn add(&mut self, path: &Path, style: &Style, additions: &[(String, String)]) -> Result<Added, Error> {
        let working = self.entry(path, style)?;
        let added =
            add_keys(&working.text, &working.style, additions).map_err(|source| Error::InvalidJson { path: path.to_path_buf(), source })?;
        working.text.clone_from(&added.text);
        Ok(added)
    }

    /// Applies a text transformation to a file already in the workspace.
    pub fn transform(&mut self, path: &Path, change: impl FnOnce(&str) -> Result<String, SyntaxError>) -> Result<(), Error> {
        let path = normalize(path);
        if let Some(working) = self.files.get_mut(&path) {
            working.text = change(&working.text).map_err(|source| Error::InvalidJson { path: path.clone(), source })?;
        }
        Ok(())
    }

    /// The files whose text changed.
    pub fn into_plan(self) -> Plan {
        let mut writes: Vec<FileWrite> = self
            .files
            .into_iter()
            .filter(|(_, working)| working.original.as_deref() != Some(working.text.as_str()))
            .map(|(path, working)| FileWrite { path, created: working.original.is_none(), text: working.text })
            .collect();
        writes.sort_by(|a, b| a.path.cmp(&b.path));
        Plan { writes, removals: Vec::new() }
    }
}

/// Resolves `.` and `..` without touching the disk.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A path pattern resolved against the project root.
pub(crate) fn resolve(root: &Path, path: &str) -> PathBuf {
    normalize(&root.join(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_like_locale_compare() {
        // The order Node.js 24 gives with `a.localeCompare(b)`.
        let expected = [
            "a b",
            "a,b",
            "a;b",
            "a:b",
            "a!b",
            "a?b",
            "a.b",
            "a'b",
            "a\"b",
            "a(b",
            "a[b",
            "a{b",
            "a@b",
            "a*b",
            "a/b",
            "a\\b",
            "a&b",
            "a#b",
            "a%b",
            "a`b",
            "a^b",
            "a+b",
            "a<b",
            "a=b",
            "a|b",
            "a~b",
            "a$b",
            "a0",
            "ab",
            "aB",
            "ab0",
            "e",
            "E",
            "f",
            "home_x",
            "home-x",
            "Home.a",
            "home.title",
            "home.Title",
            "home1",
            "homeZ",
            "z",
        ];
        let mut keys = expected.to_vec();
        keys.reverse();
        keys.sort_by(|a, b| locale_compare(a, b));
        assert_eq!(keys, expected);
    }

    #[test]
    fn converts_values_like_javascript() {
        let value = serde_json::json!([1, 2.5, 3.0, null, true, "x", {"a": 1}]);
        assert_eq!(js_string(&value), "1,2.5,3,,true,x,[object Object]");
    }

    #[test]
    fn finds_literal_bases() {
        assert_eq!(literal_base("messages/**/*.json"), "messages");
        assert_eq!(literal_base("a/b/{en,fr}.json"), "a/b");
        assert_eq!(literal_base("*.json"), "");
        assert_eq!(literal_base("messages/en.json"), "messages");
    }

    #[test]
    fn normalizes_paths() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), PathBuf::from("/a/c"));
    }
}
