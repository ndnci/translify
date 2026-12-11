//! Checks of catalogs against the code and against each other: unused keys, missing keys,
//! duplicate values, keys declared twice, and keys not mirrored in every language.
//!
//! The results serialize with the field names of Translify 1 reports (`--output report.json`).
//! A language's files are checked as one catalog: their contents are merged.

use std::collections::HashSet;
use std::path::PathBuf;

use indexmap::IndexMap;
use serde::Serialize;

use crate::catalog::{self, CatalogFile, Lines};
use crate::{Entry, EntryKind};

/// A key defined in a catalog and used nowhere in the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnusedKey {
    /// The dot key.
    pub key: String,
    /// The catalog's language.
    pub language: String,
    /// The catalog file.
    pub file: PathBuf,
    /// Its value.
    pub value: String,
}

/// A key used in the code and missing from a language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingKey {
    /// The dot key.
    pub key: String,
    /// The language missing it.
    pub language: String,
    /// The language's first catalog file.
    pub file: PathBuf,
    /// The source file of its first use.
    pub source_file: PathBuf,
    /// The line of its first use.
    pub source_line: u32,
}

/// One value shared by several keys of a language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateValue {
    /// The value.
    pub value: String,
    /// The keys sharing it, in catalog order.
    pub keys: Vec<String>,
    /// The language.
    pub language: String,
    /// The language's first catalog file.
    pub file: PathBuf,
}

/// A key declared more than once in one file: a JSON parser keeps only the last declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateKey {
    /// The dot key; array indices are segments.
    pub key: String,
    /// The catalog file.
    pub file: PathBuf,
    /// Where each declaration starts.
    pub occurrences: Vec<Position>,
}

/// A place in a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Position {
    /// 1-based line.
    pub line: u32,
    /// 0-based column, in UTF-16 code units.
    pub column: u32,
}

/// A key some languages have and others lack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocaleInconsistency {
    /// The dot key.
    pub key: String,
    /// The languages lacking it.
    pub missing_in: Vec<String>,
    /// The languages having it.
    pub present_in: Vec<String>,
}

/// Every check at once, as `audit` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    /// When the audit ran, as an ISO 8601 date and time.
    pub timestamp: String,
    /// The number of catalog files.
    pub total_files: usize,
    /// The number of distinct keys used in the code.
    pub total_keys: usize,
    /// See [`unused_keys`].
    pub unused_keys: Vec<UnusedKey>,
    /// See [`missing_keys`].
    pub missing_keys: Vec<MissingKey>,
    /// See [`duplicate_values`].
    pub duplicate_values: Vec<DuplicateValue>,
    /// See [`duplicate_keys`].
    pub duplicate_keys: Vec<DuplicateKey>,
    /// See [`locale_inconsistencies`].
    pub locale_inconsistencies: Vec<LocaleInconsistency>,
    /// The hardcoded text found in the code.
    pub hardcoded_text: Vec<Entry>,
}

impl Audit {
    /// The number of problems found.
    pub fn issue_count(&self) -> usize {
        self.unused_keys.len()
            + self.missing_keys.len()
            + self.duplicate_values.len()
            + self.duplicate_keys.len()
            + self.locale_inconsistencies.len()
            + self.hardcoded_text.len()
    }
}

/// Runs every check. `timestamp` is copied into the report.
pub fn audit(files: &[CatalogFile], entries: &[Entry], default_language: &str, timestamp: impl Into<String>) -> Audit {
    Audit {
        timestamp: timestamp.into(),
        total_files: files.len(),
        total_keys: used_keys(entries).len(),
        unused_keys: unused_keys(files, entries),
        missing_keys: missing_keys(files, entries),
        duplicate_values: duplicate_values(files),
        duplicate_keys: duplicate_keys(files),
        locale_inconsistencies: locale_inconsistencies(files, default_language),
        hardcoded_text: entries.iter().filter(|entry| entry.kind == EntryKind::HardcodedText).cloned().collect(),
    }
}

/// The distinct keys of the translation calls, in order of first use.
pub fn used_keys(entries: &[Entry]) -> Vec<&str> {
    let mut seen = HashSet::new();
    entries
        .iter()
        .filter(|entry| entry.kind == EntryKind::TranslationCall)
        .map(|entry| entry.key.as_str())
        .filter(|key| seen.insert(*key))
        .collect()
}

/// The keys of each file that no translation call uses, file by file.
pub fn unused_keys(files: &[CatalogFile], entries: &[Entry]) -> Vec<UnusedKey> {
    let used: HashSet<&str> = used_keys(entries).into_iter().collect();
    let mut results = Vec::new();
    for file in files {
        for (key, value) in file.flat() {
            if !used.contains(key.as_str()) {
                results.push(UnusedKey { key, language: file.language.clone(), file: file.path.clone(), value });
            }
        }
    }
    results
}

/// The keys of translation calls missing from each language, once per key and language.
pub fn missing_keys(files: &[CatalogFile], entries: &[Entry]) -> Vec<MissingKey> {
    let mut results = Vec::new();
    for (language, language_files) in catalog::by_language(files) {
        let defined = catalog::flatten(&catalog::merge(&language_files));
        let mut seen = HashSet::new();
        for entry in entries.iter().filter(|entry| entry.kind == EntryKind::TranslationCall) {
            if !defined.contains_key(&entry.key) && seen.insert(entry.key.as_str()) {
                results.push(MissingKey {
                    key: entry.key.clone(),
                    language: language.to_owned(),
                    file: language_files[0].path.clone(),
                    source_file: entry.file.clone(),
                    source_line: entry.line,
                });
            }
        }
    }
    results
}

/// The values shared by several keys of one language, empty values aside.
pub fn duplicate_values(files: &[CatalogFile]) -> Vec<DuplicateValue> {
    let mut results = Vec::new();
    for (language, language_files) in catalog::by_language(files) {
        let mut by_value: IndexMap<String, Vec<String>> = IndexMap::new();
        for (key, value) in catalog::flatten(&catalog::merge(&language_files)) {
            if !is_blank(&value) {
                by_value.entry(value).or_default().push(key);
            }
        }
        for (value, keys) in by_value {
            if keys.len() > 1 {
                results.push(DuplicateValue { value, keys, language: language.to_owned(), file: language_files[0].path.clone() });
            }
        }
    }
    results
}

/// The keys declared more than once in a file's raw text, which parsing hides.
pub fn duplicate_keys(files: &[CatalogFile]) -> Vec<DuplicateKey> {
    let mut results = Vec::new();
    for file in files {
        let Ok(declarations) = catalog::duplicate_declarations(&file.text) else { continue };
        let lines = Lines::new(&file.text);
        for declaration in declarations {
            let occurrences = declaration
                .offsets
                .iter()
                .map(|offset| {
                    let (line, column) = lines.position(*offset);
                    Position { line, column }
                })
                .collect();
            results.push(DuplicateKey { key: declaration.path, file: file.path.clone(), occurrences });
        }
    }
    results
}

/// The keys that some languages have and others lack, sorted by key. Keys the default language
/// lacks are left to [`missing_keys`]. Nothing is reported with fewer than two files.
pub fn locale_inconsistencies(files: &[CatalogFile], default_language: &str) -> Vec<LocaleInconsistency> {
    if files.len() < 2 {
        return Vec::new();
    }
    let flats: Vec<(&str, IndexMap<String, String>)> = catalog::by_language(files)
        .into_iter()
        .map(|(language, language_files)| (language, catalog::flatten(&catalog::merge(&language_files))))
        .collect();
    let has_default = flats.iter().any(|(language, _)| *language == default_language);

    let mut keys: IndexMap<&str, ()> = IndexMap::new();
    for (_, flat) in &flats {
        for key in flat.keys() {
            keys.insert(key.as_str(), ());
        }
    }

    let mut results = Vec::new();
    for key in keys.keys() {
        let mut present_in = Vec::new();
        let mut missing_in = Vec::new();
        for (language, flat) in &flats {
            if flat.contains_key(*key) { &mut present_in } else { &mut missing_in }.push((*language).to_owned());
        }
        if missing_in.is_empty() || (has_default && !present_in.iter().any(|language| language == default_language)) {
            continue;
        }
        results.push(LocaleInconsistency { key: (*key).to_owned(), missing_in, present_in });
    }
    results.sort_by(|a, b| catalog::locale_compare(&a.key, &b.key));
    results
}

/// Whether a value is empty once trimmed as JavaScript's `trim` trims.
pub(crate) fn is_blank(value: &str) -> bool {
    value.trim_matches(|character: char| character.is_whitespace() || character == catalog::BYTE_ORDER_MARK).is_empty()
}
