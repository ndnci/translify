//! The read-only checks: `check-missing`, `check-unused`, `check-duplicates`,
//! `check-consistency`, `check-hardcoded`, and `audit`, which runs them all. Each exits with 1
//! when it finds a problem, so that CI fails, and writes its findings to `--output` with the
//! field names of Translify 1 reports.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstream::println;
use indexmap::IndexMap;
use serde_json::json;
use translify_core::detect::{self, Audit};
use translify_core::{Entry, EntryKind};

use crate::project::{self, Project};
use crate::report::{self, BOLD, DIM, ERROR, INFO, SUCCESS, WARNING};

/// The options every check takes.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct CheckArgs {
    /// Also write the findings to FILE: JSON when it ends in .json, plain text otherwise.
    #[arg(long, value_name = "FILE")]
    pub output: Option<PathBuf>,
}

/// Items listed per section of `audit` unless `--verbose`.
const AUDIT_LIMIT: usize = 20;

/// `check-missing`: keys used in the code and missing from a language.
pub fn missing(start: &Path, config: Option<&Path>, args: &CheckArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let entries = translation_calls(&project);
    let files = project.catalogs()?;
    let missing = detect::missing_keys(&files, &entries);
    output(args, json!({ "missingKeys": missing }))?;
    if missing.is_empty() {
        report::success("No missing translation keys found");
        return Ok(ExitCode::SUCCESS);
    }
    report::failure(format!("Found {}", report::plural(missing.len(), "missing key", "missing keys")));
    let mut by_language: IndexMap<&str, Vec<&detect::MissingKey>> = IndexMap::new();
    for key in &missing {
        by_language.entry(key.language.as_str()).or_default().push(key);
    }
    for (language, keys) in by_language {
        println!("\n  {INFO}[{language}]{INFO:#} {DIM}{}{DIM:#}", project.relative(&keys[0].file));
        let width = keys.iter().map(|key| report::width(&key.key)).max().unwrap_or(0);
        for key in keys {
            println!(
                "    {ERROR}✖{ERROR:#} {}  {DIM}{}:{}{DIM:#}",
                report::pad(&key.key, width),
                project.relative(&key.source_file),
                key.source_line
            );
        }
    }
    println!();
    report::info("Run `translify add-missing` to add the missing keys.");
    Ok(ExitCode::FAILURE)
}

/// `check-unused`: keys defined in a catalog and used nowhere in the code.
pub fn unused(start: &Path, config: Option<&Path>, args: &CheckArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let entries = translation_calls(&project);
    let files = project.catalogs()?;
    let unused = detect::unused_keys(&files, &entries);
    output(args, json!({ "unusedKeys": unused }))?;
    if unused.is_empty() {
        report::success("No unused translation keys found");
        return Ok(ExitCode::SUCCESS);
    }
    report::failure(format!("Found {}", report::plural(unused.len(), "unused key", "unused keys")));
    let mut by_file: IndexMap<&Path, Vec<&detect::UnusedKey>> = IndexMap::new();
    for key in &unused {
        by_file.entry(key.file.as_path()).or_default().push(key);
    }
    for (file, keys) in by_file {
        println!("\n  {DIM}{}{DIM:#} {INFO}[{}]{INFO:#}", project.relative(file), keys[0].language);
        let width = keys.iter().map(|key| report::width(&key.key)).max().unwrap_or(0);
        for key in keys {
            println!("    {WARNING}⚠{WARNING:#} {}  {DIM}{}{DIM:#}", report::pad(&key.key, width), report::excerpt(&key.value, 60));
        }
    }
    println!();
    report::info("Review them, then remove the stale keys (`translify audit-fix --include unused` removes them all).");
    Ok(ExitCode::FAILURE)
}

/// `check-duplicates`: values shared by several keys, and keys declared twice in one file.
pub fn duplicates(start: &Path, config: Option<&Path>, args: &CheckArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    let duplicate_values = detect::duplicate_values(&files);
    let duplicate_keys = detect::duplicate_keys(&files);
    output(args, json!({ "duplicateValues": duplicate_values, "duplicateKeys": duplicate_keys }))?;
    if duplicate_values.is_empty() && duplicate_keys.is_empty() {
        report::success("No duplicate translation values or keys found");
        return Ok(ExitCode::SUCCESS);
    }
    if !duplicate_keys.is_empty() {
        report::failure(format!(
            "Found {} (a JSON parser keeps only the last declaration)",
            report::plural(duplicate_keys.len(), "duplicate key", "duplicate keys")
        ));
        report::heading("Duplicate keys");
        print_duplicate_keys(&project, &duplicate_keys, usize::MAX);
    }
    if !duplicate_values.is_empty() {
        report::failure(format!("Found {}", report::plural(duplicate_values.len(), "duplicate value", "duplicate values")));
        report::heading("Duplicate values");
        print_duplicate_values(&duplicate_values, usize::MAX, usize::MAX);
    }
    Ok(ExitCode::FAILURE)
}

/// `check-consistency`: keys some languages have and others lack.
pub fn consistency(start: &Path, config: Option<&Path>, args: &CheckArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    let inconsistencies = detect::locale_inconsistencies(&files, &project.config.translations.default_language);
    output(args, json!({ "localeInconsistencies": inconsistencies }))?;
    if inconsistencies.is_empty() {
        report::success("Every key is in every language");
        return Ok(ExitCode::SUCCESS);
    }
    report::failure(format!("Found {}", report::plural(inconsistencies.len(), "inconsistent key", "inconsistent keys")));
    println!();
    let rows: Vec<Vec<String>> =
        inconsistencies.iter().map(|item| vec![item.key.clone(), item.present_in.join(", "), item.missing_in.join(", ")]).collect();
    report::table(&["Key", "Present in", "Missing in"], &rows, |column, _| if column == 2 { WARNING } else { anstyle::Style::new() });
    println!();
    report::info("Run `translify audit-fix --include locale-consistency` to fill in the missing keys.");
    Ok(ExitCode::FAILURE)
}

/// `check-hardcoded`: text shown to users and not translated.
pub fn hardcoded(start: &Path, config: Option<&Path>, args: &CheckArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let extraction = project.extract();
    let hardcoded: Vec<&Entry> = extraction.hardcoded().collect();
    output(args, json!({ "hardcodedText": hardcoded }))?;
    if hardcoded.is_empty() {
        report::success("No hardcoded user-facing text found");
        return Ok(ExitCode::SUCCESS);
    }
    report::failure(format!("Found {}", report::plural(hardcoded.len(), "hardcoded text", "hardcoded texts")));
    report::heading("Hardcoded text");
    print_hardcoded(&project, &hardcoded, usize::MAX);
    println!();
    report::info("Run `translify hardcoded-fix` to replace them with translation calls.");
    Ok(ExitCode::FAILURE)
}

/// `audit`: every check in one pass.
pub fn audit(start: &Path, config: Option<&Path>, args: &CheckArgs, verbose: bool) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let extraction = project.extract();
    let entries: Vec<Entry> = extraction.entries().cloned().collect();
    let files = project.catalogs()?;
    let timestamp = translify_ai::now_iso();
    let audit = detect::audit(&files, &entries, &project.config.translations.default_language, timestamp.clone());
    output(args, serde_json::to_value(&audit)?)?;
    let limit = if verbose { usize::MAX } else { AUDIT_LIMIT };

    println!("{BOLD}Translify audit{BOLD:#} {DIM}{timestamp}{DIM:#}");
    report::heading("Overview");
    report::field("Source files", extraction.files.len());
    report::field("Catalogs", audit.total_files);
    report::field("Keys used", audit.total_keys);

    report::heading("Checks");
    let checks = [
        ("Missing keys", audit.missing_keys.len()),
        ("Unused keys", audit.unused_keys.len()),
        ("Duplicate values", audit.duplicate_values.len()),
        ("Duplicate keys", audit.duplicate_keys.len()),
        ("Locale inconsistencies", audit.locale_inconsistencies.len()),
        ("Hardcoded text", audit.hardcoded_text.len()),
    ];
    let rows: Vec<Vec<String>> = checks.iter().map(|(label, count)| vec![(*label).to_owned(), count.to_string()]).collect();
    report::table(&["Check", "Issues"], &rows, |column, cell| match (column, cell.trim()) {
        (1, "0") => SUCCESS,
        (1, _) => ERROR,
        _ => anstyle::Style::new(),
    });
    print_audit_details(&project, &audit, limit);

    println!();
    let issues = audit.issue_count();
    if issues == 0 {
        report::success("Audit passed: every check is clean");
        Ok(ExitCode::SUCCESS)
    } else {
        report::failure(format!("Audit found {}", report::plural(issues, "issue", "issues")));
        if !verbose && checks.iter().any(|(_, count)| *count > AUDIT_LIMIT) {
            report::info("Add --verbose to list every issue, or --output report.json to save them.");
        }
        Ok(ExitCode::FAILURE)
    }
}

fn print_audit_details(project: &Project, audit: &Audit, limit: usize) {
    if !audit.missing_keys.is_empty() {
        report::heading("Missing keys");
        for key in audit.missing_keys.iter().take(limit) {
            println!(
                "  {ERROR}✖{ERROR:#} {INFO}[{}]{INFO:#} {}  {DIM}{}:{}{DIM:#}",
                key.language,
                key.key,
                project.relative(&key.source_file),
                key.source_line
            );
        }
        report::more(audit.missing_keys.len(), limit, "  ", "");
    }
    if !audit.unused_keys.is_empty() {
        report::heading("Unused keys");
        for key in audit.unused_keys.iter().take(limit) {
            println!("  {WARNING}⚠{WARNING:#} {INFO}[{}]{INFO:#} {}  {DIM}{}{DIM:#}", key.language, key.key, project.relative(&key.file));
        }
        report::more(audit.unused_keys.len(), limit, "  ", "");
    }
    if !audit.duplicate_keys.is_empty() {
        report::heading("Duplicate keys");
        print_duplicate_keys(project, &audit.duplicate_keys, limit);
    }
    if !audit.duplicate_values.is_empty() {
        report::heading("Duplicate values");
        print_duplicate_values(&audit.duplicate_values, limit, if limit == usize::MAX { limit } else { 8 });
    }
    if !audit.locale_inconsistencies.is_empty() {
        report::heading("Locale inconsistencies");
        for item in audit.locale_inconsistencies.iter().take(limit) {
            println!("  {WARNING}⚠{WARNING:#} {}  {DIM}missing in {}{DIM:#}", item.key, item.missing_in.join(", "));
        }
        report::more(audit.locale_inconsistencies.len(), limit, "  ", "");
    }
    if !audit.hardcoded_text.is_empty() {
        report::heading("Hardcoded text");
        let entries: Vec<&Entry> = audit.hardcoded_text.iter().collect();
        print_hardcoded(project, &entries, limit);
    }
}

fn print_duplicate_keys(project: &Project, duplicates: &[detect::DuplicateKey], limit: usize) {
    for duplicate in duplicates.iter().take(limit) {
        let lines: Vec<String> =
            duplicate.occurrences.iter().map(|position| format!("{}:{}", position.line, position.column + 1)).collect();
        println!("  {ERROR}✖{ERROR:#} {}  {DIM}{} at {}{DIM:#}", duplicate.key, project.relative(&duplicate.file), lines.join(", "));
    }
    report::more(duplicates.len(), limit, "  ", "");
}

fn print_duplicate_values(duplicates: &[detect::DuplicateValue], limit: usize, keys_limit: usize) {
    for duplicate in duplicates.iter().take(limit) {
        println!("  {WARNING}⚠{WARNING:#} {INFO}[{}]{INFO:#} {}", duplicate.language, report::excerpt(&duplicate.value, 60));
        for key in duplicate.keys.iter().take(keys_limit) {
            println!("    {DIM}·{DIM:#} {key}");
        }
        report::more(duplicate.keys.len(), keys_limit, "    ", " keys");
    }
    report::more(duplicates.len(), limit, "  ", "");
}

fn print_hardcoded(project: &Project, entries: &[&Entry], limit: usize) {
    for entry in entries.iter().take(limit) {
        println!(
            "  {WARNING}⚠{WARNING:#} {}  {DIM}{}:{}:{}{DIM:#}",
            report::excerpt(&entry.key, 80),
            project.relative(&entry.file),
            entry.line,
            entry.column + 1
        );
    }
    report::more(entries.len(), limit, "  ", "");
}

/// The translation calls of the project's source files.
fn translation_calls(project: &Project) -> Vec<Entry> {
    project.extract().entries().filter(|entry| entry.kind == EntryKind::TranslationCall).cloned().collect()
}

fn output(args: &CheckArgs, data: serde_json::Value) -> anyhow::Result<()> {
    match &args.output {
        Some(path) => report::write_output(path, &data),
        None => Ok(()),
    }
}
