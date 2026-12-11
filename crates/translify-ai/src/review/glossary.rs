// cspell:ignore Créer espace espacement Gérer Inviter membres Ouvrir Paramètres Partager Quitter Renommer Salut Supprimer travail Voir votre
//! A language's glossary, computed locally: the terms that recur in the source catalog and
//! the translation they most often get, so that the model can judge terminology consistency.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use super::checks::plain_text;

/// A recurring source term and its dominant translation in one language.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GlossaryEntry {
    /// The source term, lowercase: one or two words.
    pub term: String,
    /// Its most frequent translation, lowercase: one to three words.
    pub translation: String,
    /// Source strings that contain the term.
    pub occurrences: usize,
    /// Share of those strings whose translation contains `translation`, from 0 to 1.
    pub consistency: f64,
}

/// Words never taken as terms.
const STOPWORDS: &[&str] = &[
    "a", "about", "after", "again", "all", "also", "an", "and", "any", "are", "as", "at", "be", "because", "been", "before", "being",
    "both", "but", "by", "can", "could", "did", "do", "does", "each", "for", "from", "had", "has", "have", "here", "how", "if", "in",
    "into", "is", "it", "its", "just", "may", "might", "more", "most", "much", "must", "need", "no", "not", "of", "on", "once", "only",
    "or", "other", "our", "ours", "out", "over", "per", "please", "should", "so", "some", "such", "than", "that", "the", "their", "them",
    "then", "there", "these", "they", "this", "those", "through", "to", "too", "under", "until", "up", "very", "via", "was", "we", "were",
    "what", "when", "where", "which", "while", "who", "will", "with", "within", "without", "would", "you", "your", "yours",
];

/// The glossary of a language from its `(source, translation)` pairs: at most `limit` terms,
/// the most frequent first. A term recurs in at least three strings; its translation is the
/// target phrase that best follows it (Dice coefficient over the strings), kept when it appears
/// in at least half of the term's strings.
pub fn build(pairs: &[(&str, &str)], limit: usize) -> Vec<GlossaryEntry> {
    let stopwords: HashSet<&str> = STOPWORDS.iter().copied().collect();
    let sources: Vec<HashSet<String>> = pairs.iter().map(|(source, _)| source_terms(source, &stopwords)).collect();
    let targets: Vec<HashSet<String>> = pairs.iter().map(|(_, translation)| ngrams(&words(translation), 3)).collect();

    let mut documents: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, terms) in sources.iter().enumerate() {
        for term in terms {
            documents.entry(term).or_default().push(index);
        }
    }
    let mut target_frequency: HashMap<&str, usize> = HashMap::new();
    for phrases in &targets {
        for phrase in phrases {
            *target_frequency.entry(phrase).or_default() += 1;
        }
    }

    let mut candidates: Vec<(&str, &Vec<usize>)> =
        documents.iter().filter(|(_, docs)| docs.len() >= 3).map(|(term, docs)| (*term, docs)).collect();
    candidates.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(b.0)));

    let mut entries = Vec::new();
    for (term, docs) in candidates {
        if entries.len() >= limit {
            break;
        }
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for &index in docs {
            for phrase in &targets[index] {
                *counts.entry(phrase).or_default() += 1;
            }
        }
        let dice = |phrase: &str, count: usize| 2.0 * count as f64 / (docs.len() + target_frequency[phrase]) as f64;
        let best = counts.iter().map(|(phrase, count)| dice(phrase, *count)).fold(0.0, f64::max);
        // Among the phrases that follow the term as well as the best one, the longest is the
        // fullest translation: "espace de travail" rather than "espace".
        let chosen = counts
            .iter()
            .filter(|(phrase, count)| **count >= 2 && dice(phrase, **count) >= best * 0.95)
            .max_by(|a, b| a.0.split(' ').count().cmp(&b.0.split(' ').count()).then_with(|| b.0.cmp(a.0)));
        let Some((translation, count)) = chosen else { continue };
        let consistency = *count as f64 / docs.len() as f64;
        if consistency >= 0.5 && best >= 0.4 {
            entries.push(GlossaryEntry {
                term: term.to_owned(),
                translation: (*translation).to_owned(),
                occurrences: docs.len(),
                consistency,
            });
        }
    }
    entries
}

/// Whether `text` contains the glossary phrase `phrase`, on word boundaries.
pub(crate) fn contains(text: &str, phrase: &str) -> bool {
    let words = words(text);
    let needle: Vec<&str> = phrase.split(' ').collect();
    words.windows(needle.len()).any(|window| window.iter().zip(&needle).all(|(word, wanted)| word == wanted))
}

/// The lowercase words of a text, without placeholders and tags.
fn words(text: &str) -> Vec<String> {
    plain_text(text)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .map(|word| word.trim_matches('-'))
        .filter(|word| word.chars().any(char::is_alphabetic))
        .map(str::to_owned)
        .collect()
}

/// The candidate terms of a source text: words of four letters or more, and pairs of words of
/// three letters or more, leaving stopwords out.
fn source_terms(text: &str, stopwords: &HashSet<&str>) -> HashSet<String> {
    let words = words(text);
    let useful = |word: &str, min: usize| word.chars().count() >= min && !stopwords.contains(word);
    let mut terms: HashSet<String> = words.iter().filter(|word| useful(word, 4)).cloned().collect();
    terms.extend(words.windows(2).filter(|pair| useful(&pair[0], 3) && useful(&pair[1], 3)).map(|pair| pair.join(" ")));
    terms
}

/// Every phrase of one to `max` consecutive words.
fn ngrams(words: &[String], max: usize) -> HashSet<String> {
    (1..=max).flat_map(|size| words.windows(size).map(|window| window.join(" "))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_recurring_terms_and_their_dominant_translation() {
        let pairs = [
            ("Create a workspace", "Créer un espace de travail"),
            ("Open the workspace", "Ouvrir l'espace de travail"),
            ("Share your workspace", "Partager votre espace de travail"),
            ("Delete this workspace", "Supprimer cet espace de travail"),
            ("Rename workspace", "Renommer le workspace"),
            ("Account settings", "Paramètres du compte"),
            ("Invite members", "Inviter des membres"),
            ("Log out", "Quitter"),
        ];
        let glossary = build(&pairs, 10);
        assert_eq!(glossary.len(), 1, "{glossary:?}");
        let entry = &glossary[0];
        assert_eq!((entry.term.as_str(), entry.translation.as_str(), entry.occurrences), ("workspace", "espace de travail", 5));
        assert!((entry.consistency - 0.8).abs() < 1e-9);
    }

    #[test]
    fn ignores_rare_terms_and_placeholders() {
        let pairs = [("Hello {name}", "Bonjour {name}"), ("Bye {name}", "Salut {name}"), ("See {name}", "Voir {name}")];
        assert!(build(&pairs, 10).is_empty());
        assert!(contains("Gérer l'espace de travail", "espace de travail"));
        assert!(!contains("Mon espacement", "espace"));
    }
}
