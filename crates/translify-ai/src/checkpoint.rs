//! The translate checkpoint, `.translify/translate-checkpoint.json`: the batches already
//! translated, so that a failed or interrupted run resumes without paying for them again.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Error;

/// The checkpoint's path under the project root.
pub const CHECKPOINT_FILE: &str = ".translify/translate-checkpoint.json";

/// The saved progress of a translate run.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    path: PathBuf,
    pub(crate) data: CheckpointData,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CheckpointData {
    pub version: u32,
    pub signature: String,
    pub created_at: String,
    pub updated_at: String,
    pub files: BTreeMap<String, CheckpointFile>,
}

/// The saved progress of one file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CheckpointFile {
    pub language: String,
    pub file: String,
    pub total_keys: usize,
    pub translations: IndexMap<String, String>,
    pub completed: bool,
}

/// What a saved checkpoint holds, to ask whether to resume it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointSummary {
    /// The signature of the run that saved it.
    pub signature: String,
    /// When it was last saved, in ISO 8601 (UTC).
    pub updated_at: String,
    /// Keys already translated.
    pub translated_keys: usize,
    /// Keys the run had to translate.
    pub total_keys: usize,
}

impl Checkpoint {
    /// A new, empty checkpoint for the run identified by `signature`, saved at `path`.
    pub fn new(path: impl Into<PathBuf>, signature: impl Into<String>) -> Self {
        let now = now_iso();
        Self {
            path: path.into(),
            data: CheckpointData {
                version: 1,
                signature: signature.into(),
                created_at: now.clone(),
                updated_at: now,
                files: BTreeMap::new(),
            },
        }
    }

    /// The checkpoint saved at `path` if it belongs to the run identified by `signature`.
    pub fn resume(path: impl Into<PathBuf>, signature: &str) -> Option<Self> {
        let path = path.into();
        let data = read(&path)?;
        (data.version == 1 && data.signature == signature).then_some(Self { path, data })
    }

    /// A summary of the checkpoint saved at `path`, if there is a readable one.
    pub fn summary(path: &Path) -> Option<CheckpointSummary> {
        let data = read(path)?;
        Some(CheckpointSummary {
            translated_keys: data.files.values().map(|file| file.translations.len()).sum(),
            total_keys: data.files.values().map(|file| file.total_keys).sum(),
            signature: data.signature,
            updated_at: data.updated_at,
        })
    }

    /// A stable identifier of a run: the SHA-256 of `parts` serialized as JSON. Give it what
    /// makes two runs the same: provider, model, languages, files, options, source catalogs.
    pub fn signature(parts: &impl Serialize) -> String {
        hex(&Sha256::digest(serde_json::to_vec(parts).unwrap_or_default()))
    }

    /// Where the checkpoint is saved.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes the checkpoint, through a temporary file so that a crash never leaves half of it.
    pub fn save(&mut self) -> Result<(), Error> {
        self.data.updated_at = now_iso();
        let io = |source| Error::Io { path: self.path.clone(), source };
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let mut text = serde_json::to_string_pretty(&self.data).unwrap_or_default();
        text.push('\n');
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(".tmp");
        fs::write(&temporary, text).map_err(io)?;
        fs::rename(&temporary, &self.path).map_err(io)
    }

    /// Deletes the saved checkpoint, if any.
    pub fn clear(&self) -> Result<(), Error> {
        match fs::remove_file(&self.path) {
            Err(source) if source.kind() != std::io::ErrorKind::NotFound => Err(Error::Io { path: self.path.clone(), source }),
            _ => Ok(()),
        }
    }
}

fn read(path: &Path) -> Option<CheckpointData> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Lowercase hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The current time in ISO 8601, UTC, with milliseconds, as JavaScript's `toISOString`.
pub fn now_iso() -> String {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    iso(elapsed.as_secs(), elapsed.subsec_millis())
}

fn iso(seconds: u64, millis: u32) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_dates_like_javascript() {
        assert_eq!(iso(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_709_210_096, 42), "2024-02-29T12:34:56.042Z");
        assert_eq!(iso(4_102_444_799, 999), "2099-12-31T23:59:59.999Z");
    }

    #[test]
    fn resumes_only_the_same_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CHECKPOINT_FILE);
        let signature = Checkpoint::signature(&("openai", "gpt", ["fr"]));
        assert_eq!(signature.len(), 64);
        let mut checkpoint = Checkpoint::new(&path, &signature);
        checkpoint.save().unwrap();
        assert!(Checkpoint::resume(&path, &signature).is_some());
        assert!(Checkpoint::resume(&path, "other").is_none());
        assert_eq!(Checkpoint::summary(&path).unwrap().signature, signature);
        checkpoint.clear().unwrap();
        checkpoint.clear().unwrap();
        assert!(Checkpoint::summary(&path).is_none());
    }
}
