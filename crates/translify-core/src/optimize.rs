//! `optimize`: sorting the keys of catalogs and counting their empty values.

use std::path::PathBuf;

use serde::Serialize;

use crate::catalog::{self, CatalogFile, Error, FileWrite, Plan};
use crate::detect::is_blank;

/// What `optimize` found in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptimizeResult {
    /// The catalog file.
    pub file: PathBuf,
    /// Its language.
    pub language: String,
    /// The number of keys it holds.
    pub sorted_keys: usize,
    /// The number of its keys whose value is empty or blank.
    pub empty_keys_found: usize,
    /// Those keys.
    #[serde(skip)]
    pub empty_keys: Vec<String>,
}

/// What `optimize` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimizeOutcome {
    /// The files whose order changes.
    pub plan: Plan,
    /// One result per catalog, in order.
    pub results: Vec<OptimizeResult>,
}

/// Sorts the keys of every catalog at every level, when `sort` is set, and counts the empty
/// values. Files keep their formatting; files already sorted are not written.
pub fn optimize(files: &[CatalogFile], sort: bool) -> Result<OptimizeOutcome, Error> {
    let mut plan = Plan::default();
    let mut results = Vec::new();
    for file in files {
        let flat = file.flat();
        let empty_keys: Vec<String> = flat.iter().filter(|(_, value)| is_blank(value)).map(|(key, _)| key.clone()).collect();
        if sort {
            let text = catalog::sort_keys(&file.text).map_err(|source| Error::InvalidJson { path: file.path.clone(), source })?;
            if text != file.text {
                plan.writes.push(FileWrite { path: file.path.clone(), text, created: false });
            }
        }
        results.push(OptimizeResult {
            file: file.path.clone(),
            language: file.language.clone(),
            sorted_keys: flat.len(),
            empty_keys_found: empty_keys.len(),
            empty_keys,
        });
    }
    Ok(OptimizeOutcome { plan, results })
}
