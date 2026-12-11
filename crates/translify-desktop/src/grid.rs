// Sample translations, not English. cspell:ignore Bonjour Accueil Allez allez
//! The translations as a grid, without the interface: one row per key of a logical file, one
//! column per language, and the filters of the Translations tab.

use std::collections::{BTreeMap, HashSet};

use translify_ai::review::ReviewCache;
use translify_cli::studio::Group;
use translify_core::catalog::{self, CatalogFile};

use crate::workspace::{Cell, Edits};

/// A key of a logical file, with its value in each language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The index of its logical file in [`Grid::groups`].
    pub group: usize,
    /// The dot key.
    pub key: String,
    /// The value in each language of [`Grid::languages`], `None` when the key is missing.
    pub values: Vec<Option<String>>,
}

/// Every key of the project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    /// The columns: the default language first.
    pub languages: Vec<String>,
    /// The logical files.
    pub groups: Vec<Group>,
    /// The rows, by logical file then key.
    pub rows: Vec<Row>,
}

/// What the Translations tab shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Text the key or a value contains, ignoring case.
    pub query: String,
    /// Only the keys of this logical file.
    pub group: Option<usize>,
    /// Only the keys whose first segment is this.
    pub namespace: Option<String>,
    /// The languages shown, as indexes of [`Grid::languages`]; the checks below look at them.
    pub columns: Vec<usize>,
    /// Keys a shown language lacks.
    pub missing: bool,
    /// Keys with an empty value in a shown language.
    pub empty: bool,
    /// Keys whose translation is the source text itself.
    pub identical: bool,
    /// Keys whose translation the last review scored low.
    pub low_score: bool,
}

impl Filter {
    /// Whether one of the problem filters is on: a row then needs one of the problems.
    fn checks(&self) -> bool {
        self.missing || self.empty || self.identical || self.low_score
    }
}

/// Cells a review scored below the threshold: row and language indexes.
pub type LowScores = HashSet<(usize, usize)>;

/// The first segment of a key: its namespace.
pub fn namespace(key: &str) -> &str {
    key.split('.').next().unwrap_or(key)
}

impl Grid {
    /// The grid of `files`, grouped into `groups`, with `languages` as columns.
    pub fn build(files: &[CatalogFile], groups: &[Group], languages: &[String]) -> Grid {
        let mut rows = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            let flats: Vec<_> = languages
                .iter()
                .map(|language| {
                    group
                        .files
                        .get(language)
                        .and_then(|relative| files.iter().find(|file| file.relative == *relative))
                        .map(CatalogFile::flat)
                        .unwrap_or_default()
                })
                .collect();
            let mut keys: Vec<&String> = Vec::new();
            let mut seen: HashSet<&String> = HashSet::new();
            for flat in &flats {
                for key in flat.keys() {
                    if seen.insert(key) {
                        keys.push(key);
                    }
                }
            }
            keys.sort_by(|a, b| catalog::locale_compare(a, b));
            rows.extend(keys.into_iter().map(|key| Row {
                group: index,
                key: key.clone(),
                values: flats.iter().map(|flat| flat.get(key).cloned()).collect(),
            }));
        }
        Grid { languages: languages.to_vec(), groups: groups.to_vec(), rows }
    }

    /// The cell of a row in a language.
    pub fn cell(&self, row: usize, language: usize) -> Cell {
        let row = &self.rows[row];
        Cell { group: self.groups[row.group].id.clone(), key: row.key.clone(), language: self.languages[language].clone() }
    }

    /// The value of a cell, with the edit not saved yet when there is one.
    pub fn value<'a>(&'a self, row: usize, language: usize, edits: &'a Edits) -> Option<&'a str> {
        if !edits.is_empty()
            && let Some(edit) = edits.get(&self.cell(row, language))
        {
            return Some(edit);
        }
        self.rows[row].values[language].as_deref()
    }

    /// The namespaces of the keys of `group` (every group when `None`), with their key count.
    pub fn namespaces(&self, group: Option<usize>) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for row in self.rows.iter().filter(|row| group.is_none_or(|group| row.group == group)) {
            *counts.entry(namespace(&row.key)).or_default() += 1;
        }
        let mut namespaces: Vec<(String, usize)> = counts.into_iter().map(|(name, count)| (name.to_owned(), count)).collect();
        namespaces.sort_by(|a, b| catalog::locale_compare(&a.0, &b.0));
        namespaces
    }

    /// The number of keys of each group.
    pub fn group_counts(&self) -> Vec<usize> {
        let mut counts = vec![0; self.groups.len()];
        for row in &self.rows {
            counts[row.group] += 1;
        }
        counts
    }

    /// The rows the filter shows, in order.
    pub fn filter(&self, filter: &Filter, edits: &Edits, low: &LowScores) -> Vec<usize> {
        let query = filter.query.trim().to_lowercase();
        (0..self.rows.len())
            .filter(|&index| {
                let row = &self.rows[index];
                if filter.group.is_some_and(|group| row.group != group) {
                    return false;
                }
                if filter.namespace.as_deref().is_some_and(|name| namespace(&row.key) != name) {
                    return false;
                }
                if !query.is_empty()
                    && !row.key.to_lowercase().contains(&query)
                    && !(0..self.languages.len())
                        .any(|language| self.value(index, language, edits).is_some_and(|value| value.to_lowercase().contains(&query)))
                {
                    return false;
                }
                !filter.checks() || self.has_problem(index, filter, edits, low)
            })
            .collect()
    }

    fn has_problem(&self, row: usize, filter: &Filter, edits: &Edits, low: &LowScores) -> bool {
        let source = self.value(row, 0, edits);
        filter.columns.iter().any(|&language| {
            let value = self.value(row, language, edits);
            let translated = language != 0;
            (filter.missing && value.is_none())
                || (filter.empty && value.is_some_and(|value| value.trim().is_empty()))
                || (filter.identical && translated && value.is_some_and(|value| !value.trim().is_empty() && Some(value) == source))
                || (filter.low_score && low.contains(&(row, language)))
        })
    }

    /// The cells whose translation `model` scored below `min_score` in the review cache, for
    /// the same source text and translation.
    pub fn low_scores(&self, cache: &ReviewCache, model: &str, min_score: u8) -> LowScores {
        let mut low = LowScores::new();
        for (index, row) in self.rows.iter().enumerate() {
            let Some(source) = row.values.first().and_then(Option::as_deref).filter(|source| !source.trim().is_empty()) else {
                continue;
            };
            for (language, value) in row.values.iter().enumerate().skip(1) {
                let Some(value) = value else { continue };
                if cache.score(&self.languages[language], &row.key, source, value, model).is_some_and(|score| score < min_score) {
                    low.insert((index, language));
                }
            }
        }
        low
    }
}

#[cfg(test)]
mod tests {
    use indexmap::IndexMap;
    use translify_ai::review::{self, ReviewOptions};
    use translify_ai::testing::FakeChat;
    use translify_cli::studio::group_files;

    use super::*;

    fn file(relative: &str, text: &str) -> CatalogFile {
        CatalogFile::parse(std::path::Path::new("/p"), relative, text.to_owned()).unwrap()
    }

    fn grid() -> Grid {
        let files = vec![
            file("messages/en.json", r#"{"home": {"title": "Hello", "cta": "Go", "blank": ""}, "nav": {"home": "Home"}}"#),
            file("messages/fr.json", r#"{"home": {"title": "Bonjour", "cta": "Go", "blank": ""}, "nav": {"home": "Accueil"}, "old": "x"}"#),
            file("messages/de.json", r#"{"home": {"title": "Hallo"}}"#),
        ];
        let groups = group_files(files.iter().map(|file| (file.relative.as_str(), file.language.as_str())));
        Grid::build(&files, &groups, &["en".into(), "de".into(), "fr".into()])
    }

    fn keys(grid: &Grid, rows: &[usize]) -> Vec<String> {
        rows.iter().map(|&row| grid.rows[row].key.clone()).collect()
    }

    fn all(grid: &Grid) -> Filter {
        Filter { columns: (0..grid.languages.len()).collect(), ..Filter::default() }
    }

    #[test]
    fn builds_one_row_per_key_with_a_value_per_language() {
        let grid = grid();
        assert_eq!(keys(&grid, &(0..grid.rows.len()).collect::<Vec<_>>()), ["home.blank", "home.cta", "home.title", "nav.home", "old"]);
        let title = &grid.rows[2];
        assert_eq!(title.values, [Some("Hello".into()), Some("Hallo".into()), Some("Bonjour".into())]);
        assert_eq!(grid.rows[4].values, [None, None, Some("x".into())]);
        assert_eq!(grid.namespaces(None), [("home".into(), 3), ("nav".into(), 1), ("old".into(), 1)]);
        assert_eq!(grid.group_counts(), [5]);
    }

    #[test]
    fn filters_by_text_namespace_and_problem() {
        let grid = grid();
        let none = Edits::new();
        let low = LowScores::new();
        let show = |filter: &Filter| keys(&grid, &grid.filter(filter, &none, &low));
        assert_eq!(show(&Filter { query: "ACCUEIL".into(), ..all(&grid) }), ["nav.home"]);
        assert_eq!(show(&Filter { namespace: Some("home".into()), ..all(&grid) }).len(), 3);
        assert_eq!(show(&Filter { missing: true, ..all(&grid) }), ["home.blank", "home.cta", "nav.home", "old"]);
        assert_eq!(show(&Filter { missing: true, columns: vec![0, 2], ..all(&grid) }), ["old"]);
        assert_eq!(show(&Filter { empty: true, ..all(&grid) }), ["home.blank"]);
        assert_eq!(show(&Filter { identical: true, ..all(&grid) }), ["home.cta"]);
        assert_eq!(show(&Filter { identical: true, empty: true, ..all(&grid) }), ["home.blank", "home.cta"]);
    }

    #[test]
    fn unsaved_edits_count_as_values() {
        let grid = grid();
        let mut edits = Edits::new();
        edits.insert(grid.cell(1, 2), "Allez".into());
        assert_eq!(grid.value(1, 2, &edits), Some("Allez"));
        let filter = Filter { identical: true, ..all(&grid) };
        assert!(grid.filter(&filter, &edits, &LowScores::new()).is_empty());
        let search = Filter { query: "allez".into(), ..all(&grid) };
        assert_eq!(keys(&grid, &grid.filter(&search, &edits, &LowScores::new())), ["home.cta"]);
    }

    #[test]
    fn finds_the_translations_a_review_scored_low() {
        let grid = grid();
        let chat = FakeChat::new(|request| {
            let low = request.messages[1].content.contains("\"Bonjour\"");
            let key = if low { "home.title" } else { "nav.home" };
            Ok(format!(r#"{{"reviews": [{{"key": "{key}", "score": 30}}]}}"#))
        });
        let source: IndexMap<String, String> = [("home.title".to_owned(), "Hello".to_owned())].into();
        let targets: IndexMap<String, IndexMap<String, String>> =
            [("fr".to_owned(), [("home.title".to_owned(), "Bonjour".to_owned())].into())].into();
        let mut cache = ReviewCache::default();
        let options = ReviewOptions { languages: vec!["fr".into()], ..ReviewOptions::from_config(&Default::default(), "en") };
        review::review(&chat, &options, &source, &targets, &mut cache, &mut |_| {}).unwrap();
        let low = grid.low_scores(&cache, &options.model, 80);
        assert_eq!(low, LowScores::from([(2, 2)]));
        assert_eq!(keys(&grid, &grid.filter(&Filter { low_score: true, ..all(&grid) }, &Edits::new(), &low)), ["home.title"]);
        assert!(grid.low_scores(&cache, &options.model, 20).is_empty());
    }
}
