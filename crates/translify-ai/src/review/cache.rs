//! The review cache, `.translify/review.json`: the model's verdict on each pair already
//! reviewed, so that unchanged translations are not paid for again.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::checks::Category;
use crate::Error;
use crate::checkpoint::hex;
use crate::prompts::REVIEW_PROMPT_VERSION;

/// The cache's path under the project root.
pub const REVIEW_CACHE_FILE: &str = ".translify/review.json";

/// The model's verdict on one translation, as cached.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Verdict {
    pub score: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<ModelIssue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

/// An issue the model reported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ModelIssue {
    pub category: Category,
    pub explanation: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    entries: BTreeMap<String, Verdict>,
}

/// The model's verdicts on pairs already reviewed, keyed by a hash of the language, key,
/// source text, translation and model. `ReviewCache::default()` is an empty cache kept in
/// memory, for a run that neither reuses nor saves verdicts: it cannot be saved.
#[derive(Debug, Clone, Default)]
pub struct ReviewCache {
    path: PathBuf,
    entries: BTreeMap<String, Verdict>,
    used: HashSet<String>,
}

impl ReviewCache {
    /// The cache of the project at `root`; empty when the file is missing or unreadable.
    pub fn load(root: &Path) -> Self {
        let path = root.join(REVIEW_CACHE_FILE);
        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<CacheFile>(&text).ok())
            .filter(|file| file.version == 1)
            .map(|file| file.entries)
            .unwrap_or_default();
        Self { path, entries, used: HashSet::new() }
    }

    /// Verdicts held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no verdict is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Where the cache is saved.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Forgets the verdicts that the last run neither read nor added: those of translations that
    /// changed or no longer exist. Only meaningful after a review of every language and key.
    pub fn prune(&mut self) {
        let used = &self.used;
        self.entries.retain(|hash, _| used.contains(hash));
    }

    /// Writes the cache, its entries sorted so that it diffs well.
    pub fn save(&self) -> Result<(), Error> {
        let io = |source| Error::Io { path: self.path.clone(), source };
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let file = CacheFile { version: 1, entries: self.entries.clone() };
        let mut text = serde_json::to_string_pretty(&file).unwrap_or_default();
        text.push('\n');
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(".tmp");
        fs::write(&temporary, text).map_err(io)?;
        fs::rename(&temporary, &self.path).map_err(io)
    }

    /// The score `model` gave to the translation of `key` into `language`, when it was reviewed
    /// with this source text and translation. Looking it up does not count as using it.
    pub fn score(&self, language: &str, key: &str, source: &str, translation: &str, model: &str) -> Option<u8> {
        self.entries.get(&hash(language, key, source, translation, model)).map(|verdict| verdict.score)
    }

    /// Starts a run: [`ReviewCache::prune`] keeps only what is used from now on.
    pub(crate) fn begin(&mut self) {
        self.used.clear();
    }

    pub(crate) fn get(&mut self, hash: &str) -> Option<&Verdict> {
        let verdict = self.entries.get(hash)?;
        self.used.insert(hash.to_owned());
        Some(verdict)
    }

    pub(crate) fn insert(&mut self, hash: String, verdict: Verdict) {
        self.used.insert(hash.clone());
        self.entries.insert(hash, verdict);
    }
}

/// The cache key of a pair: 128 bits of SHA-256, in hexadecimal.
pub(crate) fn hash(language: &str, key: &str, source: &str, translation: &str, model: &str) -> String {
    let mut digest = Sha256::new();
    for part in [&REVIEW_PROMPT_VERSION.to_string(), language, key, source, translation, model] {
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    hex(&digest.finalize()[..16])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_sorted_entries_and_reloads_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut cache = ReviewCache::load(dir.path());
        assert!(cache.is_empty());
        let first = hash("fr", "b", "B", "Bé", "m");
        let second = hash("fr", "a", "A", "À", "m");
        assert_ne!(first, hash("fr", "b", "B", "Bé", "other-model"));
        assert_eq!(first.len(), 32);
        cache.insert(first.clone(), Verdict { score: 90, issues: Vec::new(), suggestion: None });
        cache.insert(second.clone(), Verdict { score: 40, issues: Vec::new(), suggestion: Some("A".into()) });
        cache.save().unwrap();
        let text = fs::read_to_string(dir.path().join(REVIEW_CACHE_FILE)).unwrap();
        let (low, high) = if first < second { (&first, &second) } else { (&second, &first) };
        assert!(text.find(low.as_str()).unwrap() < text.find(high.as_str()).unwrap());
        assert!(!text.contains("issues"));

        let mut reloaded = ReviewCache::load(dir.path());
        assert_eq!(reloaded.len(), 2);
        assert_eq!(reloaded.score("fr", "a", "A", "À", "m"), Some(40));
        assert_eq!(reloaded.score("fr", "a", "A", "Â", "m"), None);
        assert_eq!(reloaded.get(&first).unwrap().score, 90);
        reloaded.prune();
        assert_eq!(reloaded.len(), 1);
    }

    #[test]
    fn ignores_an_unreadable_cache() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".translify")).unwrap();
        fs::write(dir.path().join(REVIEW_CACHE_FILE), "{not json").unwrap();
        assert!(ReviewCache::load(dir.path()).is_empty());
    }
}
