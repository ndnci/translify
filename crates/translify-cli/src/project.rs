//! Finding the project a command works on, and migrating a Translify 1 project on the way.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use translify_ai::{Error as AiError, HttpChat};
use translify_config::{Config, legacy};
use translify_core::catalog::{self, CatalogFile};
use translify_core::extract::{self, Extraction};

use crate::report;

/// The project a command works on.
#[derive(Debug)]
pub struct Project {
    /// The directory holding `.translify/`.
    pub root: PathBuf,
    /// The configuration file.
    pub config_path: PathBuf,
    /// Its content.
    pub config: Config,
}

impl Project {
    /// The client of the configured AI provider, which reports its retries and its waits for rate
    /// limits on standard error.
    pub fn chat(&self) -> Result<HttpChat, AiError> {
        Ok(HttpChat::from_config(&self.root, &self.config.ai)?.on_retry(report::retry).on_pause(report::pauses()))
    }

    /// The project's catalogs.
    pub fn catalogs(&self) -> anyhow::Result<Vec<CatalogFile>> {
        Ok(catalog::load(&self.root, &self.config.translations)?)
    }

    /// The project's catalogs; an error when the default language has none.
    pub fn catalogs_with_default(&self) -> anyhow::Result<Vec<CatalogFile>> {
        let files = self.catalogs()?;
        let default_language = &self.config.translations.default_language;
        if !files.iter().any(|file| &file.language == default_language) {
            bail!(
                "no catalog of the default language \"{default_language}\" in translations.files ({})",
                self.config.translations.files.join(", ")
            );
        }
        Ok(files)
    }

    /// The keys and hardcoded text of the source files. Files that could not be read or parsed
    /// are reported as warnings; the rest of a file with a syntax error is still analyzed.
    pub fn extract(&self) -> Extraction {
        let extraction = extract::extract(&self.root, &self.config);
        for (path, error) in extraction.errors() {
            let separator = if error.starts_with(|character: char| character.is_ascii_digit()) { ":" } else { ": " };
            report::warning(format!("{}{separator}{error}", self.relative(path)));
        }
        extraction
    }

    /// A path relative to the project root, with `/` separators.
    pub fn relative(&self, path: &Path) -> String {
        report::relative(path, &self.root)
    }
}

/// Opens the project of `start` (the nearest one upwards), or the configuration file given
/// with `--config`. A Translify 1 project is migrated first when the command runs in a
/// terminal; elsewhere, such as CI, the command stops and says how to migrate it.
pub fn open(start: &Path, config: Option<&Path>) -> anyhow::Result<Project> {
    if let Some(path) = config {
        let path = start.join(path);
        let root = project_of(&path).unwrap_or_else(|| start.to_path_buf());
        return load(root, path);
    }
    if let Some(root) = translify_config::find_root(start) {
        let path = root.join(translify_config::FILE);
        return load(root, path);
    }
    if let Some(root) = legacy::find_root(start) {
        let old = legacy::find(&root).unwrap_or_default();
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            bail!(
                "{} is a Translify 1 configuration: run `translify migrate` in {} to convert it to {}",
                old.display(),
                root.display(),
                translify_config::FILE
            );
        }
        let migrated = legacy::migrate(&root)?.context("the project could not be migrated")?;
        migration(&migrated, &root);
        let path = root.join(translify_config::FILE);
        return load(root, path);
    }
    bail!("no {} in {} or above: run `translify init` to start", translify_config::FILE, start.display());
}

/// The project a configuration file belongs to: the directory holding its `.translify/`.
fn project_of(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    (parent.file_name()? == translify_config::DIR).then(|| parent.parent().map(Path::to_path_buf)).flatten()
}

fn load(root: PathBuf, config_path: PathBuf) -> anyhow::Result<Project> {
    let config = translify_config::load(&config_path)?;
    Ok(Project { root, config_path, config })
}

/// Reports a migration.
pub fn migration(migrated: &legacy::Migrated, root: &Path) {
    report::success(format!(
        "Migrated {} to {}",
        report::portable(migrated.old.strip_prefix(root).unwrap_or(&migrated.old)),
        translify_config::FILE
    ));
    for note in &migrated.notes {
        report::warning(note);
    }
}
