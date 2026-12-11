//! Finding the project a command works on, and migrating a Translify 1 project on the way.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use translify_config::{Config, legacy};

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
