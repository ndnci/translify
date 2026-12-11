//! The fixes that write catalogs: `add-missing`, `audit-fix` and `add-languages`.
//!
//! Each returns a [`Plan`] of the files to write rather than writing them, and composes all of
//! its changes in memory first, so that one fix never overwrites another's. Files keep their
//! formatting: new keys go at the end of their deepest existing parent object, as Translify 1
//! puts them, in the file's indentation and line endings.

use std::collections::HashSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value};
use translify_config::Translations;

use crate::Entry;
use crate::catalog::{self, CatalogFile, Error, FileWrite, Plan, Style, Workspace};
use crate::detect;
use crate::split::{self, SplitOptions};

/// What a fix did to one catalog file, as Translify 1 reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    /// The file's language.
    pub language: String,
    /// The file.
    pub file: PathBuf,
    /// The keys added to it, in order.
    pub added: Vec<String>,
    /// The keys removed from it.
    pub removed: Vec<String>,
    /// The number of keys of the language already defined, counted for each of its files as
    /// Translify 1 counts it.
    pub unchanged: usize,
}

/// A key that cannot be added without overwriting something: it holds an object, or one of its
/// parents holds a value that is not an object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    /// The file the key was meant for.
    pub file: PathBuf,
    /// The dot key.
    pub key: String,
}

/// What `add-missing` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddMissingOutcome {
    /// The files to write.
    pub plan: Plan,
    /// One result per catalog file, new files included, sorted by path.
    pub results: Vec<SyncResult>,
    /// Keys left out because adding them would overwrite something.
    pub conflicts: Vec<Conflict>,
}

impl AddMissingOutcome {
    /// The number of keys added, across files.
    pub fn total_added(&self) -> usize {
        self.results.iter().map(|result| result.added.len()).sum()
    }
}

/// Adds the keys of translation calls missing from each language. Values are copied from the
/// default language, or empty with `empty` (always empty in the default language). Each key
/// goes to the file chosen as described in [`target_file`].
pub fn add_missing(
    root: &Path,
    files: &[CatalogFile],
    entries: &[Entry],
    translations: &Translations,
    empty: bool,
) -> Result<AddMissingOutcome, Error> {
    let router = Router::new(root, files, translations);
    let mut workspace = Workspace::new(files);
    let (results, conflicts) = add_missing_into(&mut workspace, &router, files, entries, empty)?;
    Ok(AddMissingOutcome { plan: workspace.into_plan(), results, conflicts })
}

fn add_missing_into(
    workspace: &mut Workspace,
    router: &Router<'_>,
    files: &[CatalogFile],
    entries: &[Entry],
    empty: bool,
) -> Result<(Vec<SyncResult>, Vec<Conflict>), Error> {
    let keys = detect::used_keys(entries);
    let mut results: IndexMap<PathBuf, SyncResult> = IndexMap::new();
    let mut conflicts = Vec::new();
    for (language, language_files) in catalog::by_language(files) {
        let flat = catalog::flatten(&catalog::merge(&language_files));
        let mut unchanged = 0;
        let mut additions: IndexMap<PathBuf, Vec<(String, String)>> = IndexMap::new();
        for key in &keys {
            if flat.contains_key(*key) {
                unchanged += 1;
                continue;
            }
            let value = if empty || language == router.default_language { String::new() } else { router.default_value(key) };
            additions.entry(router.target(key, language)).or_default().push(((*key).to_owned(), value));
        }
        for (path, list) in additions {
            let added = workspace.add(&path, &router.style(language), &list)?;
            conflicts.extend(added.conflicts.into_iter().map(|key| Conflict { file: path.clone(), key }));
            results.entry(path.clone()).or_insert_with(|| SyncResult::new(language, path)).added.extend(added.added);
        }
        for file in language_files {
            let path = catalog::normalize(&file.path);
            results.entry(path.clone()).or_insert_with(|| SyncResult::new(language, path)).unchanged += unchanged;
        }
    }
    let mut results: Vec<SyncResult> = results.into_values().collect();
    results.sort_by(|a, b| catalog::locale_compare(&a.file.to_string_lossy(), &b.file.to_string_lossy()));
    Ok((results, conflicts))
}

impl SyncResult {
    fn new(language: &str, file: PathBuf) -> Self {
        Self { language: language.to_owned(), file, added: Vec::new(), removed: Vec::new(), unchanged: 0 }
    }
}

/// The file of a language a new key goes to:
///
/// 1. with one directory per language, the file of the custom split group the key matches
///    (`translations.split.groups`);
/// 2. the language's file holding the key's deepest existing parent (Translify 1 looked at the
///    first segment only);
/// 3. the default language's file holding it, mapped to this language
///    (`messages/en/auth.json` gives `messages/fr/auth.json`);
/// 4. with one directory per language, the file of the key's default group
///    (`translations.split.depth` and `output_pattern`);
/// 5. the language's first file.
pub fn target_file(root: &Path, files: &[CatalogFile], translations: &Translations, key: &str, language: &str) -> PathBuf {
    Router::new(root, files, translations).target(key, language)
}

struct Router<'a> {
    root: &'a Path,
    files: &'a [CatalogFile],
    default_language: &'a str,
    options: SplitOptions,
    default_flat: IndexMap<String, String>,
}

impl<'a> Router<'a> {
    fn new(root: &'a Path, files: &'a [CatalogFile], translations: &'a Translations) -> Self {
        Self {
            root,
            files,
            default_language: &translations.default_language,
            options: SplitOptions::from_config(&translations.split),
            default_flat: catalog::language_flat(files, &translations.default_language),
        }
    }

    fn default_value(&self, key: &str) -> String {
        self.default_flat.get(key).cloned().unwrap_or_default()
    }

    fn language_files(&self, language: &str) -> Vec<&'a CatalogFile> {
        self.files.iter().filter(|file| file.language == language).collect()
    }

    /// The style of new files of a language: that of its first file, else of the default
    /// language's first file.
    fn style(&self, language: &str) -> Style {
        let own = self.language_files(language);
        let default = self.language_files(self.default_language);
        own.first().or_else(|| default.first()).map(|file| file.style()).unwrap_or_default()
    }

    fn target(&self, key: &str, language: &str) -> PathBuf {
        let language_files = self.language_files(language);
        let split_file = language_files.iter().find(|file| file.group.is_some()).copied();
        let value = self.default_value(key);

        if let Some(file) = split_file
            && let Some(group) = split::custom_group(key, &value, &self.options.groups, self.options.group_match)
        {
            return self.group_path(file, language, &group.name);
        }
        if let Some(file) = deepest_parent(&language_files, key) {
            return catalog::normalize(&file.path);
        }
        if language != self.default_language
            && let Some(file) = deepest_parent(&self.language_files(self.default_language), key)
        {
            return catalog::resolve(self.root, &language_path(&file.relative, &file.language, language));
        }
        if let Some(file) = split_file {
            return self.group_path(file, language, &split::group_of(key, &value, &self.options));
        }
        language_files.first().map(|file| catalog::normalize(&file.path)).unwrap_or_default()
    }

    fn group_path(&self, file: &CatalogFile, language: &str, group: &str) -> PathBuf {
        let pattern = self.options.output_pattern.clone().unwrap_or_else(|| split::infer_output_pattern(file));
        split::group_path(self.root, &pattern, language, group)
    }
}

/// The file holding the most leading segments of a key; the first on ties; none if no file has
/// its first segment.
fn deepest_parent<'a>(files: &[&'a CatalogFile], key: &str) -> Option<&'a CatalogFile> {
    let mut best: Option<(&CatalogFile, usize)> = None;
    for file in files {
        let depth = parent_depth(&file.data, key);
        if depth > 0 && best.is_none_or(|(_, best_depth)| depth > best_depth) {
            best = Some((file, depth));
        }
    }
    best.map(|(file, _)| file)
}

fn parent_depth(data: &Map<String, Value>, key: &str) -> usize {
    let mut depth = 0;
    let mut current = Some(data);
    for segment in key.split('.') {
        let Some(value) = current.and_then(|map| map.get(segment)) else { break };
        depth += 1;
        current = value.as_object();
    }
    depth
}

/// A catalog's relative path for another language, as Translify 1 maps it: the file name if it
/// is the language, else the first directory named after it, else a new directory next to the
/// file.
pub fn language_path(relative: &str, from: &str, to: &str) -> String {
    let (directory, name) = relative.rsplit_once('/').unwrap_or(("", relative));
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    let join = |parts: &[&str]| parts.iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join("/");
    if stem == from {
        return join(&[directory, &format!("{to}{extension}")]);
    }
    let mut segments: Vec<&str> = relative.split('/').collect();
    if let Some(position) = segments.iter().position(|segment| *segment == from) {
        segments[position] = to;
        return segments.join("/");
    }
    join(&[directory, to, name])
}

/// A fix of `audit-fix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fix {
    /// Add the keys used in the code and missing from a language.
    Missing,
    /// Remove the keys used nowhere in the code.
    Unused,
    /// Keep only the last declaration of keys declared twice.
    DuplicateKeys,
    /// Add to each language the keys the default language has and it lacks.
    LocaleConsistency,
}

impl Fix {
    /// Every fix, in the order Translify 1 lists them.
    pub const ALL: [Self; 4] = [Self::Missing, Self::Unused, Self::DuplicateKeys, Self::LocaleConsistency];

    /// The name used on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unused => "unused",
            Self::DuplicateKeys => "duplicate-keys",
            Self::LocaleConsistency => "locale-consistency",
        }
    }
}

impl fmt::Display for Fix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Fix {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self, Error> {
        Self::ALL.into_iter().find(|fix| fix.name() == name).ok_or_else(|| Error::UnsupportedFix(name.to_owned()))
    }
}

/// The fixes selected by `--include` and `--exclude`: comma-separated names, `all` standing for
/// every fix. Without `--include`, every fix.
pub fn select_fixes(include: Option<&str>, exclude: Option<&str>) -> Result<Vec<Fix>, Error> {
    fn parse(input: Option<&str>) -> Result<Vec<Fix>, Error> {
        let mut fixes = Vec::new();
        for part in input.unwrap_or_default().split(',').map(str::trim).filter(|part| !part.is_empty()) {
            if part == "all" {
                fixes.extend(Fix::ALL);
            } else {
                fixes.push(part.parse()?);
            }
        }
        Ok(fixes)
    }
    let included = parse(include)?;
    let excluded = parse(exclude)?;
    let base = if included.is_empty() { Fix::ALL.to_vec() } else { included };
    let mut seen = HashSet::new();
    Ok(base.into_iter().filter(|fix| !excluded.contains(fix) && seen.insert(*fix)).collect())
}

/// What `audit-fix` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditFixOutcome {
    /// The files to write.
    pub plan: Plan,
    /// What each selected fix did, in the order applied: missing keys added, locale gaps
    /// filled, unused keys removed, duplicate keys (by dot path) resolved.
    pub fixed: Vec<(Fix, usize)>,
    /// Keys left out because adding them would overwrite something.
    pub conflicts: Vec<Conflict>,
    /// Missing keys, locale gaps and unused keys found before fixing, selected or not: when
    /// some were found, Translify 1 suggests running `audit` again.
    pub found: usize,
}

/// Fixes what can be fixed without judgment. Every check runs on the catalogs as given, then
/// the selected fixes apply in this order, each on the result of the previous one: missing
/// keys, locale gaps, unused keys, duplicate keys. Locale gaps of keys removed as unused are
/// not filled. Removing unused keys also removes the parent objects left empty; duplicate keys
/// keep their last declaration, the one parsers keep.
pub fn audit_fix(
    root: &Path,
    files: &[CatalogFile],
    entries: &[Entry],
    translations: &Translations,
    fixes: &[Fix],
    empty: bool,
) -> Result<AuditFixOutcome, Error> {
    let default_language = translations.default_language.as_str();
    let missing = detect::missing_keys(files, entries);
    let unused = detect::unused_keys(files, entries);
    let duplicates = detect::duplicate_keys(files);
    let inconsistencies = detect::locale_inconsistencies(files, default_language);

    let router = Router::new(root, files, translations);
    let mut workspace = Workspace::new(files);
    let mut fixed = Vec::new();
    let mut conflicts = Vec::new();

    if fixes.contains(&Fix::Missing) {
        let (results, found) = add_missing_into(&mut workspace, &router, files, entries, empty)?;
        fixed.push((Fix::Missing, results.iter().map(|result| result.added.len()).sum()));
        conflicts.extend(found);
    }

    if fixes.contains(&Fix::LocaleConsistency) {
        let mut additions: IndexMap<(PathBuf, &str), Vec<(String, String)>> = IndexMap::new();
        let mut count = 0;
        // Keys about to be removed as unused are not copied to other languages.
        let removed: HashSet<&str> =
            if fixes.contains(&Fix::Unused) { unused.iter().map(|key| key.key.as_str()).collect() } else { HashSet::new() };
        for inconsistency in inconsistencies.iter().filter(|inconsistency| !removed.contains(inconsistency.key.as_str())) {
            for language in &inconsistency.missing_in {
                let value = if empty { String::new() } else { router.default_value(&inconsistency.key) };
                additions
                    .entry((router.target(&inconsistency.key, language), language))
                    .or_default()
                    .push((inconsistency.key.clone(), value));
                count += 1;
            }
        }
        for ((path, language), list) in additions {
            let added = workspace.add(&path, &router.style(language), &list)?;
            conflicts.extend(added.conflicts.into_iter().map(|key| Conflict { file: path.clone(), key }));
        }
        fixed.push((Fix::LocaleConsistency, count));
    }

    if fixes.contains(&Fix::Unused) {
        let mut by_file: IndexMap<&Path, Vec<String>> = IndexMap::new();
        for key in &unused {
            by_file.entry(key.file.as_path()).or_default().push(key.key.clone());
        }
        for (path, keys) in by_file {
            workspace.transform(path, |text| catalog::remove_keys(text, &keys))?;
        }
        fixed.push((Fix::Unused, unused.len()));
    }

    if fixes.contains(&Fix::DuplicateKeys) {
        let mut seen = HashSet::new();
        for duplicate in &duplicates {
            if seen.insert(duplicate.file.as_path()) {
                workspace.transform(&duplicate.file, catalog::remove_duplicate_keys)?;
            }
        }
        fixed.push((Fix::DuplicateKeys, duplicates.len()));
    }

    Ok(AuditFixOutcome { plan: workspace.into_plan(), fixed, conflicts, found: missing.len() + inconsistencies.len() + unused.len() })
}

/// What `add-languages` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddLanguagesOutcome {
    /// The files to create.
    pub plan: Plan,
    /// The files created, in order.
    pub created: Vec<PathBuf>,
    /// The files left alone because they already exist.
    pub skipped: Vec<PathBuf>,
}

/// Creates the catalogs of new languages, one per file of the default language, at the path
/// [`language_path`] gives. A file is a copy of the default language's file, formatting
/// included, or the same with every value empty with `empty`. Existing files are skipped.
pub fn add_languages(
    root: &Path,
    files: &[CatalogFile],
    default_language: &str,
    languages: &[String],
    empty: bool,
) -> Result<AddLanguagesOutcome, Error> {
    let default_files: Vec<&CatalogFile> = files.iter().filter(|file| file.language == default_language).collect();
    if default_files.is_empty() {
        return Err(Error::NoDefaultFiles(default_language.to_owned()));
    }
    let mut outcome = AddLanguagesOutcome { plan: Plan::default(), created: Vec::new(), skipped: Vec::new() };
    for language in languages {
        for source in &default_files {
            let target = catalog::resolve(root, &language_path(&source.relative, default_language, language));
            let loaded = files.iter().any(|file| catalog::normalize(&file.path) == target);
            if loaded || target.exists() || outcome.created.contains(&target) {
                outcome.skipped.push(target);
                continue;
            }
            let text = if empty {
                catalog::blank_values(&source.text)
                    .map_err(|source_error| Error::InvalidJson { path: source.path.clone(), source: source_error })?
            } else {
                source.text.clone()
            };
            outcome.plan.writes.push(FileWrite { path: target.clone(), text, created: true });
            outcome.created.push(target);
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_paths_to_languages() {
        assert_eq!(language_path("messages/en.json", "en", "fr"), "messages/fr.json");
        assert_eq!(language_path("messages/en/auth.json", "en", "pt-BR"), "messages/pt-BR/auth.json");
        assert_eq!(language_path("messages/common.json", "en", "fr"), "messages/fr/common.json");
        assert_eq!(language_path("en.json", "en", "fr"), "fr.json");
    }

    #[test]
    fn selects_fixes() {
        assert_eq!(select_fixes(None, None).unwrap(), Fix::ALL);
        assert_eq!(select_fixes(Some("missing, locale-consistency"), None).unwrap(), [Fix::Missing, Fix::LocaleConsistency]);
        assert_eq!(select_fixes(Some("all"), Some("unused")).unwrap(), [Fix::Missing, Fix::DuplicateKeys, Fix::LocaleConsistency]);
        assert!(matches!(select_fixes(Some("typo"), None), Err(Error::UnsupportedFix(name)) if name == "typo"));
    }
}
