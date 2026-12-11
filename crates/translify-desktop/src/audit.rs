//! The health of a project, without the interface: the audit (`translify audit`), and the
//! fixes of `add-missing`, `audit-fix` and `optimize` as plans to preview before writing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use translify_config::Config;
use translify_core::catalog::{CatalogFile, Plan};
use translify_core::detect::{self, Audit};
use translify_core::sync::{self, Fix};
use translify_core::{Entry, EntryKind, extract};

use crate::workspace::plural;

/// What the audit found, with what it needs to plan fixes.
#[derive(Debug, Clone)]
pub struct Health {
    /// The findings.
    pub audit: Audit,
    /// Source files read.
    pub source_files: usize,
    /// Source files that could not be read or parsed, with why.
    pub errors: Vec<(PathBuf, String)>,
    /// The translation calls of the code: what `add-missing` and `audit-fix` look at.
    pub calls: Vec<Entry>,
}

/// Audits the project: reads the source files and checks the catalogs against them and each
/// other. Slow on large projects: run it off the interface's thread.
pub fn run(root: &Path, config: &Config, files: &[CatalogFile]) -> Health {
    let extraction = extract::extract(root, config);
    let entries: Vec<Entry> = extraction.entries().cloned().collect();
    let audit = detect::audit(files, &entries, &config.translations.default_language, translify_ai::now_iso());
    Health {
        audit,
        source_files: extraction.files.len(),
        errors: extraction.errors().map(|(path, error)| (path.to_path_buf(), error.to_owned())).collect(),
        calls: entries.into_iter().filter(|entry| entry.kind == EntryKind::TranslationCall).collect(),
    }
}

/// A fix of the Health tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    /// `add-missing`: adds the keys used in the code to the languages that lack them.
    AddMissing,
    /// `audit-fix`: missing keys, locale gaps, unused keys and duplicate keys.
    AuditFix,
    /// `optimize`: sorts the keys of every catalog.
    Optimize,
}

impl Repair {
    /// Every fix, in the order of the tab.
    pub const ALL: [Repair; 3] = [Repair::AddMissing, Repair::AuditFix, Repair::Optimize];

    /// The button's text.
    pub fn title(self) -> &'static str {
        match self {
            Repair::AddMissing => "Add missing keys",
            Repair::AuditFix => "Fix the audit",
            Repair::Optimize => "Sort the catalogs",
        }
    }

    /// What it does, and the command that does the same.
    pub fn description(self) -> &'static str {
        match self {
            Repair::AddMissing => {
                "Adds the keys used in the code to the languages that lack them, with the default language's text (add-missing)."
            }
            Repair::AuditFix => {
                "Adds missing keys, fills the gaps between languages, removes unused keys and duplicate declarations (audit-fix)."
            }
            Repair::Optimize => "Sorts the keys of every catalog (optimize).",
        }
    }
}

/// How a file changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// It is created.
    Created,
    /// Its text changes.
    Modified,
    /// It is removed.
    Removed,
}

/// A changed line of a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Whether the line is added (else removed).
    pub added: bool,
    /// Its text.
    pub text: String,
}

/// A file a fix changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Relative to the project.
    pub path: String,
    /// How.
    pub change: Change,
    /// Lines added and removed.
    pub added: usize,
    /// Lines removed.
    pub removed: usize,
    /// The first changed lines.
    pub lines: Vec<Line>,
}

/// A fix, computed and not written yet.
#[derive(Debug, Clone)]
pub struct Preview {
    /// The fix.
    pub repair: Repair,
    /// What it writes.
    pub plan: Plan,
    /// The same, per file, for the eye.
    pub files: Vec<FileChange>,
    /// One line on what it does.
    pub summary: String,
}

/// Changed lines shown per file.
const PREVIEW_LINES: usize = 40;

/// Computes `repair` on the project, without writing anything.
pub fn preview(repair: Repair, root: &Path, config: &Config, files: &[CatalogFile], calls: &[Entry]) -> anyhow::Result<Preview> {
    let translations = &config.translations;
    let (plan, summary) = match repair {
        Repair::AddMissing => {
            let outcome = sync::add_missing(root, files, calls, translations, false)?;
            let summary =
                format!("Adds {} to {}.", plural(outcome.total_added(), "key", "keys"), plural(outcome.plan.writes.len(), "file", "files"));
            (outcome.plan, summary)
        }
        Repair::AuditFix => {
            let outcome = sync::audit_fix(root, files, calls, translations, &Fix::ALL, false)?;
            let fixed: Vec<String> = outcome
                .fixed
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(fix, count)| match fix {
                    Fix::Missing => plural(*count, "missing key", "missing keys"),
                    Fix::LocaleConsistency => plural(*count, "locale gap", "locale gaps"),
                    Fix::Unused => plural(*count, "unused key", "unused keys"),
                    Fix::DuplicateKeys => plural(*count, "duplicate declaration", "duplicate declarations"),
                })
                .collect();
            let summary = if fixed.is_empty() { "Nothing to fix.".to_owned() } else { format!("Fixes {}.", fixed.join(", ")) };
            (outcome.plan, summary)
        }
        Repair::Optimize => {
            let outcome = translify_core::optimize::optimize(files, true)?;
            let empty: usize = outcome.results.iter().map(|result| result.empty_keys_found).sum();
            let summary = format!(
                "Sorts {} of {}; {} left empty.",
                plural(outcome.plan.writes.len(), "file", "files"),
                outcome.results.len(),
                plural(empty, "value is", "values are")
            );
            (outcome.plan, summary)
        }
    };
    let relative = |path: &Path| crate::workspace::portable(path.strip_prefix(root).unwrap_or(path));
    let mut changes: Vec<FileChange> = plan
        .writes
        .iter()
        .map(|write| {
            let old = if write.created { String::new() } else { std::fs::read_to_string(&write.path).unwrap_or_default() };
            let (added, removed, lines) = diff(&old, &write.text);
            FileChange {
                path: relative(&write.path),
                change: if write.created { Change::Created } else { Change::Modified },
                added,
                removed,
                lines,
            }
        })
        .collect();
    changes.extend(plan.removals.iter().map(|path| {
        let old = std::fs::read_to_string(path).unwrap_or_default();
        let (added, removed, lines) = diff(&old, "");
        FileChange { path: relative(path), change: Change::Removed, added, removed, lines }
    }));
    Ok(Preview { repair, plan, files: changes, summary })
}

/// The lines added and removed between two texts, and the first of them: the common start and
/// end are skipped, then the lines of the middle are compared by count, which is enough
/// for the localized edits of the fixes and keeps large catalogs fast.
pub fn diff(old: &str, new: &str) -> (usize, usize, Vec<Line>) {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
    let old = &old[prefix..old.len() - suffix];
    let new = &new[prefix..new.len() - suffix];
    let mut counts: HashMap<&str, isize> = HashMap::new();
    for line in old {
        *counts.entry(line).or_default() += 1;
    }
    for line in new {
        *counts.entry(line).or_default() -= 1;
    }
    let mut lines = Vec::new();
    let (mut added, mut removed) = (0, 0);
    let mut remaining = counts;
    for line in old {
        if let Some(count) = remaining.get_mut(line)
            && *count > 0
        {
            *count -= 1;
            removed += 1;
            if lines.len() < PREVIEW_LINES {
                lines.push(Line { added: false, text: (*line).to_owned() });
            }
        }
    }
    for line in new {
        if let Some(count) = remaining.get_mut(line)
            && *count < 0
        {
            *count += 1;
            added += 1;
            if lines.len() < PREVIEW_LINES {
                lines.push(Line { added: true, text: (*line).to_owned() });
            }
        }
    }
    (added, removed, lines)
}

/// The lines around `line` (1-based) of a source file, numbered: for hardcoded text.
pub fn source_lines(path: &Path, line: u32, around: usize) -> Vec<(usize, String)> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let line = line as usize;
    text.lines()
        .enumerate()
        .map(|(index, text)| (index + 1, text.to_owned()))
        .filter(|(number, _)| number.abs_diff(line) <= around)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;
    use crate::workspace::tests::project;

    fn sample() -> tempfile::TempDir {
        project(&[
            (
                "src/page.tsx",
                "export function Page() {\n  return <h1>{t('home.title')}</h1>;\n}\nexport const B = () => <p>Hardcoded text here</p>;\n",
            ),
            ("messages/en.json", "{\n  \"unused\": \"U\",\n  \"other\": \"O\"\n}\n"),
            ("messages/fr.json", "{\n  \"other\": \"O\"\n}\n"),
        ])
    }

    #[test]
    fn audits_the_project() {
        let dir = sample();
        let workspace = Workspace::load(dir.path());
        let health = run(&workspace.root, &workspace.config, &workspace.files);
        assert_eq!(health.source_files, 1);
        let audit = &health.audit;
        assert_eq!(audit.missing_keys.iter().map(|key| key.language.as_str()).collect::<Vec<_>>(), ["en", "fr"]);
        assert_eq!(audit.unused_keys.len(), 3);
        assert_eq!(audit.locale_inconsistencies.len(), 1);
        assert_eq!(audit.hardcoded_text.len(), 1);
        assert_eq!(audit.duplicate_values.len(), 0);
        let hardcoded = &audit.hardcoded_text[0];
        let lines = source_lines(&hardcoded.file, hardcoded.line, 1);
        assert_eq!(lines.iter().map(|(number, _)| *number).collect::<Vec<_>>(), [3, 4]);
        assert!(lines[1].1.contains("Hardcoded text here"));
    }

    #[test]
    fn previews_each_fix_without_writing() {
        let dir = sample();
        let workspace = Workspace::load(dir.path());
        let health = run(&workspace.root, &workspace.config, &workspace.files);
        let before = std::fs::read_to_string(dir.path().join("messages/en.json")).unwrap();

        let add = preview(Repair::AddMissing, &workspace.root, &workspace.config, &workspace.files, &health.calls).unwrap();
        assert_eq!(add.summary, "Adds 2 keys to 2 files.");
        assert_eq!(add.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["messages/en.json", "messages/fr.json"]);
        assert_eq!(add.files[0].change, Change::Modified);
        assert!(add.files[0].lines.iter().any(|line| line.added && line.text.contains("\"home\"")));

        let fix = preview(Repair::AuditFix, &workspace.root, &workspace.config, &workspace.files, &health.calls).unwrap();
        assert_eq!(fix.summary, "Fixes 2 missing keys, 3 unused keys.");
        let sort = preview(Repair::Optimize, &workspace.root, &workspace.config, &workspace.files, &health.calls).unwrap();
        assert_eq!(sort.files.iter().map(|file| file.path.as_str()).collect::<Vec<_>>(), ["messages/en.json"]);
        assert_eq!(std::fs::read_to_string(dir.path().join("messages/en.json")).unwrap(), before);

        add.plan.apply().unwrap();
        assert!(std::fs::read_to_string(dir.path().join("messages/fr.json")).unwrap().contains("home"));
    }

    #[test]
    fn diffs_changed_lines() {
        let (added, removed, lines) = diff("a\nb\nc\nd\n", "a\nx\nc\nd\ny\n");
        assert_eq!((added, removed), (2, 1));
        assert_eq!(
            lines,
            [Line { added: false, text: "b".into() }, Line { added: true, text: "x".into() }, Line { added: true, text: "y".into() }]
        );
        assert_eq!(diff("same\n", "same\n"), (0, 0, Vec::new()));
        assert_eq!(diff("", "{}\n").0, 1);
    }
}
