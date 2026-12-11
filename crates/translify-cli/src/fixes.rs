//! The commands that write catalogs and source files: `add-missing`, `add-languages`,
//! `split-translations`, `audit-fix`, `hardcoded-fix` and `optimize`. Each computes every
//! change first, then writes it, or with `--dry-run` only shows it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstream::println;
use anyhow::Context;
use indexmap::IndexMap;
use translify_config::GroupMatch;
use translify_core::catalog::{self, FileWrite, Plan, Style};
use translify_core::rewrite::{self, FixOptions, HardcodedFixer};
use translify_core::split::{self, SplitOptions};
use translify_core::sync::{self, Conflict, Fix};
use translify_core::{Entry, EntryKind};

use crate::project::{self, Project};
use crate::report::{self, ADDED, DIM, INFO, SUCCESS, WARNING};

/// Files listed by `split-translations` and keys by `hardcoded-fix` unless `--verbose`.
const LIST_LIMIT: usize = 30;

/// Options of `add-missing`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct AddMissingArgs {
    /// Add the keys with empty values instead of copies of the default language's text.
    #[arg(long)]
    pub empty: bool,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

/// `add-missing`: adds the keys used in the code to every language that lacks them.
pub fn add_missing(start: &Path, config: Option<&Path>, args: &AddMissingArgs, verbose: bool) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    if files.is_empty() {
        anyhow::bail!("no catalog found: check translations.files ({})", project.config.translations.files.join(", "));
    }
    let entries: Vec<Entry> = project.extract().translation_calls().cloned().collect();
    let outcome = sync::add_missing(&project.root, &files, &entries, &project.config.translations, args.empty)?;
    let total = outcome.total_added();
    let files_count = report::plural(outcome.results.len(), "file", "files");
    let keys = report::plural(total, "key", "keys");
    if args.dry_run {
        report::info(format!("[dry-run] Would add {keys} across {files_count}"));
    } else {
        outcome.plan.apply()?;
        report::success(format!("Added {keys} across {files_count}"));
    }
    report::heading("Results");
    let width = outcome.results.iter().map(|result| report::width(&result.language)).max().unwrap_or(0).max(8);
    let file_width = outcome.results.iter().map(|result| report::width(&project.relative(&result.file))).max().unwrap_or(0);
    for result in &outcome.results {
        let language = report::pad(&result.language, width);
        let file = report::pad(&project.relative(&result.file), file_width);
        if result.added.is_empty() {
            println!("  {INFO}{language}{INFO:#} {file}  {DIM}up to date{DIM:#}");
        } else {
            let created =
                if outcome.plan.writes.iter().any(|write| write.created && write.path == result.file) { " (new file)" } else { "" };
            println!("  {INFO}{language}{INFO:#} {file}  {SUCCESS}+{} added{SUCCESS:#}{created}", result.added.len());
            if verbose {
                for key in &result.added {
                    println!("    {ADDED}+{ADDED:#} {key}");
                }
            }
        }
    }
    conflicts(&project, &outcome.conflicts);
    Ok(ExitCode::SUCCESS)
}

/// Options of `add-languages`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct AddLanguagesArgs {
    /// The languages to add, as BCP 47 tags: fr, de, pt-BR.
    #[arg(required = true, value_name = "LANGUAGE")]
    pub languages: Vec<String>,
    /// Create the files with empty values instead of copies of the default language's text.
    #[arg(long)]
    pub empty: bool,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

/// `add-languages`: creates the catalogs of new languages from the default language's.
pub fn add_languages(start: &Path, config: Option<&Path>, args: &AddLanguagesArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    let outcome = sync::add_languages(&project.root, &files, &project.config.translations.default_language, &args.languages, args.empty)?;
    let created = report::plural(outcome.created.len(), "file", "files");
    let skipped = outcome.skipped.len();
    if args.dry_run {
        report::info(format!("[dry-run] Would create {created} ({skipped} already exist)"));
    } else {
        outcome.plan.apply()?;
        report::success(format!("Created {created} ({skipped} already existed)"));
    }
    report::heading("Language files");
    for path in &outcome.created {
        report::file_change('+', path, &project.root);
    }
    for path in &outcome.skipped {
        println!("  {DIM}= {} exists{DIM:#}", project.relative(path));
    }
    let routing = &project.config.routing.locales;
    let not_routed: Vec<&str> = args
        .languages
        .iter()
        .map(String::as_str)
        .filter(|language| !routing.is_empty() && !routing.iter().any(|known| known == language))
        .collect();
    if !not_routed.is_empty() {
        println!();
        report::info(format!("Add {} to routing.locales in {} to serve them.", not_routed.join(", "), translify_config::FILE));
    }
    Ok(ExitCode::SUCCESS)
}

/// What custom split groups look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum GroupMatchArg {
    /// The dot-keys.
    Keys,
    /// The values of the default language.
    Values,
    /// Both.
    Both,
}

impl From<GroupMatchArg> for GroupMatch {
    fn from(value: GroupMatchArg) -> Self {
        match value {
            GroupMatchArg::Keys => Self::Keys,
            GroupMatchArg::Values => Self::Values,
            GroupMatchArg::Both => Self::Both,
        }
    }
}

/// Options of `split-translations`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct SplitArgs {
    /// Dot-key depth of the default grouping (default: translations.split.depth, 1).
    #[arg(long, value_name = "N")]
    pub depth: Option<u32>,
    /// More custom groups, after those of translations.split.groups: "tools=tool|foo,auth=auth".
    #[arg(long, value_name = "GROUPS")]
    pub groups: Option<String>,
    /// What custom groups look at (default: translations.split.group_match).
    #[arg(long, value_enum, value_name = "MODE")]
    pub group_match: Option<GroupMatchArg>,
    /// A group file's path, with {language} and {group} (default: translations.split.output_pattern,
    /// else a directory named after the language next to each catalog).
    #[arg(long, value_name = "PATTERN")]
    pub output_pattern: Option<String>,
    /// Keep the catalogs that were split instead of removing them.
    #[arg(long)]
    pub keep_source: bool,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

/// `split-translations`: distributes each language's keys between group files.
pub fn split_translations(start: &Path, config: Option<&Path>, args: &SplitArgs, verbose: bool) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    let mut options = SplitOptions::from_config(&project.config.translations.split);
    if let Some(depth) = args.depth {
        options.depth = depth;
    }
    if let Some(groups) = &args.groups {
        options.groups.extend(split::parse_groups(groups));
    }
    if let Some(group_match) = args.group_match {
        options.group_match = group_match.into();
    }
    if let Some(pattern) = &args.output_pattern {
        options.output_pattern = Some(pattern.clone());
    }
    options.keep_source = args.keep_source;
    let outcome = split::split(&project.root, &files, &project.config.translations.default_language, &options)?;
    let written = report::plural(outcome.written.len(), "file", "files");
    let removed = report::plural(outcome.removed.len(), "catalog", "catalogs");
    if args.dry_run {
        report::info(format!("[dry-run] Would write {written} and remove {removed}"));
    } else {
        outcome.plan.apply()?;
        report::success(format!("Wrote {written} and removed {removed}"));
    }
    report::heading("Split results");
    let limit = if verbose { usize::MAX } else { LIST_LIMIT };
    for write in outcome.plan.writes.iter().take(limit) {
        report::file_change(if write.created { '+' } else { '~' }, &write.path, &project.root);
    }
    report::more(outcome.plan.writes.len(), limit, "  ", " written files");
    for path in outcome.unchanged.iter().take(limit) {
        println!("  {DIM}= {} unchanged{DIM:#}", project.relative(path));
    }
    report::more(outcome.unchanged.len(), limit, "  ", " unchanged files");
    for path in outcome.removed.iter().take(limit) {
        report::file_change('-', path, &project.root);
    }
    report::more(outcome.removed.len(), limit, "  ", " removed files");
    Ok(ExitCode::SUCCESS)
}

/// Options of `audit-fix`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct AuditFixArgs {
    /// Comma-separated fixes to apply (default: all): missing, unused, duplicate-keys, locale-consistency.
    #[arg(long, value_name = "FIXES")]
    pub include: Option<String>,
    /// Comma-separated fixes to skip.
    #[arg(long, value_name = "FIXES")]
    pub exclude: Option<String>,
    /// Add missing keys with empty values instead of copies of the default language's text.
    #[arg(long)]
    pub empty: bool,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

/// `audit-fix`: fixes what needs no judgment: missing keys, locale gaps, unused keys, duplicate
/// keys.
pub fn audit_fix(start: &Path, config: Option<&Path>, args: &AuditFixArgs) -> anyhow::Result<ExitCode> {
    let fixes = sync::select_fixes(args.include.as_deref(), args.exclude.as_deref())?;
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    let entries: Vec<Entry> = project.extract().translation_calls().cloned().collect();
    let outcome = sync::audit_fix(&project.root, &files, &entries, &project.config.translations, &fixes, args.empty)?;
    let summary: Vec<String> = outcome
        .fixed
        .iter()
        .map(|(fix, count)| match fix {
            Fix::Missing => report::plural(*count, "missing key", "missing keys"),
            Fix::LocaleConsistency => report::plural(*count, "locale gap", "locale gaps"),
            Fix::Unused => report::plural(*count, "unused key", "unused keys"),
            Fix::DuplicateKeys => report::plural(*count, "duplicate key declaration", "duplicate key declarations"),
        })
        .collect();
    if args.dry_run {
        report::info(format!("[dry-run] Would fix {}", summary.join(", ")));
    } else {
        outcome.plan.apply()?;
        report::success(format!("Fixed {}", summary.join(", ")));
    }
    report::heading("Fix summary");
    for item in &summary {
        println!("  {SUCCESS}✔{SUCCESS:#} {item}");
    }
    files_changed(&project, &outcome.plan);
    conflicts(&project, &outcome.conflicts);
    if outcome.found > 0 {
        println!();
        report::info("Run `translify audit` to review what needs a decision, such as duplicate values or hardcoded text.");
    }
    Ok(ExitCode::SUCCESS)
}

/// Options of `hardcoded-fix`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct HardcodedFixArgs {
    /// The function to call in files without a translator variable (default: the first of
    /// extraction.translation_functions).
    #[arg(long, value_name = "NAME")]
    pub function: Option<String>,
    /// The context (first key segment) of every new key, instead of the file's.
    #[arg(long, value_name = "NAME")]
    pub context: Option<String>,
    /// Add empty values to the other languages instead of the text itself.
    #[arg(long)]
    pub empty: bool,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

/// `hardcoded-fix`: replaces hardcoded text with translation calls and adds the new keys to the
/// catalogs.
pub fn hardcoded_fix(start: &Path, config: Option<&Path>, args: &HardcodedFixArgs, verbose: bool) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs_with_default()?;
    let default_language = project.config.translations.default_language.as_str();
    let extraction = project.extract();
    let existing = catalog::language_flat(&files, default_language);
    let options = FixOptions { function: args.function.clone(), context: args.context.clone() };
    let mut fixer = HardcodedFixer::new(&project.root, &project.config, options, existing);

    let by_language = catalog::by_language(&files);
    let mut sources: Vec<(PathBuf, String, Vec<String>)> = Vec::new();
    let mut additions: IndexMap<PathBuf, (Style, Vec<(String, String)>)> = IndexMap::new();
    let mut reused = 0;
    for file in &extraction.files {
        if !file.entries.iter().any(|entry| entry.kind == EntryKind::HardcodedText) {
            continue;
        }
        let text = fs::read_to_string(&file.path).with_context(|| format!("cannot read {}", file.path.display()))?;
        let fix = fixer.fix_file(&file.path, &text, &file.entries);
        if fix.replacements.is_empty() {
            continue;
        }
        reused += fix.replacements.iter().filter(|replacement| replacement.reused).count();
        for new_key in &fix.added {
            for (language, language_files) in &by_language {
                let paths: Vec<&Path> = language_files.iter().map(|file| file.path.as_path()).collect();
                let has_group =
                    |path: &Path, group: &str| language_files.iter().any(|file| file.path == path && file.data.contains_key(group));
                let Some(target) = rewrite::target_file(&new_key.key, language, &paths, has_group, &project.root, &project.config) else {
                    continue;
                };
                let value = if args.empty && *language != default_language { String::new() } else { new_key.value.clone() };
                let style = language_files[0].style();
                additions.entry(catalog::normalize(&target)).or_insert_with(|| (style, Vec::new())).1.push((new_key.key.clone(), value));
            }
        }
        let keys = fix.replacements.iter().map(|replacement| replacement.key.clone()).collect();
        sources.push((file.path.clone(), fix.text, keys));
    }

    let mut plan = Plan::default();
    let mut added = 0;
    let mut conflicting = Vec::new();
    for (path, (style, list)) in &additions {
        let loaded = files.iter().find(|file| catalog::normalize(&file.path) == *path);
        let (text, created) = match loaded {
            Some(file) => (file.text.clone(), false),
            None => match fs::read_to_string(path) {
                Ok(text) => (text, false),
                Err(_) => (if style.final_newline { format!("{{}}{}", style.eol) } else { "{}".to_owned() }, true),
            },
        };
        let outcome = catalog::add_keys(&text, style, list).map_err(|source| catalog::Error::InvalidJson { path: path.clone(), source })?;
        added += outcome.added.len();
        conflicting.extend(outcome.conflicts.into_iter().map(|key| Conflict { file: path.clone(), key }));
        if outcome.text != text {
            plan.writes.push(FileWrite { path: path.clone(), text: outcome.text, created });
        }
    }
    let replacements: usize = sources.iter().map(|(_, _, keys)| keys.len()).sum();
    let occurrences = report::plural(replacements, "hardcoded text", "hardcoded texts");
    if args.dry_run {
        report::info(format!("[dry-run] Would replace {occurrences}"));
    } else {
        for (path, text, _) in &sources {
            fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))?;
        }
        plan.apply()?;
        report::success(format!("Replaced {occurrences}"));
    }

    report::heading("Hardcoded fix summary");
    report::field("Source files", sources.len());
    report::field("Translations added", added);
    report::field("Translations reused", reused);
    let limit = if verbose { usize::MAX } else { 5 };
    for (path, _, keys) in sources.iter().take(if verbose { usize::MAX } else { LIST_LIMIT }) {
        println!("  {} {SUCCESS}+{}{SUCCESS:#}", project.relative(path), keys.len());
        for key in keys.iter().take(limit) {
            println!("    {DIM}·{DIM:#} {key}");
        }
        report::more(keys.len(), limit, "    ", "");
    }
    report::more(sources.len(), if verbose { usize::MAX } else { LIST_LIMIT }, "  ", " files");
    files_changed(&project, &plan);
    conflicts(&project, &conflicting);
    Ok(ExitCode::SUCCESS)
}

/// Options of `optimize`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct OptimizeArgs {
    /// Do not sort the keys; only count the empty values.
    #[arg(long)]
    pub no_sort: bool,
    /// Show what would change without writing anything.
    #[arg(long)]
    pub dry_run: bool,
}

/// `optimize`: sorts the keys of every catalog and counts the empty values.
pub fn optimize(start: &Path, config: Option<&Path>, args: &OptimizeArgs, verbose: bool) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let files = project.catalogs()?;
    let outcome = translify_core::optimize::optimize(&files, !args.no_sort)?;
    let sorted = report::plural(outcome.plan.writes.len(), "file", "files");
    if args.no_sort {
        report::success(format!("Checked {}", report::plural(outcome.results.len(), "file", "files")));
    } else if args.dry_run {
        report::info(format!("[dry-run] Would sort {sorted} of {}", outcome.results.len()));
    } else {
        outcome.plan.apply()?;
        report::success(format!("Sorted {sorted} of {}", outcome.results.len()));
    }
    report::heading("Optimize results");
    let width = outcome.results.iter().map(|result| report::width(&result.language)).max().unwrap_or(0).max(8);
    let changed: HashMap<&Path, ()> = outcome.plan.writes.iter().map(|write| (write.path.as_path(), ())).collect();
    let file_width = outcome.results.iter().map(|result| report::width(&project.relative(&result.file))).max().unwrap_or(0);
    for result in &outcome.results {
        let sorted = if changed.contains_key(result.file.as_path()) { "  sorted" } else { "" };
        let empty =
            if result.empty_keys_found > 0 { format!("  {WARNING}{} empty{WARNING:#}", result.empty_keys_found) } else { String::new() };
        println!(
            "  {INFO}{}{INFO:#} {}  {DIM}{}{sorted}{DIM:#}{empty}",
            report::pad(&result.language, width),
            report::pad(&project.relative(&result.file), file_width),
            report::plural(result.sorted_keys, "key", "keys")
        );
        if verbose {
            for key in &result.empty_keys {
                println!("    {WARNING}·{WARNING:#} {key}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Lists the files a plan writes and removes.
fn files_changed(project: &Project, plan: &Plan) {
    if plan.is_empty() {
        return;
    }
    report::heading("Files");
    for write in &plan.writes {
        report::file_change(if write.created { '+' } else { '~' }, &write.path, &project.root);
    }
    for path in &plan.removals {
        report::file_change('-', path, &project.root);
    }
}

/// Warns about keys left out because adding them would overwrite something.
fn conflicts(project: &Project, conflicts: &[Conflict]) {
    for conflict in conflicts {
        report::warning(format!(
            "{}: {} was not added: it, or one of its parents, already holds another value",
            project.relative(&conflict.file),
            conflict.key
        ));
    }
}
