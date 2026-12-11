//! Questions asked on standard input, one line per answer. Everything reads from a [`BufRead`]
//! and writes to a [`Write`], so that tests drive it with plain strings.

use std::io::{self, BufRead, Write};

use translify_ai::review::{ReviewItem, Severity, Suggestion, check_markup};

use crate::report::{ADDED, BOLD, DIM, ERROR, INFO, REMOVED, WARNING};

/// Reads one answer, trimmed; `None` at the end of the input.
pub fn read_line(input: &mut dyn BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(line.trim().to_owned()))
}

/// Asks a yes or no question; an empty answer or the end of the input gives `default`.
pub fn confirm(input: &mut dyn BufRead, output: &mut dyn Write, question: &str, default: bool) -> io::Result<bool> {
    loop {
        write!(output, "{question} {} ", if default { "[Y/n]" } else { "[y/N]" })?;
        output.flush()?;
        let Some(answer) = read_line(input)? else { return Ok(default) };
        match answer.to_lowercase().as_str() {
            "" => return Ok(default),
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => writeln!(output, "Answer y or n.")?,
        }
    }
}

/// What to do with the suggestions of a review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Write every suggestion.
    AcceptAll,
    /// Write none.
    RejectAll,
    /// Go through them one by one.
    OneByOne,
}

/// Asks once what to do with `count` suggestions. The end of the input rejects them all.
pub fn decide(input: &mut dyn BufRead, output: &mut dyn Write, count: usize) -> io::Result<Decision> {
    let what = if count == 1 { "1 suggestion".to_owned() } else { format!("{count} suggestions") };
    loop {
        write!(output, "{BOLD}{what}{BOLD:#}: accept all (a), reject all (r) or review one by one (o)? ")?;
        output.flush()?;
        let Some(answer) = read_line(input)? else { return Ok(Decision::RejectAll) };
        match answer.to_lowercase().as_str() {
            "a" | "accept" => return Ok(Decision::AcceptAll),
            "r" | "reject" => return Ok(Decision::RejectAll),
            "o" | "one" => return Ok(Decision::OneByOne),
            _ => writeln!(output, "Answer a, r or o.")?,
        }
    }
}

/// A suggestion to go through: a reviewed translation of a language.
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    /// The language.
    pub language: &'a str,
    /// The reviewed translation, with its suggestion.
    pub item: &'a ReviewItem,
}

impl Candidate<'_> {
    fn suggestion(&self, text: String) -> Suggestion {
        Suggestion {
            language: self.language.to_owned(),
            key: self.item.key.clone(),
            current: self.item.translation.clone(),
            suggested: text,
            score: self.item.score,
        }
    }
}

/// Goes through the candidates one by one: `a` accepts the suggestion, `r` rejects it, `e`
/// asks for another text, `s` skips the rest of the language, `q` stops. Returns the accepted
/// changes; the end of the input stops like `q`.
pub fn one_by_one(input: &mut dyn BufRead, output: &mut dyn Write, candidates: &[Candidate<'_>]) -> io::Result<Vec<Suggestion>> {
    let mut accepted = Vec::new();
    let mut skipped_language: Option<&str> = None;
    for (index, candidate) in candidates.iter().enumerate() {
        if skipped_language == Some(candidate.language) {
            continue;
        }
        let Some(suggested) = &candidate.item.suggestion else { continue };
        show(output, candidate, index + 1, candidates.len())?;
        loop {
            write!(output, "accept (a), reject (r), edit (e), skip {} (s) or quit (q)? ", candidate.language)?;
            output.flush()?;
            let Some(answer) = read_line(input)? else { return Ok(accepted) };
            match answer.to_lowercase().as_str() {
                "a" | "accept" => {
                    accepted.push(candidate.suggestion(suggested.clone()));
                    break;
                }
                "r" | "reject" => break,
                "e" | "edit" => {
                    write!(output, "New translation (empty to go back): ")?;
                    output.flush()?;
                    let Some(text) = read_line(input)? else { return Ok(accepted) };
                    if text.is_empty() {
                        continue;
                    }
                    for problem in check_markup(&candidate.item.source, &text) {
                        writeln!(output, "  {WARNING}warning{WARNING:#}: {}", problem.explanation)?;
                    }
                    accepted.push(candidate.suggestion(text));
                    break;
                }
                "s" | "skip" => {
                    skipped_language = Some(candidate.language);
                    break;
                }
                "q" | "quit" => return Ok(accepted),
                _ => writeln!(output, "Answer a, r, e, s or q.")?,
            }
        }
    }
    Ok(accepted)
}

/// Shows a candidate: its key, score, texts and issues.
fn show(output: &mut dyn Write, candidate: &Candidate<'_>, position: usize, total: usize) -> io::Result<()> {
    let item = candidate.item;
    writeln!(output)?;
    writeln!(
        output,
        "{DIM}{position}/{total}{DIM:#} {INFO}[{}]{INFO:#} {BOLD}{}{BOLD:#}  score {}",
        candidate.language, item.key, item.score
    )?;
    writeln!(output, "  {DIM}source     {DIM:#} {}", item.source)?;
    writeln!(output, "  {DIM}current    {DIM:#} {REMOVED}{}{REMOVED:#}", item.translation)?;
    if let Some(suggestion) = &item.suggestion {
        writeln!(output, "  {DIM}suggestion {DIM:#} {ADDED}{suggestion}{ADDED:#}")?;
    }
    for issue in &item.issues {
        let style = match issue.severity {
            Severity::Error => ERROR,
            Severity::Warning => WARNING,
            Severity::Hint => DIM,
        };
        let category = serde_json::to_value(issue.category).ok().and_then(|value| value.as_str().map(str::to_owned)).unwrap_or_default();
        writeln!(output, "  {style}• {category}{style:#}: {}", issue.explanation)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use translify_ai::review::{Category, Issue, Origin};

    use super::*;

    fn item(key: &str, suggestion: Option<&str>) -> ReviewItem {
        ReviewItem {
            key: key.into(),
            source: "Hello {name}".into(),
            translation: "Bonjour".into(),
            score: 40,
            issues: vec![Issue {
                category: Category::Placeholder,
                severity: Severity::Error,
                origin: Origin::Local,
                explanation: "The placeholder {name} is missing.".into(),
            }],
            suggestion: suggestion.map(str::to_owned),
            cached: false,
        }
    }

    fn walk(answers: &str, candidates: &[Candidate<'_>]) -> (Vec<(String, String, String)>, String) {
        let mut output = Vec::new();
        let accepted = one_by_one(&mut answers.as_bytes(), &mut output, candidates).unwrap();
        let accepted = accepted.into_iter().map(|suggestion| (suggestion.language, suggestion.key, suggestion.suggested)).collect();
        (accepted, String::from_utf8(output).unwrap())
    }

    #[test]
    fn confirms_with_a_default() {
        let mut output = Vec::new();
        assert!(confirm(&mut "\n".as_bytes(), &mut output, "Resume?", true).unwrap());
        assert!(!confirm(&mut "maybe\nno\n".as_bytes(), &mut output, "Resume?", true).unwrap());
        assert!(!confirm(&mut "".as_bytes(), &mut output, "Resume?", false).unwrap());
        assert!(String::from_utf8(output).unwrap().contains("Answer y or n."));
    }

    #[test]
    fn decides_once() {
        let mut output = Vec::new();
        assert_eq!(decide(&mut "x\nA\n".as_bytes(), &mut output, 3).unwrap(), Decision::AcceptAll);
        assert_eq!(decide(&mut "o\n".as_bytes(), &mut output, 1).unwrap(), Decision::OneByOne);
        assert_eq!(decide(&mut "".as_bytes(), &mut output, 1).unwrap(), Decision::RejectAll);
    }

    #[test]
    fn accepts_rejects_and_edits_one_by_one() {
        let items = [item("a", Some("Bonjour {name}")), item("b", Some("Hi {name}")), item("c", Some("Hey")), item("d", None)];
        let candidates: Vec<Candidate<'_>> = items.iter().map(|item| Candidate { language: "fr", item }).collect();
        let (accepted, output) = walk("a\nr\ne\n\ne\nHey\n", &candidates);
        assert_eq!(accepted, [("fr".into(), "a".into(), "Bonjour {name}".into()), ("fr".into(), "c".into(), "Hey".into())]);
        assert!(output.contains("score 40"));
        assert!(output.contains("The placeholder {name} is missing."));
        assert!(output.contains("warning"), "an edit that drops the placeholder is flagged");
        assert!(!output.contains("4/4"), "items without suggestion are not shown");
    }

    #[test]
    fn skips_a_language_and_quits() {
        let items = [item("a", Some("A")), item("b", Some("B")), item("c", Some("C"))];
        let candidates = [
            Candidate { language: "fr", item: &items[0] },
            Candidate { language: "fr", item: &items[1] },
            Candidate { language: "de", item: &items[2] },
        ];
        assert_eq!(walk("s\na\n", &candidates).0, [("de".into(), "c".into(), "C".into())]);
        assert!(walk("q\n", &candidates).0.is_empty());
        assert_eq!(walk("a\n", &candidates).0.len(), 1, "the end of the input stops");
    }
}
