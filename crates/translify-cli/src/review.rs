//! `review`: has the AI model score the existing translations, then writes the suggestions the
//! user accepts. In a terminal the user accepts them all, rejects them all, or goes through them
//! one by one; `--yes` accepts them all; elsewhere, such as CI, only the report is shown and the
//! command fails when a translation scores below the threshold.

use std::collections::BTreeSet;
use std::io::{self, BufRead, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstream::{eprint, eprintln, println};
use anyhow::bail;
use indexmap::IndexMap;
use translify_ai::review::{self, DEFAULT_MIN_SCORE, ReviewCache, ReviewOptions, ReviewProgress, ReviewReport, Suggestion};
use translify_ai::{Chat, Error as AiError, HttpChat};
use translify_core::catalog::{self, CatalogFile, FileWrite, Plan};

use crate::project::{self, Project};
use crate::prompt::{self, Candidate, Decision};
use crate::report::{self, DIM, ERROR, INFO, SUCCESS, WARNING};

/// Low scores listed per language unless `--verbose`.
const LIST_LIMIT: usize = 20;

/// Options of `review`.
#[derive(Debug, Clone, clap::Args)]
pub struct ReviewArgs {
    /// The languages to review, comma-separated or repeated (default: every language but the
    /// default one).
    #[arg(long = "lang", value_delimiter = ',', value_name = "LANGUAGES")]
    pub languages: Vec<String>,
    /// Glob patterns of the keys to review: `auth.*`, `home` (a key and the keys under it).
    #[arg(long, num_args = 1.., value_name = "GLOB")]
    pub keys: Vec<String>,
    /// Translations scoring below this get a suggestion (0 to 100).
    #[arg(long, value_name = "SCORE", default_value_t = DEFAULT_MIN_SCORE, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub min_score: u8,
    /// The reviewing model (default: ai.model).
    #[arg(long, value_name = "MODEL")]
    pub model: Option<String>,
    /// Keys per request (default: 60).
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub batch_size: Option<u32>,
    /// Accept every suggestion without asking.
    #[arg(short, long)]
    pub yes: bool,
    /// Also write the report to FILE: JSON when it ends in .json, plain text otherwise.
    #[arg(long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    /// Neither reuse nor save the verdicts of .translify/review.json.
    #[arg(long)]
    pub no_cache: bool,
    /// Review and report without writing the accepted suggestions.
    #[arg(long)]
    pub dry_run: bool,
}

impl Default for ReviewArgs {
    fn default() -> Self {
        Self {
            languages: Vec::new(),
            keys: Vec::new(),
            min_score: DEFAULT_MIN_SCORE,
            model: None,
            batch_size: None,
            yes: false,
            output: None,
            no_cache: false,
            dry_run: false,
        }
    }
}

/// `review` on the project of `start`, with the configured provider.
pub fn review(start: &Path, config: Option<&Path>, args: &ReviewArgs, verbose: bool) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let chat = HttpChat::from_config(&project.root, &project.config.ai)?;
    let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
    let mut stdin = io::stdin().lock();
    let input: Option<&mut dyn BufRead> = if interactive { Some(&mut stdin) } else { None };
    run(&project, args, &chat, input, verbose)
}

/// Reviews the project's translations with `chat`. `input` holds the user's answers in an
/// interactive terminal; without it, suggestions are only accepted with `--yes`.
pub fn run(
    project: &Project,
    args: &ReviewArgs,
    chat: &dyn Chat,
    input: Option<&mut dyn BufRead>,
    verbose: bool,
) -> anyhow::Result<ExitCode> {
    let files = project.catalogs_with_default()?;
    let default_language = project.config.translations.default_language.as_str();
    let source = catalog::language_flat(&files, default_language);
    let targets: IndexMap<String, IndexMap<String, String>> = catalog::by_language(&files)
        .into_iter()
        .filter(|(language, _)| *language != default_language)
        .map(|(language, language_files)| (language.to_owned(), catalog::flatten(&catalog::merge(&language_files))))
        .collect();
    for language in &args.languages {
        if language == default_language {
            bail!("\"{language}\" is the default language, the source the others are reviewed against");
        }
        if !targets.contains_key(language) {
            bail!("no catalog of \"{language}\": the languages are {}", targets.keys().cloned().collect::<Vec<_>>().join(", "));
        }
    }
    if targets.is_empty() {
        report::info(format!("No language to review besides {default_language}: add one with `translify add-languages`."));
        return Ok(ExitCode::SUCCESS);
    }

    if let Some(message) = conflicts_message(&files) {
        report::warning(message);
    }

    let mut options = ReviewOptions::from_config(&project.config.ai, default_language);
    options.languages.clone_from(&args.languages);
    options.keys.clone_from(&args.keys);
    options.min_score = args.min_score;
    if let Some(model) = &args.model {
        options.model.clone_from(model);
    }
    if let Some(batch_size) = args.batch_size {
        options.batch_size = batch_size as usize;
    }

    let mut cache = if args.no_cache { ReviewCache::default() } else { ReviewCache::load(&project.root) };
    let mut progress = ProgressLine::new(io::stderr().is_terminal());
    let result = review::review(chat, &options, &source, &targets, &mut cache, &mut |event| progress.show(event));
    progress.finish();
    // The verdicts already paid for are kept, even when the review stopped half-way.
    if !args.no_cache
        && let Err(error) = cache.save()
    {
        report::warning(format!("the review cache was not saved: {error}"));
    }
    let report = match result {
        Ok(report) => report,
        Err(error @ AiError::Pattern { .. }) => return Err(error.into()),
        Err(error) => {
            report::error(error);
            return Ok(ExitCode::FAILURE);
        }
    };
    if let Some(path) = &args.output {
        report::write_output(path, &serde_json::to_value(&report)?)?;
    }
    summary(&report, verbose);

    let below: usize = report.languages.iter().map(|language| language.items.len()).sum();
    let candidates: Vec<Candidate<'_>> = report
        .languages
        .iter()
        .flat_map(|language| {
            language.items.iter().filter(|item| item.suggestion.is_some()).map(|item| Candidate { language: &language.language, item })
        })
        .collect();
    let interactive = input.is_some();
    let accepted: Vec<Suggestion> = if candidates.is_empty() {
        Vec::new()
    } else if args.yes {
        report.suggestions()
    } else if let Some(input) = input {
        println!();
        let mut output = anstream::stderr();
        match prompt::decide(input, &mut output, candidates.len())? {
            Decision::AcceptAll => report.suggestions(),
            Decision::RejectAll => Vec::new(),
            Decision::OneByOne => prompt::one_by_one(input, &mut output, &candidates)?,
        }
    } else {
        println!();
        report::info(format!(
            "{}: run `translify review` in a terminal to go through them, or add --yes to accept them all.",
            report::plural(candidates.len(), "suggestion", "suggestions")
        ));
        Vec::new()
    };

    if !accepted.is_empty() {
        let plan = write_plan(&files, &accepted)?;
        let changes = report::plural(accepted.len(), "translation", "translations");
        if args.dry_run {
            report::info(format!("[dry-run] Would update {changes}"));
        } else {
            plan.apply()?;
            report::success(format!("Updated {changes}"));
        }
        for write in &plan.writes {
            report::file_change('~', &write.path, &project.root);
        }
    } else if !candidates.is_empty() && (args.yes || interactive) {
        report::info("No translation changed");
    }
    Ok(if !interactive && !args.yes && below > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// What a review misses in a project with several catalogs: it reads all the files of a language
/// as one, so of a key with different texts in two of them, only the last one is reviewed.
/// `None` when no key is in that case.
pub fn conflicts_message(files: &[CatalogFile]) -> Option<String> {
    let conflicts = catalog::key_conflicts(files);
    let first = conflicts.first()?;
    let keys: BTreeSet<&str> = conflicts.iter().map(|conflict| conflict.key.as_str()).collect();
    Some(format!(
        "{} different texts in several files of a language, such as {} in {}. A review reads the files of a language as one catalog: \
         only the last text of each is reviewed, and compared with the last source text. Give each application its own \
         .translify/config.yml to review them all",
        if keys.len() == 1 { "1 key has".to_owned() } else { format!("{} keys have", keys.len()) },
        first.key,
        first.files.join(", ")
    ))
}

/// The catalog changes of the accepted suggestions: each key is written to the file of its
/// language that holds it (the last one, as merging keeps the last value), keeping the file's
/// formatting.
pub fn write_plan(files: &[CatalogFile], accepted: &[Suggestion]) -> anyhow::Result<Plan> {
    let mut plan = Plan::default();
    for (language, values) in review::apply(accepted) {
        let language_files: Vec<(&CatalogFile, IndexMap<String, String>)> =
            files.iter().filter(|file| file.language == language).map(|file| (file, file.flat())).collect();
        let mut by_file: IndexMap<&Path, Vec<(String, String)>> = IndexMap::new();
        for (key, value) in values {
            let holder = language_files.iter().rev().find(|(_, flat)| flat.contains_key(&key)).or_else(|| language_files.first());
            if let Some((file, _)) = holder {
                by_file.entry(file.path.as_path()).or_default().push((key, value));
            }
        }
        for (path, values) in by_file {
            let Some((file, _)) = language_files.iter().find(|(file, _)| file.path == path) else { continue };
            let set = catalog::set_values(&file.text, &file.style(), &values)
                .map_err(|source| catalog::Error::InvalidJson { path: path.to_path_buf(), source })?;
            if set.text != file.text {
                plan.writes.push(FileWrite { path: path.to_path_buf(), text: set.text, created: false });
            }
        }
    }
    plan.writes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(plan)
}

/// The summary per language, then the translations below the threshold.
fn summary(report: &ReviewReport, verbose: bool) {
    report::heading(format!("Review by {} (threshold {})", report.model, report.min_score));
    let below = format!("Below {}", report.min_score);
    let rows: Vec<Vec<String>> = report
        .languages
        .iter()
        .map(|language| {
            vec![
                language.language.clone(),
                language.reviewed.to_string(),
                language.cached.to_string(),
                language.average_score.map_or_else(|| "-".to_owned(), |score| format!("{score:.1}")),
                language.items.len().to_string(),
                language.items.iter().filter(|item| item.suggestion.is_some()).count().to_string(),
            ]
        })
        .collect();
    report::table(&["Language", "Reviewed", "Cached", "Average", &below, "Suggestions"], &rows, |column, cell| match (column, cell) {
        (4, "0") => SUCCESS,
        (4, _) => WARNING,
        _ => anstyle::Style::new(),
    });
    let limit = if verbose { usize::MAX } else { LIST_LIMIT };
    for language in &report.languages {
        if !language.items.is_empty() {
            report::heading(format!("[{}] below {}", language.language, report.min_score));
            let width = language.items.iter().take(limit).map(|item| report::width(&item.key)).max().unwrap_or(0);
            for item in language.items.iter().take(limit) {
                let style = if item.score < 50 { ERROR } else { WARNING };
                match item.issues.first() {
                    Some(issue) => {
                        println!("  {style}{:>3}{style:#} {}  {DIM}{}{DIM:#}", item.score, report::pad(&item.key, width), issue.explanation)
                    }
                    None => println!("  {style}{:>3}{style:#} {}", item.score, item.key),
                }
            }
            report::more(language.items.len(), limit, "  ", "");
        }
        if !language.unreviewed.is_empty() {
            report::warning(format!(
                "[{}] {} not scored by the model: {}",
                language.language,
                report::plural(language.unreviewed.len(), "key was", "keys were"),
                language.unreviewed.join(", ")
            ));
        }
    }
    if let Some(usage) = &report.usage {
        report::usage(usage);
    }
}

/// Progress on standard error: one line rewritten in a terminal, a line per batch elsewhere.
struct ProgressLine {
    terminal: bool,
    language: Option<String>,
}

impl ProgressLine {
    fn new(terminal: bool) -> Self {
        Self { terminal, language: None }
    }

    fn show(&mut self, event: &ReviewProgress) {
        let cached = if event.cached > 0 { format!(", {} cached", event.cached) } else { String::new() };
        let text = format!("{INFO}Reviewing{INFO:#} [{}] {}/{}{cached}", event.language, event.reviewed, event.total);
        if self.terminal {
            if self.language.as_ref().is_some_and(|language| *language != event.language) {
                eprintln!();
            }
            eprint!("\r\x1b[2K{text}");
        } else {
            eprintln!("{text}");
        }
        self.language = Some(event.language.clone());
    }

    fn finish(&mut self) {
        if self.terminal && self.language.take().is_some() {
            eprintln!();
        }
    }
}
