//! The projects opened recently, kept in the user's configuration directory.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const LIMIT: usize = 12;

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    recent: Vec<PathBuf>,
}

/// `translify/desktop.json` in the configuration directory of the platform.
fn file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home.map(|home| home.join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".config")))
    };
    base.map(|base| base.join("translify").join("desktop.json"))
}

fn read_from(path: &Path) -> Settings {
    fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// The recent projects that still exist, the latest first.
pub fn list() -> Vec<PathBuf> {
    file()
        .map(|path| read_from(&path).recent)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| path.join(translify_config::FILE).is_file())
        .collect()
}

/// Puts `root` first in the list.
pub fn remember(root: &Path) {
    if let Some(path) = file() {
        let _ = remember_in(&path, root);
    }
}

/// Removes `root` from the list.
pub fn forget(root: &Path) {
    if let Some(path) = file() {
        let mut settings = read_from(&path);
        settings.recent.retain(|recent| recent != root);
        let _ = write(&path, &settings);
    }
}

fn remember_in(path: &Path, root: &Path) -> std::io::Result<()> {
    let mut settings = read_from(path);
    settings.recent.retain(|recent| recent != root);
    settings.recent.insert(0, root.to_path_buf());
    settings.recent.truncate(LIMIT);
    write(path, &settings)
}

fn write(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    text.push('\n');
    fs::write(path, text)
}

/// `path` with the home directory shown as `~`.
pub fn display(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return format!("~/{}", crate::workspace::portable(rest));
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_latest_first_without_duplicates() {
        let dir = std::env::temp_dir().join(format!("translify-desktop-recent-{}", std::process::id()));
        let file = dir.join("desktop.json");
        for root in ["/a", "/b", "/a"] {
            remember_in(&file, Path::new(root)).unwrap();
        }
        assert_eq!(read_from(&file).recent, [PathBuf::from("/a"), PathBuf::from("/b")]);
        for n in 0..20 {
            remember_in(&file, Path::new(&format!("/p{n}"))).unwrap();
        }
        assert_eq!(read_from(&file).recent.len(), LIMIT);
        fs::remove_dir_all(dir).unwrap();
    }
}
