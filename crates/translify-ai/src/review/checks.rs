// cspell:ignore sdifux Gcpo Bienvenue Bonjour Cliquez élément éléments Erreur fichiers Hallo Lisez Voir Willkommen
//! Free local checks of a translation against its source text: placeholders, ICU arguments,
//! tags, empty values, untranslated text and suspicious lengths.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

/// What an issue is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    /// The meaning differs from the source.
    Meaning,
    /// Spelling, grammar, punctuation or fluency.
    Grammar,
    /// Tone or register.
    Tone,
    /// A placeholder, ICU argument or tag added, lost or changed.
    Placeholder,
    /// A term translated unlike the rest of the catalog.
    Terminology,
    /// Text left in the source language, or no text at all.
    Untranslated,
    /// Anything else.
    Other,
}

impl Category {
    /// The category of a name given by the model; unknown names are [`Category::Other`].
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "meaning" | "accuracy" | "mistranslation" => Self::Meaning,
            "grammar" | "fluency" | "spelling" | "punctuation" => Self::Grammar,
            "tone" | "register" | "style" => Self::Tone,
            "placeholder" | "placeholders" | "markup" | "tag" | "tags" => Self::Placeholder,
            "terminology" | "consistency" | "glossary" => Self::Terminology,
            "untranslated" => Self::Untranslated,
            _ => Self::Other,
        }
    }
}

/// How serious an issue is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Broken: the string will render wrong.
    Error,
    /// Probably wrong.
    Warning,
    /// Worth a look, often fine.
    Hint,
}

/// Who found an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// The local checks.
    Local,
    /// The model.
    Model,
}

/// A problem of a translation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Issue {
    /// What it is about.
    pub category: Category,
    /// How serious it is: the model's issues are warnings.
    pub severity: Severity,
    /// Who found it.
    pub origin: Origin,
    /// A short explanation, in English.
    pub explanation: String,
}

impl Issue {
    pub(crate) fn local(category: Category, severity: Severity, explanation: impl Into<String>) -> Self {
        Self { category, severity, origin: Origin::Local, explanation: explanation.into() }
    }
}

/// Every local check of `translation` against `source`. The languages are BCP 47 tags; text
/// identical to the source is not reported between variants of one language (`en`, `en-GB`).
pub fn check(source: &str, translation: &str, source_language: &str, target_language: &str) -> Vec<Issue> {
    if translation.trim().is_empty() {
        return if source.trim().is_empty() {
            Vec::new()
        } else {
            vec![Issue::local(Category::Untranslated, Severity::Error, "The translation is empty.")]
        };
    }
    let mut issues = check_markup(source, translation);
    if let Some(issue) = identical(source, translation, source_language, target_language) {
        issues.push(issue);
    }
    if let Some(issue) = length(source, translation) {
        issues.push(issue);
    }
    issues
}

/// The checks a corrected text must pass: the same placeholders, ICU arguments and tags as
/// the source.
pub fn check_markup(source: &str, text: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    let (missing, extra) = difference(&placeholders(source), &placeholders(text));
    if !missing.is_empty() {
        issues.push(Issue::local(Category::Placeholder, Severity::Error, format!("Missing placeholders: {}.", missing.join(", "))));
    }
    if !extra.is_empty() {
        issues.push(Issue::local(
            Category::Placeholder,
            Severity::Error,
            format!("Placeholders that the source does not have: {}.", extra.join(", ")),
        ));
    }
    let (missing, extra) = difference(&tags(source), &tags(text));
    if !missing.is_empty() || !extra.is_empty() {
        let mut parts = Vec::new();
        if !missing.is_empty() {
            parts.push(format!("missing {}", missing.join(" ")));
        }
        if !extra.is_empty() {
            parts.push(format!("not in the source {}", extra.join(" ")));
        }
        issues.push(Issue::local(Category::Placeholder, Severity::Error, format!("Tags differ from the source: {}.", parts.join("; "))));
    }
    issues
}

/// The placeholders of a message, with how many times each must appear: ICU arguments
/// (`{name}`, `{count, plural}` and those inside plural or select branches), `{{name}}`, and
/// printf conversions (`%s`, `%1$d`, `%(name)s`). Named placeholders count once, however often
/// they appear; positional printf conversions count every time.
pub fn placeholders(text: &str) -> BTreeMap<String, usize> {
    static PRINTF: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"%%|%(?:\d+\$)?(?:\([A-Za-z_]\w*\))?[-+0#]*\d*(?:\.\d+)?[sdifuxXeEgGcpo@]").ok());
    let mut found = BTreeMap::new();
    braces(text, &mut found);
    if let Some(printf) = PRINTF.as_ref() {
        for matched in printf.find_iter(text).map(|matched| matched.as_str()).filter(|matched| *matched != "%%") {
            let named = matched.contains('$') || matched.contains('(');
            let count = found.entry(matched.to_owned()).or_insert(0);
            *count = if named { 1 } else { *count + 1 };
        }
    }
    found
}

/// Collects `{{x}}` and ICU arguments, entering plural and select branches.
fn braces(text: &str, found: &mut BTreeMap<String, usize>) {
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let after = &rest[start..];
        if let Some(inner) = after.strip_prefix("{{")
            && let Some(end) = inner.find("}}")
            && !inner[..end].contains('{')
        {
            found.insert(format!("{{{{{}}}}}", inner[..end].trim()), 1);
            rest = &inner[end + 2..];
            continue;
        }
        let Some(end) = matching_brace(after) else {
            rest = &after[1..];
            continue;
        };
        argument(&after[1..end], found);
        rest = &after[end + 1..];
    }
}

/// The byte index of the `}` that closes the `{` starting `text`.
fn matching_brace(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// Records an ICU argument (the text between its braces) and the placeholders of its branches.
fn argument(inner: &str, found: &mut BTreeMap<String, usize>) {
    let mut parts = inner.splitn(3, ',');
    let name = parts.next().unwrap_or_default().trim();
    if name.is_empty() {
        return;
    }
    let Some(kind) = parts.next().map(str::trim) else {
        found.insert(format!("{{{name}}}"), 1);
        return;
    };
    found.insert(format!("{{{name}, {kind}}}"), 1);
    if matches!(kind, "plural" | "select" | "selectordinal")
        && let Some(branches) = parts.next()
    {
        let mut rest = branches;
        while let Some(start) = rest.find('{') {
            let Some(end) = matching_brace(&rest[start..]) else { break };
            braces(&rest[start + 1..start + end], found);
            rest = &rest[start + end + 1..];
        }
    }
}

/// The tags of a message, normalized (`<b>`, `</b>`, `<br/>`, `<0>`), with their counts.
pub fn tags(text: &str) -> BTreeMap<String, usize> {
    static TAG: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"<(/?)([A-Za-z][\w.:-]*|\d+)(?:\s+[^<>]*?)?\s*(/?)>").ok());
    let mut found = BTreeMap::new();
    if let Some(tag) = TAG.as_ref() {
        for captures in tag.captures_iter(text) {
            let (closing, name, self_closing) = (&captures[1], &captures[2], &captures[3]);
            *found.entry(format!("<{closing}{name}{self_closing}>")).or_insert(0) += 1;
        }
    }
    found
}

/// What `expected` has more of than `actual`, and the reverse.
fn difference(expected: &BTreeMap<String, usize>, actual: &BTreeMap<String, usize>) -> (Vec<String>, Vec<String>) {
    let less = |a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>| {
        a.iter().filter(|(token, count)| b.get(*token).copied().unwrap_or(0) < **count).map(|(token, _)| token.clone()).collect()
    };
    (less(expected, actual), less(actual, expected))
}

/// The text without its placeholders and tags.
pub(crate) fn plain_text(text: &str) -> String {
    static MARKUP: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(r"\{\{[^{}]*\}\}|\{[^{}]*\}|<[^<>]+>|%(?:\d+\$)?(?:\([A-Za-z_]\w*\))?[-+0#]*\d*(?:\.\d+)?[sdifuxXeEgGcpo@]").ok()
    });
    match MARKUP.as_ref() {
        Some(markup) => markup.replace_all(text, " ").into_owned(),
        None => text.to_owned(),
    }
}

/// Text identical to the source: a hint for names and short labels, a warning for sentences.
fn identical(source: &str, translation: &str, source_language: &str, target_language: &str) -> Option<Issue> {
    let base = |tag: &str| tag.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    if source.trim() != translation.trim() || base(source_language) == base(target_language) {
        return None;
    }
    let plain = plain_text(source);
    let letters = plain.chars().filter(|c| c.is_alphabetic()).count();
    if letters <= 3 {
        return None;
    }
    let words = plain.split_whitespace().filter(|word| word.chars().any(char::is_alphabetic)).count();
    let (severity, explanation) = if words >= 3 {
        (Severity::Warning, "The translation is identical to the source text: it looks untranslated.")
    } else {
        (Severity::Hint, "The translation is identical to the source text: fine for names, brands and codes, not for words to translate.")
    };
    Some(Issue::local(Category::Untranslated, severity, explanation))
}

/// A translation far longer or shorter than its source. Ideographic characters count double.
fn length(source: &str, translation: &str) -> Option<Issue> {
    let width = |text: &str| -> usize { plain_text(text).trim().chars().map(|c| if is_wide(c) { 2 } else { 1 }).sum() };
    let (source_width, translation_width) = (width(source), width(translation));
    if source_width < 20 || translation_width == 0 {
        return None;
    }
    let ratio = translation_width as f64 / source_width as f64;
    let explanation = if ratio > 3.0 {
        format!("The translation is {ratio:.1} times as long as the source: check for added text.")
    } else if ratio < 0.33 {
        format!("The translation is {:.1} times shorter than the source: check for missing text.", 1.0 / ratio)
    } else {
        return None;
    };
    Some(Issue::local(Category::Other, Severity::Warning, explanation))
}

/// Whether `c` is a CJK ideograph, kana or Hangul syllable.
pub(crate) fn is_wide(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7AF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FF60}' | '\u{20000}'..='\u{3FFFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<String> {
        placeholders(text).into_keys().collect()
    }

    #[test]
    fn finds_icu_double_brace_and_printf_placeholders() {
        assert_eq!(tokens("Hello {name}, you have {{count}} messages"), ["{name}", "{{count}}"]);
        assert_eq!(tokens("{count, plural, =0 {No files} one {# file from {owner}} other {# files}}"), ["{count, plural}", "{owner}"]);
        assert_eq!(tokens("{gender, select, male {He} female {She} other {They}} replied"), ["{gender, select}"]);
        assert_eq!(tokens("%s of %d, %1$s, %(user)s, 50% off, 100%%"), ["%(user)s", "%1$s", "%d", "%s"]);
        assert_eq!(placeholders("%s and %s")["%s"], 2);
        assert_eq!(placeholders("{a} {a}")["{a}"], 1);
    }

    #[test]
    fn reports_missing_and_extra_placeholders() {
        let issues = check("Hello {name}", "Bonjour {nom}", "en", "fr");
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|issue| issue.category == Category::Placeholder && issue.severity == Severity::Error));
        assert!(issues[0].explanation.contains("{name}"));
        assert!(issues[1].explanation.contains("{nom}"));
        assert!(check("Hello {name}", "Bonjour {name}", "en", "fr").is_empty());
        // Plural categories may differ between languages, the argument may not.
        let source = "{count, plural, one {# item} other {# items}}";
        assert!(check(source, "{count, plural, one {# élément} few {# x} other {# éléments}}", "en", "fr").is_empty());
        assert!(!check(source, "{n, plural, one {# élément} other {# éléments}}", "en", "fr").is_empty());
        assert!(!check("%s files", "fichiers", "en", "fr").is_empty());
    }

    #[test]
    fn reports_tags_that_differ() {
        assert!(check("Click <b>here</b>", "Cliquez <b>ici</b>", "en", "fr").is_empty());
        assert!(check("Read <0>the terms</0>.<br/>", "Lisez <0>les conditions</0>.<br/>", "en", "fr").is_empty());
        assert!(check(r#"See <a href="/x">docs</a>"#, r#"Voir <a href="/y">docs</a>"#, "en", "fr").is_empty());
        let issues = check("Click <b>here</b>", "Cliquez <strong>ici</strong>", "en", "fr");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].explanation, "Tags differ from the source: missing </b> <b>; not in the source </strong> <strong>.");
        assert!(check("a < b and c > d", "a < b et c > d", "en", "fr").is_empty());
    }

    #[test]
    fn reports_empty_identical_and_suspicious_lengths() {
        assert_eq!(check("Hello", " ", "en", "fr")[0].category, Category::Untranslated);
        assert!(check("", "", "en", "fr").is_empty());
        // Short tokens and names are hints; sentences are warnings; variants of a language pass.
        assert!(check("OK", "OK", "en", "fr").is_empty());
        assert_eq!(check("Translify", "Translify", "en", "fr")[0].severity, Severity::Hint);
        assert_eq!(check("Save your changes", "Save your changes", "en", "de")[0].severity, Severity::Warning);
        assert!(check("Save your changes", "Save your changes", "en", "en-GB").is_empty());
        assert!(check("{count}", "{count}", "en", "fr").is_empty());
        let long = check("An error occurred while saving", "Erreur", "en", "fr");
        assert_eq!(long[0].category, Category::Other);
        let padded = check("Welcome to the dashboard!!", &"Willkommen ".repeat(8), "en", "de");
        assert!(padded[0].explanation.contains("times as long"));
        // Ideographs count double, so a short Japanese translation is not flagged.
        assert!(check("Your changes have been saved", "変更を保存しました", "en", "ja").is_empty());
        assert!(check("Hallo", "Hallo", "de", "nl").iter().all(|issue| issue.severity == Severity::Hint));
        assert!(check("Bienvenue", "Bonjour", "fr", "en").is_empty());
    }

    #[test]
    fn parses_model_categories() {
        assert_eq!(Category::parse("Grammar"), Category::Grammar);
        assert_eq!(Category::parse("terminology"), Category::Terminology);
        assert_eq!(Category::parse("vibes"), Category::Other);
    }
}
