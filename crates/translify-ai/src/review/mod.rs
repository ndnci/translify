//! Reviewing existing translations: free local checks, then batches sent to the model, which
//! scores each translation from 0 to 100 and suggests a better one below the threshold.
//!
//! The caller loads the catalogs and the [`ReviewCache`], runs [`review`], saves the cache
//! (even when the review failed half-way, to keep the verdicts already paid for), shows the
//! [`ReviewReport`], and writes the suggestions the user accepts with [`apply`].

use std::collections::{BTreeMap, HashMap, HashSet};

use globset::{Glob, GlobSet, GlobSetBuilder};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;
use translify_config::Ai;

use crate::Error;
use crate::chat::{Chat, ChatRequest, Message, Usage};
use crate::prompts::{self, ReferencePair, ReviewPromptItem};

mod cache;
pub mod checks;
pub mod glossary;

use cache::{ModelIssue, Verdict};
pub use cache::{REVIEW_CACHE_FILE, ReviewCache};
pub use checks::{Category, Issue, Origin, Severity, check, check_markup};
pub use glossary::GlossaryEntry;

/// The default score under which a translation gets a suggestion.
pub const DEFAULT_MIN_SCORE: u8 = 80;
/// The default number of keys per review request.
pub const DEFAULT_BATCH_SIZE: usize = 60;
/// Glossary terms computed per language.
const GLOSSARY_SIZE: usize = 60;
/// Glossary terms sent with one batch, those found in its source texts.
const GLOSSARY_PER_BATCH: usize = 25;
/// Translations of other keys shown with each batch for tone and register.
const REFERENCES: usize = 6;
/// The highest score of a translation that the local checks found broken.
const BROKEN_SCORE_CAP: u8 = 50;

/// What to review and how.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewOptions {
    /// BCP 47 tag of the source language, the project's default language.
    pub source_language: String,
    /// The languages to review; all the target catalogs when empty.
    pub languages: Vec<String>,
    /// Glob patterns of the dot-keys to review; all keys when empty. `*` crosses dots, and a
    /// pattern without wildcard also selects the keys under it: `auth` is `auth` and `auth.*`.
    pub keys: Vec<String>,
    /// Translations scoring below it get a suggestion.
    pub min_score: u8,
    /// The reviewing model.
    pub model: String,
    /// Sampling temperature.
    pub temperature: f64,
    /// Keys per request.
    pub batch_size: usize,
}

impl ReviewOptions {
    /// The options of the project's `ai` configuration, with the review's own defaults.
    pub fn from_config(ai: &Ai, source_language: &str) -> Self {
        Self {
            source_language: source_language.to_owned(),
            languages: Vec::new(),
            keys: Vec::new(),
            min_score: DEFAULT_MIN_SCORE,
            model: ai.model.clone(),
            temperature: ai.temperature,
            batch_size: DEFAULT_BATCH_SIZE,
        }
    }
}

/// How far the review of a language is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewProgress {
    /// The language.
    pub language: String,
    /// Translations with a verdict so far, cached ones included.
    pub reviewed: usize,
    /// Of those, verdicts taken from the cache.
    pub cached: usize,
    /// Translations to review.
    pub total: usize,
}

/// The outcome of a review.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewReport {
    /// The reviewing model.
    pub model: String,
    /// The source language.
    pub source_language: String,
    /// The threshold of suggestions.
    pub min_score: u8,
    /// One report per language, in review order.
    pub languages: Vec<LanguageReport>,
    /// Tokens and cost of this run's requests, when reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// The review of one language.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguageReport {
    /// The language.
    pub language: String,
    /// Translations with a score.
    pub reviewed: usize,
    /// Of those, scores taken from the cache.
    pub cached: usize,
    /// The average score, to one decimal; none when nothing was reviewed.
    pub average_score: Option<f64>,
    /// The translations scoring below the threshold, lowest score first.
    pub items: Vec<ReviewItem>,
    /// Keys that the model did not score, even after a retry.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreviewed: Vec<String>,
    /// The language's glossary, as sent to the model.
    pub glossary: Vec<GlossaryEntry>,
}

/// A reviewed translation.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewItem {
    /// The dot-key.
    pub key: String,
    /// The source text.
    pub source: String,
    /// The current translation.
    pub translation: String,
    /// From 0 (wrong) to 100 (perfect). Capped at 50 when the local checks found it broken.
    pub score: u8,
    /// The local checks' issues, then the model's.
    pub issues: Vec<Issue>,
    /// A corrected translation, already checked to keep the source's placeholders and tags.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// Whether the verdict came from the cache.
    pub cached: bool,
}

/// A suggestion to accept or reject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Suggestion {
    /// The language.
    pub language: String,
    /// The dot-key.
    pub key: String,
    /// The current translation.
    pub current: String,
    /// The suggested one.
    pub suggested: String,
    /// The current translation's score.
    pub score: u8,
}

impl ReviewReport {
    /// Every suggestion, language by language, lowest score first.
    pub fn suggestions(&self) -> Vec<Suggestion> {
        self.languages
            .iter()
            .flat_map(|language| {
                language.items.iter().filter_map(|item| {
                    item.suggestion.as_ref().map(|suggested| Suggestion {
                        language: language.language.clone(),
                        key: item.key.clone(),
                        current: item.translation.clone(),
                        suggested: suggested.clone(),
                        score: item.score,
                    })
                })
            })
            .collect()
    }
}

/// The accepted suggestions as the values to write: language, then dot-key, then new value.
pub fn apply<'a>(accepted: impl IntoIterator<Item = &'a Suggestion>) -> BTreeMap<String, IndexMap<String, String>> {
    let mut changes: BTreeMap<String, IndexMap<String, String>> = BTreeMap::new();
    for suggestion in accepted {
        changes.entry(suggestion.language.clone()).or_default().insert(suggestion.key.clone(), suggestion.suggested.clone());
    }
    changes
}

/// A translation to review.
#[derive(Debug)]
struct Pair<'a> {
    key: &'a str,
    source: &'a str,
    translation: &'a str,
    local: Vec<Issue>,
    hash: String,
}

/// Reviews the translations of each selected language against the `source` catalog (the
/// default language's flat catalog, dot-key to text). `targets` holds the flat catalog of each
/// language. Keys missing from a target, or empty in the source, are left out: `translate`
/// handles them. Verdicts of the cache are reused; new ones are added to it. Fails on the
/// first provider error; a batch that twice returns invalid JSON is reported as unreviewed.
pub fn review(
    chat: &dyn Chat,
    options: &ReviewOptions,
    source: &IndexMap<String, String>,
    targets: &IndexMap<String, IndexMap<String, String>>,
    cache: &mut ReviewCache,
    on_progress: &mut dyn FnMut(&ReviewProgress),
) -> Result<ReviewReport, Error> {
    let filter = key_filter(&options.keys)?;
    cache.begin();
    let languages: Vec<&str> = if options.languages.is_empty() {
        targets.keys().map(String::as_str).filter(|language| *language != options.source_language).collect()
    } else {
        options.languages.iter().map(String::as_str).collect()
    };
    let mut report = ReviewReport {
        model: options.model.clone(),
        source_language: options.source_language.clone(),
        min_score: options.min_score,
        languages: Vec::new(),
        usage: None,
    };
    for language in languages {
        let Some(target) = targets.get(language) else {
            return Err(Error::UnknownLanguage { language: language.to_owned() });
        };
        let language_report =
            review_language(chat, options, language, source, target, filter.as_ref(), cache, &mut report.usage, on_progress)?;
        report.languages.push(language_report);
    }
    if options.languages.is_empty() && options.keys.is_empty() {
        cache.prune();
    }
    Ok(report)
}

#[allow(clippy::too_many_arguments)]
fn review_language(
    chat: &dyn Chat,
    options: &ReviewOptions,
    language: &str,
    source: &IndexMap<String, String>,
    target: &IndexMap<String, String>,
    filter: Option<&GlobSet>,
    cache: &mut ReviewCache,
    usage: &mut Option<Usage>,
    on_progress: &mut dyn FnMut(&ReviewProgress),
) -> Result<LanguageReport, Error> {
    let all: Vec<(&str, &str, &str)> = source
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .filter_map(|(key, text)| target.get(key).map(|translation| (key.as_str(), text.as_str(), translation.as_str())))
        .collect();
    let glossary = glossary::build(&all.iter().map(|(_, source, translation)| (*source, *translation)).collect::<Vec<_>>(), GLOSSARY_SIZE);

    let pairs: Vec<Pair<'_>> = all
        .iter()
        .filter(|(key, _, _)| filter.is_none_or(|filter| filter.is_match(key)))
        .map(|&(key, source, translation)| {
            let mut local = check(source, translation, &options.source_language, language);
            local.extend(terminology(source, translation, &glossary));
            Pair { key, source, translation, local, hash: cache::hash(language, key, source, translation, &options.model) }
        })
        .collect();

    // Cached verdicts are reused unless the threshold rose above a score left without suggestion.
    let mut verdicts: HashMap<&str, (Verdict, bool)> = HashMap::new();
    for pair in &pairs {
        if let Some(verdict) = cache.get(&pair.hash)
            && (verdict.suggestion.is_some() || verdict.score >= options.min_score)
        {
            verdicts.insert(pair.key, (verdict.clone(), true));
        }
    }
    let cached = verdicts.len();
    let mut progress = ReviewProgress { language: language.to_owned(), reviewed: cached, cached, total: pairs.len() };
    chat.progress(progress.reviewed, progress.total);
    on_progress(&progress);

    let by_key: HashMap<&str, &Pair<'_>> = pairs.iter().map(|pair| (pair.key, pair)).collect();
    let pending: Vec<&str> = pairs.iter().map(|pair| pair.key).filter(|key| !verdicts.contains_key(key)).collect();
    let references = reference_candidates(&all);
    let mut unreviewed = Vec::new();
    for batch in batches(&pending, options.batch_size) {
        let mut remaining: Vec<&str> = batch.clone();
        let mut retry = true;
        loop {
            let items: Vec<&Pair<'_>> = remaining.iter().map(|key| by_key[key]).collect();
            let request = review_request(options, language, &items, &glossary, &references);
            let response = chat.complete(&request)?;
            *usage = Usage::merge(*usage, response.usage);
            if let Some(answers) = parse_reviews(&response.content, &remaining) {
                for (key, verdict) in answers {
                    if let Some(pair) = by_key.get(key) {
                        cache.insert(pair.hash.clone(), verdict.clone());
                        verdicts.insert(pair.key, (verdict, false));
                    }
                }
                remaining.retain(|key| !verdicts.contains_key(key));
            }
            if remaining.is_empty() || !retry {
                break;
            }
            retry = false;
        }
        unreviewed.extend(remaining.iter().map(|key| (*key).to_owned()));
        progress.reviewed += batch.len() - remaining.len();
        chat.progress(progress.reviewed, progress.total);
        on_progress(&progress);
    }

    let mut items = Vec::new();
    let mut total_score = 0u64;
    for pair in &pairs {
        let Some((verdict, from_cache)) = verdicts.remove(pair.key) else { continue };
        let item = item(pair, verdict, from_cache, options.min_score);
        total_score += u64::from(item.score);
        items.push(item);
    }
    let reviewed = items.len();
    let average_score = (reviewed > 0).then(|| (total_score as f64 / reviewed as f64 * 10.0).round() / 10.0);
    items.retain(|item| item.score < options.min_score);
    items.sort_by_key(|item| item.score);
    Ok(LanguageReport { language: language.to_owned(), reviewed, cached, average_score, items, unreviewed, glossary })
}

/// The report item of a pair: its local issues and the model's, a score capped when the local
/// checks found it broken, and the suggestion if it keeps the source's placeholders and tags.
fn item(pair: &Pair<'_>, verdict: Verdict, cached: bool, min_score: u8) -> ReviewItem {
    let broken = pair.local.iter().any(|issue| issue.severity == Severity::Error);
    let score = if broken { verdict.score.min(BROKEN_SCORE_CAP) } else { verdict.score };
    let mut issues = pair.local.clone();
    issues.extend(verdict.issues.into_iter().map(|issue| Issue {
        category: issue.category,
        severity: Severity::Warning,
        origin: Origin::Model,
        explanation: issue.explanation,
    }));
    let mut suggestion = verdict.suggestion.filter(|suggestion| score < min_score && suggestion.trim() != pair.translation.trim());
    if let Some(text) = &suggestion {
        let problems = check_markup(pair.source, text);
        if !problems.is_empty() {
            let details: Vec<&str> = problems.iter().map(|problem| problem.explanation.as_str()).collect();
            issues.push(Issue::local(
                Category::Placeholder,
                Severity::Hint,
                format!("The model's suggestion was discarded because it breaks the source's markup: {}", details.join(" ")),
            ));
            suggestion = None;
        }
    }
    ReviewItem {
        key: pair.key.to_owned(),
        source: pair.source.to_owned(),
        translation: pair.translation.to_owned(),
        score,
        issues,
        suggestion,
        cached,
    }
}

/// A hint when the translation departs from a consistent glossary entry of its source.
fn terminology(source: &str, translation: &str, glossary: &[GlossaryEntry]) -> Vec<Issue> {
    glossary
        .iter()
        .filter(|entry| {
            entry.consistency >= 0.6 && glossary::contains(source, &entry.term) && !glossary::contains(translation, &entry.translation)
        })
        .map(|entry| {
            Issue::local(
                Category::Terminology,
                Severity::Hint,
                format!("\"{}\" is usually translated as \"{}\" in this catalog.", entry.term, entry.translation),
            )
        })
        .collect()
}

/// The key filter of the patterns, if any.
fn key_filter(patterns: &[String]) -> Result<Option<GlobSet>, Error> {
    if patterns.is_empty() {
        return Ok(None);
    }
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let wildcard = pattern.contains(['*', '?', '[', '{']);
        let variants = if wildcard { vec![pattern.clone()] } else { vec![pattern.clone(), format!("{pattern}.*")] };
        for variant in variants {
            let glob =
                Glob::new(&variant).map_err(|error| Error::Pattern { pattern: pattern.clone(), message: error.kind().to_string() })?;
            builder.add(glob);
        }
    }
    builder.build().map(Some).map_err(|error| Error::Pattern { pattern: patterns.join(", "), message: error.to_string() })
}

/// Splits keys into batches of at most `size`, keeping the keys of one file or namespace (same
/// first segment) together: a group that does not fit in the current batch starts the next
/// one, and a group larger than a batch fills whole batches.
pub fn batches<'a>(keys: &[&'a str], size: usize) -> Vec<Vec<&'a str>> {
    let size = size.max(1);
    let mut groups: IndexMap<&str, Vec<&str>> = IndexMap::new();
    for key in keys {
        groups.entry(key.split('.').next().unwrap_or_default()).or_default().push(key);
    }
    let mut batches: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for group in groups.into_values() {
        if !current.is_empty() && current.len() + group.len() > size {
            batches.push(std::mem::take(&mut current));
        }
        for key in group {
            current.push(key);
            if current.len() == size {
                batches.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

/// Translations of the catalog that can show its tone: sentences of a reasonable length, picked
/// evenly across the catalog.
fn reference_candidates<'a>(all: &[(&'a str, &'a str, &'a str)]) -> Vec<(&'a str, &'a str, &'a str)> {
    let suitable: Vec<_> = all
        .iter()
        .filter(|(_, source, translation)| {
            let length = source.chars().count();
            (15..=160).contains(&length) && source.contains(' ') && !translation.trim().is_empty() && source.trim() != translation.trim()
        })
        .copied()
        .collect();
    let wanted = REFERENCES * 2;
    if suitable.len() <= wanted {
        return suitable;
    }
    (0..wanted).map(|index| suitable[index * suitable.len() / wanted]).collect()
}

fn review_request(
    options: &ReviewOptions,
    language: &str,
    items: &[&Pair<'_>],
    glossary: &[GlossaryEntry],
    references: &[(&str, &str, &str)],
) -> ChatRequest {
    let in_batch: HashSet<&str> = items.iter().map(|pair| pair.key).collect();
    let terms: Vec<(String, String)> = glossary
        .iter()
        .filter(|entry| items.iter().any(|pair| glossary::contains(pair.source, &entry.term)))
        .take(GLOSSARY_PER_BATCH)
        .map(|entry| (entry.term.clone(), entry.translation.clone()))
        .collect();
    let references: Vec<ReferencePair<'_>> = references
        .iter()
        .filter(|(key, _, _)| !in_batch.contains(key))
        .take(REFERENCES)
        .map(|&(_, source, translation)| ReferencePair { source, translation })
        .collect();
    let prompt_items: Vec<ReviewPromptItem<'_>> = items
        .iter()
        .map(|pair| ReviewPromptItem {
            key: pair.key,
            source: pair.source,
            translation: pair.translation,
            hints: pair.local.iter().map(|issue| format!("{}: {}", category_name(issue.category), issue.explanation)).collect(),
        })
        .collect();
    ChatRequest {
        model: options.model.clone(),
        temperature: options.temperature,
        messages: vec![
            Message::system(prompts::review_system(&options.source_language, language, options.min_score)),
            Message::user(prompts::review_user(&options.source_language, language, &terms, &references, &prompt_items)),
        ],
        json: true,
    }
}

fn category_name(category: Category) -> String {
    serde_json::to_value(category).ok().and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Reads a review answer: `{"reviews": [...]}` or a bare array. Returns none when it is not
/// that JSON at all; otherwise the verdict of each expected key answered with a valid score.
/// Unknown keys are ignored, and a key answered twice keeps its first answer.
fn parse_reviews<'k>(raw: &str, expected: &[&'k str]) -> Option<Vec<(&'k str, Verdict)>> {
    let value: Value = serde_json::from_str(crate::translate::unfenced(raw)).ok()?;
    let reviews = match &value {
        Value::Array(reviews) => reviews,
        Value::Object(object) => object.get("reviews")?.as_array()?,
        _ => return None,
    };
    let mut answered: HashSet<&str> = HashSet::new();
    let mut verdicts = Vec::new();
    for review in reviews {
        let Some(key) = review["key"].as_str().and_then(|key| expected.iter().find(|expected| **expected == key)) else { continue };
        let score = match &review["score"] {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => text.trim().parse::<f64>().ok(),
            _ => None,
        };
        let Some(score) = score.filter(|score| score.is_finite()) else { continue };
        if !answered.insert(key) {
            continue;
        }
        let issues = review["issues"]
            .as_array()
            .map(|issues| {
                issues
                    .iter()
                    .filter_map(|issue| {
                        let explanation = issue["explanation"].as_str().or_else(|| issue["message"].as_str())?.trim();
                        (!explanation.is_empty()).then(|| ModelIssue {
                            category: Category::parse(issue["category"].as_str().unwrap_or_default()),
                            explanation: explanation.to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let suggestion = review["suggestion"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
        verdicts.push((*key, Verdict { score: score.round().clamp(0.0, 100.0) as u8, issues, suggestion }));
    }
    Some(verdicts)
}

#[cfg(test)]
mod tests;
