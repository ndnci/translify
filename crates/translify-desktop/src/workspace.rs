// Sample translations, not English. cspell:ignore Allez
//! An open project, without the interface: its configuration, its catalogs grouped into
//! logical files, and the changes that write them while keeping each file's formatting.
//! Everything here is plain Rust, so it is tested without a window.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, bail};
use indexmap::IndexMap;
use translify_cli::studio::{Group, group_files};
use translify_config::{Config, legacy};
use translify_core::catalog::{self, CatalogFile, FileWrite, Plan, Style};
use translify_core::sync;

/// What tells that a project's files changed: each file's modification time and size.
type Stamp = Vec<(PathBuf, Option<SystemTime>, u64)>;

/// A cell of the translations: a key of a logical file in a language.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cell {
    /// The logical file's id (see [`Group`]).
    pub group: String,
    /// The dot key.
    pub key: String,
    /// The language.
    pub language: String,
}

/// Values typed and not saved yet.
pub type Edits = BTreeMap<Cell, String>;

/// An open project.
pub struct Workspace {
    /// The directory holding `.translify/`.
    pub root: PathBuf,
    /// The directory's name.
    pub name: String,
    /// The configuration: the last valid one when the file has a problem.
    pub config: Config,
    /// Why `.translify/config.yml` cannot be used, when it cannot.
    pub config_error: Option<String>,
    /// The catalogs, sorted by path.
    pub files: Vec<CatalogFile>,
    /// Why the catalogs cannot be read, when they cannot.
    pub catalog_error: Option<String>,
    /// The logical files: the catalogs of every language that hold the same keys.
    pub groups: Vec<Group>,
    /// The languages with a catalog: the default one first, then sorted.
    pub languages: Vec<String>,
    /// Increased on every reload, so that views know when to rebuild what they derive.
    pub generation: u64,
    stamp: Stamp,
}

impl std::fmt::Debug for Workspace {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Workspace").field("root", &self.root).field("files", &self.files.len()).finish_non_exhaustive()
    }
}

/// A project opened by [`open`].
pub enum Opened {
    /// A Translify 2 project.
    Project(Workspace),
    /// A Translify 1 project, migrated on the way: the notes say what changed.
    Migrated(Workspace, Vec<String>),
}

/// Opens the project of `dir`, or the nearest one above it. A Translify 1 project is migrated
/// to `.translify/config.yml` first.
pub fn open(dir: &Path) -> anyhow::Result<Opened> {
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    if let Some(root) = translify_config::find_root(&dir) {
        return Ok(Opened::Project(Workspace::load(&root)));
    }
    if let Some(root) = legacy::find_root(&dir) {
        let migrated = legacy::migrate(&root)?.context("the Translify 1 configuration could not be migrated")?;
        let old = migrated.old.strip_prefix(&root).unwrap_or(&migrated.old);
        let mut notes = vec![format!("Migrated {} to {}.", portable(old), translify_config::FILE)];
        notes.extend(migrated.notes);
        return Ok(Opened::Migrated(Workspace::load(&root), notes));
    }
    bail!(
        "{} has no {}: open the folder of a Translify project, or set Translify up in it with New project",
        dir.display(),
        translify_config::FILE
    );
}

/// The settings of a new project, as `translify init` writes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    /// The folder of the application.
    pub dir: PathBuf,
    /// The language the application is written in.
    pub default_language: String,
    /// The directory of the catalogs, relative to `dir`.
    pub catalogs: String,
    /// The other languages: their catalogs are created as copies of the default language's.
    pub languages: Vec<String>,
}

impl NewProject {
    /// Checks the settings, sets Translify up in the folder and creates the catalogs of the
    /// other languages. Returns what was done, for the user.
    pub fn create(&self) -> anyhow::Result<Vec<String>> {
        if !self.dir.is_dir() {
            bail!("{} is not a folder", self.dir.display());
        }
        if self.dir.join(translify_config::FILE).is_file() {
            bail!("{} already has {}: open it instead", self.dir.display(), translify_config::FILE);
        }
        if let Some(old) = legacy::find(&self.dir) {
            bail!("{} is a Translify 1 configuration: open the folder to migrate it", old.display());
        }
        for language in std::iter::once(&self.default_language).chain(&self.languages) {
            if !catalog::is_language_tag(language) {
                bail!("{language} is not a language tag: write it as en, fr or pt-BR");
            }
        }
        let catalogs = self.catalogs.trim().trim_matches('/');
        if catalogs.is_empty() || catalogs.split('/').any(|part| part.is_empty() || part == "..") {
            bail!("the catalog folder must be a folder inside the project, such as messages");
        }
        let mut locales = vec![self.default_language.clone()];
        for language in &self.languages {
            if !locales.contains(language) {
                locales.push(language.clone());
            }
        }
        let written = translify_cli::setup::set_up(&self.dir, &self.default_language, catalogs, &locales)?;
        let mut notes: Vec<String> =
            written.iter().map(|path| format!("Created {}.", portable(path.strip_prefix(&self.dir).unwrap_or(path)))).collect();
        let others: Vec<String> = locales.into_iter().skip(1).collect();
        if !others.is_empty() {
            let workspace = Workspace::load(&self.dir);
            if let Some(error) = workspace.catalog_error.or(workspace.config_error) {
                bail!("{error}");
            }
            let outcome = sync::add_languages(&self.dir, &workspace.files, &self.default_language, &others, false)?;
            outcome.plan.apply()?;
            notes.extend(outcome.created.iter().map(|path| format!("Created {}.", portable(path.strip_prefix(&self.dir).unwrap_or(path)))));
        }
        Ok(notes)
    }
}

/// A relative path with `/` separators.
pub fn portable(path: &Path) -> String {
    path.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

impl Workspace {
    /// Reads the project at `root`. Problems are kept for the views: an invalid configuration
    /// is shown in Settings, unreadable catalogs in Translations.
    pub fn load(root: &Path) -> Workspace {
        let mut workspace = Workspace {
            root: root.to_path_buf(),
            name: root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| root.display().to_string()),
            config: Config::default(),
            config_error: None,
            files: Vec::new(),
            catalog_error: None,
            groups: Vec::new(),
            languages: Vec::new(),
            generation: 0,
            stamp: Vec::new(),
        };
        workspace.reload();
        workspace
    }

    /// The configuration file.
    pub fn config_path(&self) -> PathBuf {
        self.root.join(translify_config::FILE)
    }

    /// The default language: the source of translations.
    pub fn default_language(&self) -> &str {
        &self.config.translations.default_language
    }

    /// Reads the configuration and the catalogs again.
    pub fn reload(&mut self) {
        self.generation += 1;
        match translify_config::load(&self.config_path()) {
            Ok(config) => {
                self.config = config;
                self.config_error = None;
            }
            Err(error) => self.config_error = Some(error.to_string()),
        }
        match catalog::load(&self.root, &self.config.translations) {
            Ok(files) => {
                self.files = files;
                self.catalog_error = None;
            }
            Err(error) => self.catalog_error = Some(error.to_string()),
        }
        self.groups = group_files(self.files.iter().map(|file| (file.relative.as_str(), file.language.as_str())));
        let default_language = self.config.translations.default_language.clone();
        let mut languages: Vec<String> = Vec::new();
        for file in &self.files {
            if !languages.contains(&file.language) {
                languages.push(file.language.clone());
            }
        }
        languages.sort_by(|a, b| (*a != default_language).cmp(&(*b != default_language)).then_with(|| catalog::locale_compare(a, b)));
        self.languages = languages;
        self.stamp = self.current_stamp();
    }

    /// The files whose changes matter: the configuration, the catalogs and the review cache.
    fn watched(&self) -> Vec<PathBuf> {
        let mut files = vec![self.config_path(), self.root.join(translify_ai::review::REVIEW_CACHE_FILE)];
        files.extend(catalog::discover(&self.root, &self.config.translations.files).unwrap_or_default());
        files
    }

    fn current_stamp(&self) -> Stamp {
        self.watched()
            .into_iter()
            .map(|path| {
                let metadata = std::fs::metadata(&path).ok();
                let modified = metadata.as_ref().and_then(|metadata| metadata.modified().ok());
                let size = metadata.map_or(0, |metadata| metadata.len());
                (path, modified, size)
            })
            .collect()
    }

    /// Whether a watched file was changed, added or removed since the last reload.
    pub fn changed_on_disk(&self) -> bool {
        self.current_stamp() != self.stamp
    }

    /// The logical file with this id.
    pub fn group(&self, id: &str) -> anyhow::Result<&Group> {
        self.groups.iter().find(|group| group.id == id).with_context(|| format!("no translation file {id}"))
    }

    /// The catalog of `language` that holds the keys of `group`, or the one a new key goes to
    /// when the language has no file for it (as `add-missing` chooses).
    pub fn file_for(&self, group: Option<&str>, key: &str, language: &str) -> PathBuf {
        match group.and_then(|id| self.groups.iter().find(|group| group.id == id)).and_then(|group| group.files.get(language)) {
            Some(relative) => self.root.join(relative),
            None => sync::target_file(&self.root, &self.files, &self.config.translations, key, language),
        }
    }

    /// The text of a catalog as it is on disk now, or the text of a new one.
    fn read(&self, path: &Path) -> anyhow::Result<(String, bool)> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok((text, false)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let style = self.style();
                Ok((if style.final_newline { format!("{{}}{}", style.eol) } else { "{}".to_owned() }, true))
            }
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// The formatting of new catalogs: the default language's.
    fn style(&self) -> Style {
        self.files
            .iter()
            .find(|file| file.language == self.config.translations.default_language)
            .or(self.files.first())
            .map_or_else(|| Style::detect("{}\n"), CatalogFile::style)
    }

    /// The writes that save `edits`: each value goes to its file, read again from disk, and
    /// only the value changes.
    pub fn plan_edits(&self, edits: &Edits) -> anyhow::Result<Plan> {
        let mut by_file: IndexMap<PathBuf, Vec<(String, String)>> = IndexMap::new();
        for (cell, value) in edits {
            let path = self.file_for(Some(&cell.group), &cell.key, &cell.language);
            by_file.entry(path).or_default().push((cell.key.clone(), value.clone()));
        }
        let mut plan = Plan::default();
        for (path, values) in by_file {
            let (text, created) = self.read(&path)?;
            let style = Style::detect(&text);
            let set =
                catalog::set_values(&text, &style, &values).map_err(|source| catalog::Error::InvalidJson { path: path.clone(), source })?;
            if let Some(key) = set.conflicts.first() {
                bail!("{key} cannot be set in {}: it holds an object, or one of its parents holds a text", self.relative(&path));
            }
            if set.text != text {
                plan.writes.push(FileWrite { path, text: set.text, created });
            }
        }
        Ok(plan)
    }

    /// The write that adds `key` with `value` to the default language: to the file of `group`
    /// when given, else where `add-missing` would put it.
    pub fn plan_add_key(&self, group: Option<&str>, key: &str, value: &str) -> anyhow::Result<Plan> {
        check_key(key)?;
        let language = self.default_language().to_owned();
        if self.has_key(group, key) {
            bail!("{key} already exists");
        }
        let path = self.file_for(group, key, &language);
        let (text, created) = self.read(&path)?;
        let added = catalog::add_keys(&text, &Style::detect(&text), &[(key.to_owned(), value.to_owned())])
            .map_err(|source| catalog::Error::InvalidJson { path: path.clone(), source })?;
        if !added.conflicts.is_empty() {
            bail!("{key} cannot be added to {}: one of its parents holds a text", self.relative(&path));
        }
        Ok(Plan { writes: vec![FileWrite { path, text: added.text, created }], removals: Vec::new() })
    }

    /// Whether a file of `group` (of any group without one) declares `key`.
    fn has_key(&self, group: Option<&str>, key: &str) -> bool {
        let in_group = |file: &&CatalogFile| match group.and_then(|id| self.groups.iter().find(|group| group.id == id)) {
            Some(group) => group.files.values().any(|relative| *relative == file.relative),
            None => true,
        };
        self.files.iter().filter(in_group).any(|file| file.flat().contains_key(key))
    }

    /// The writes that rename `from` to `to` in every language's file of `group`, keeping
    /// each value.
    pub fn plan_rename_key(&self, group: &str, from: &str, to: &str) -> anyhow::Result<Plan> {
        check_key(to)?;
        if from == to {
            return Ok(Plan::default());
        }
        if self.has_key(Some(group), to) {
            bail!("{to} already exists");
        }
        let mut plan = Plan::default();
        for relative in self.group(group)?.files.values() {
            let path = self.root.join(relative);
            let (text, _) = self.read(&path)?;
            let invalid = |source| catalog::Error::InvalidJson { path: path.clone(), source };
            let file = CatalogFile::parse(&self.root, relative, text.clone())?;
            let Some(value) = file.flat().get(from).cloned() else { continue };
            let removed = catalog::remove_keys(&text, &[from.to_owned()]).map_err(invalid)?;
            let added = catalog::add_keys(&removed, &Style::detect(&text), &[(to.to_owned(), value)]).map_err(invalid)?;
            if !added.conflicts.is_empty() {
                bail!("{to} cannot be added to {relative}: one of its parents holds a text");
            }
            plan.writes.push(FileWrite { path, text: added.text, created: false });
        }
        Ok(plan)
    }

    /// The writes that remove `key` from every language's file of `group`.
    pub fn plan_delete_key(&self, group: &str, key: &str) -> anyhow::Result<Plan> {
        let mut plan = Plan::default();
        for relative in self.group(group)?.files.values() {
            let path = self.root.join(relative);
            let (text, _) = self.read(&path)?;
            let removed = catalog::remove_keys(&text, &[key.to_owned()])
                .map_err(|source| catalog::Error::InvalidJson { path: path.clone(), source })?;
            if removed != text {
                plan.writes.push(FileWrite { path, text: removed, created: false });
            }
        }
        Ok(plan)
    }

    /// Saves the configuration file.
    pub fn save_config(&self, text: &str) -> anyhow::Result<()> {
        let path = self.config_path();
        std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
    }

    /// A path relative to the project, with `/` separators.
    pub fn relative(&self, path: &Path) -> String {
        portable(path.strip_prefix(&self.root).unwrap_or(path))
    }
}

/// A key the catalogs can hold: dot-separated segments, none empty.
fn check_key(key: &str) -> anyhow::Result<()> {
    if key.trim().is_empty() {
        bail!("the key is empty");
    }
    if key.trim() != key || key.split('.').any(|segment| segment.trim().is_empty()) {
        bail!("{key:?} is not a key: write it as dot-separated names, such as home.title");
    }
    Ok(())
}

/// A short count: `1 key`, `3 keys`.
pub fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use super::*;

    pub(crate) const CONFIG: &str =
        "translations:\n  default_language: en\n  files: [\"messages/**/*.json\"]\nsource:\n  include: [\"src/**/*.tsx\"]\n";

    /// A project with these files, and its configuration.
    pub(crate) fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [(translify_config::FILE, CONFIG)].iter().chain(files) {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    fn read(dir: &tempfile::TempDir, path: &str) -> String {
        fs::read_to_string(dir.path().join(path)).unwrap()
    }

    fn cell(group: &str, key: &str, language: &str) -> Cell {
        Cell { group: group.into(), key: key.into(), language: language.into() }
    }

    #[test]
    fn loads_languages_default_first_and_groups() {
        let dir = project(&[
            ("messages/de/common.json", "{\"a\": \"A\"}"),
            ("messages/en/common.json", "{\"a\": \"A\"}"),
            ("messages/fr/common.json", "{}"),
        ]);
        let workspace = Workspace::load(dir.path());
        assert_eq!(workspace.languages, ["en", "de", "fr"]);
        assert_eq!(workspace.groups.len(), 1);
        assert_eq!(workspace.groups[0].id, "messages/common.json");
        assert!(workspace.config_error.is_none() && workspace.catalog_error.is_none());
    }

    #[test]
    fn saves_edits_keeping_the_formatting() {
        let dir = project(&[
            ("messages/en.json", "{\n    \"home\": { \"title\": \"Hello\", \"cta\": \"Go\" }\n}\n"),
            ("messages/fr.json", "{\n    \"home\": { \"title\": \"Bonjour\" }\n}\n"),
        ]);
        let workspace = Workspace::load(dir.path());
        let group = "messages/index.json";
        let edits = Edits::from([(cell(group, "home.cta", "fr"), "Allez".into()), (cell(group, "home.title", "en"), "Hi".into())]);
        let plan = workspace.plan_edits(&edits).unwrap();
        assert_eq!(plan.writes.len(), 2);
        plan.apply().unwrap();
        assert_eq!(read(&dir, "messages/fr.json"), "{\n    \"home\": { \"title\": \"Bonjour\", \"cta\": \"Allez\" }\n}\n");
        assert_eq!(read(&dir, "messages/en.json"), "{\n    \"home\": { \"title\": \"Hi\", \"cta\": \"Go\" }\n}\n");
    }

    #[test]
    fn a_language_without_the_file_gets_it_created() {
        let dir = project(&[("messages/en/auth.json", "{\n  \"login\": \"Log in\"\n}\n"), ("messages/fr/common.json", "{}\n")]);
        let workspace = Workspace::load(dir.path());
        let plan = workspace.plan_edits(&Edits::from([(cell("messages/auth.json", "login", "fr"), "Connexion".into())])).unwrap();
        assert_eq!(plan.writes.len(), 1);
        assert!(plan.writes[0].created);
        assert_eq!(workspace.relative(&plan.writes[0].path), "messages/fr/auth.json");
        plan.apply().unwrap();
        assert_eq!(read(&dir, "messages/fr/auth.json"), "{\n  \"login\": \"Connexion\"\n}\n");
    }

    #[test]
    fn adds_renames_and_deletes_keys_in_every_language() {
        let dir = project(&[
            ("messages/en.json", "{\n  \"home\": {\n    \"title\": \"Hello\"\n  }\n}\n"),
            ("messages/fr.json", "{\n  \"home\": {\n    \"title\": \"Bonjour\"\n  }\n}\n"),
        ]);
        let mut workspace = Workspace::load(dir.path());
        let group = "messages/index.json";
        workspace.plan_add_key(Some(group), "home.cta", "Go").unwrap().apply().unwrap();
        assert_eq!(read(&dir, "messages/en.json"), "{\n  \"home\": {\n    \"title\": \"Hello\",\n    \"cta\": \"Go\"\n  }\n}\n");
        workspace.reload();
        assert!(workspace.plan_add_key(Some(group), "home.title", "x").is_err());
        assert!(workspace.plan_add_key(Some(group), "home..x", "x").is_err());

        workspace.plan_rename_key(group, "home.title", "home.heading").unwrap().apply().unwrap();
        assert_eq!(read(&dir, "messages/fr.json"), "{\n  \"home\": {\n    \"heading\": \"Bonjour\"\n  }\n}\n");
        workspace.reload();
        assert!(workspace.plan_rename_key(group, "home.heading", "home.cta").is_err());

        workspace.plan_delete_key(group, "home.heading").unwrap().apply().unwrap();
        assert_eq!(read(&dir, "messages/en.json"), "{\n  \"home\": {\n    \"cta\": \"Go\"\n  }\n}\n");
        assert_eq!(read(&dir, "messages/fr.json"), "{}\n");
    }

    #[test]
    fn notices_changes_on_disk() {
        let dir = project(&[("messages/en.json", "{}")]);
        let mut workspace = Workspace::load(dir.path());
        assert!(!workspace.changed_on_disk());
        fs::write(dir.path().join("messages/fr.json"), "{}").unwrap();
        assert!(workspace.changed_on_disk());
        workspace.reload();
        assert_eq!(workspace.languages, ["en", "fr"]);
        assert!(!workspace.changed_on_disk());
    }

    #[test]
    fn keeps_the_last_valid_configuration() {
        let dir = project(&[("messages/en.json", "{\"a\": \"A\"}")]);
        let mut workspace = Workspace::load(dir.path());
        fs::write(dir.path().join(translify_config::FILE), "ai:\n  batch_size: 0\n").unwrap();
        workspace.reload();
        assert!(workspace.config_error.as_deref().unwrap().contains("ai.batch_size"));
        assert_eq!(workspace.files.len(), 1);
    }

    #[test]
    fn opens_migrates_and_creates_projects() {
        let dir = tempfile::tempdir().unwrap();
        assert!(open(dir.path()).is_err());

        let old = dir.path().join("old");
        fs::create_dir_all(old.join("src")).unwrap();
        fs::write(old.join("translify.config.json"), r#"{"translations": {"default_language": "fr"}}"#).unwrap();
        let Opened::Migrated(workspace, notes) = open(&old.join("src")).unwrap() else { panic!("not migrated") };
        assert_eq!(workspace.root, old);
        assert_eq!(workspace.default_language(), "fr");
        assert!(notes[0].starts_with("Migrated translify.config.json"), "{notes:?}");
        assert!(matches!(open(&old).unwrap(), Opened::Project(_)));

        let app = dir.path().join("app");
        fs::create_dir_all(&app).unwrap();
        let new = NewProject { dir: app.clone(), default_language: "en".into(), catalogs: "locales".into(), languages: vec!["fr".into()] };
        let notes = new.create().unwrap();
        assert_eq!(notes, ["Created .translify/config.yml.", "Created locales/en.json.", "Created locales/fr.json."]);
        let workspace = Workspace::load(&app);
        assert_eq!(workspace.languages, ["en", "fr"]);
        assert_eq!(workspace.config.routing.locales, ["en", "fr"]);
        assert!(new.create().is_err(), "a second time");
        let bad = NewProject { dir: dir.path().join("x"), ..new.clone() };
        assert!(bad.create().is_err());
        let tag = NewProject { dir: dir.path().to_path_buf(), languages: vec!["not a tag".into()], ..new };
        assert!(tag.create().unwrap_err().to_string().contains("not a language tag"));
    }
}
