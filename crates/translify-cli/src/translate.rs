//! `translate`: translates the keys the target languages lack (or every key with `--all`) with
//! the configured AI model, writing each catalog as soon as its last batch is translated,
//! keeping its formatting. Every batch is saved in a checkpoint, so that a failed run resumes
//! where it stopped.

use std::fs;
use std::io::{self, BufRead, IsTerminal};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anstream::{eprint, eprintln, println};
use anyhow::{Context, bail};
use indexmap::IndexMap;
use serde_json::json;
use translify_ai::{
    CHECKPOINT_FILE, Chat, Checkpoint, Error as AiError, HttpChat, JobResult, Progress, TranslateJob, TranslateOptions, Usage,
    entries_to_translate,
};
use translify_config::Config;
use translify_core::catalog::{self, CatalogFile, References};

use crate::project::{self, Project};
use crate::prompt;
use crate::report::{self, DIM, INFO, SUCCESS};

/// Options of `translate`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct TranslateArgs {
    /// Only these languages, comma-separated or repeated.
    #[arg(long, visible_alias = "lang", value_delimiter = ',', value_name = "LANGUAGES")]
    pub locale: Vec<String>,
    /// Only these catalog files, comma-separated or repeated.
    #[arg(long, value_delimiter = ',', value_name = "FILE")]
    pub file: Vec<String>,
    /// Translate every key again, not only the missing and empty ones.
    #[arg(long)]
    pub all: bool,
    /// Show only the overall progress.
    #[arg(long)]
    pub no_details: bool,
    /// Resume a saved checkpoint without asking.
    #[arg(long, conflicts_with = "restart")]
    pub resume: bool,
    /// Discard a saved checkpoint and start over.
    #[arg(long)]
    pub restart: bool,
    /// Show what would be translated, without sending anything to the model.
    #[arg(long)]
    pub dry_run: bool,
}

/// `translate` on the project of `start`, with the configured provider.
pub fn translate(start: &Path, config: Option<&Path>, args: &TranslateArgs) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    let connect = || -> Result<Box<dyn Chat>, AiError> {
        let chat: HttpChat = project.chat()?;
        chat.check()?;
        Ok(Box::new(chat))
    };
    let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
    let mut stdin = io::stdin().lock();
    let input: Option<&mut dyn BufRead> = if interactive { Some(&mut stdin) } else { None };
    run(&project, args, &connect, input)
}

/// A catalog to translate.
struct Target<'a> {
    file: &'a CatalogFile,
    /// The number of keys of its default-language reference.
    reference_keys: usize,
}

/// Translates the project's catalogs with the model `connect` returns, called only when there
/// is something to translate. `input` holds the user's answers in an interactive terminal, to
/// ask whether to resume a checkpoint; without it, a matching checkpoint is resumed.
pub fn run<'c>(
    project: &Project,
    args: &TranslateArgs,
    connect: &dyn Fn() -> Result<Box<dyn Chat + 'c>, AiError>,
    input: Option<&mut dyn BufRead>,
) -> anyhow::Result<ExitCode> {
    let files = project.catalogs_with_default()?;
    let default_language = project.config.translations.default_language.as_str();
    let ai = &project.config.ai;
    for language in &args.locale {
        if !files.iter().any(|file| &file.language == language) {
            report::warning(format!("no catalog of \"{language}\": create it with `translify add-languages {language}`"));
        }
    }
    let requested = requested_files(project, &files, &args.file)?;
    let targets: Vec<&CatalogFile> = files
        .iter()
        .filter(|file| file.language != default_language)
        .filter(|file| args.locale.is_empty() || args.locale.contains(&file.language))
        .filter(|file| requested.as_ref().is_none_or(|requested| requested.contains(&file.relative)))
        .collect();
    if requested.is_some() && targets.is_empty() {
        bail!(
            "no catalog to translate matches --file: it must be in translations.files, not of the default language, and of a --locale if given"
        );
    }

    let references = References::new(&files, default_language);
    let mut jobs = Vec::new();
    let mut plan = Vec::new();
    for file in targets {
        let reference = references.of(file)?;
        let entries = entries_to_translate(&reference, &file.flat(), !args.all);
        plan.push(Target { file, reference_keys: reference.len() });
        jobs.push(TranslateJob { language: file.language.clone(), file: file.relative.clone(), entries });
    }
    let total: usize = jobs.iter().map(|job| job.entries.len()).sum();
    if total == 0 {
        report::success(if jobs.is_empty() { "No catalog to translate" } else { "Nothing to translate: every key has a translation" });
        return Ok(ExitCode::SUCCESS);
    }
    if args.dry_run {
        report::info(format!(
            "[dry-run] Would translate {} in {} with {} {}",
            report::plural(total, "key", "keys"),
            report::plural(jobs.iter().filter(|job| !job.entries.is_empty()).count(), "file", "files"),
            ai.provider_name(),
            ai.model
        ));
        report::heading("Translation plan");
        let width = jobs.iter().map(|job| report::width(&job.language)).max().unwrap_or(0).max(8);
        for job in &jobs {
            println!(
                "  {INFO}{}{INFO:#} {}  {}",
                report::pad(&job.language, width),
                job.file,
                report::plural(job.entries.len(), "key", "keys")
            );
        }
        return Ok(ExitCode::SUCCESS);
    }

    let chat = match connect() {
        Ok(chat) => chat,
        Err(error @ AiError::MissingApiKey { .. }) => return Err(error.into()),
        Err(error) => {
            report::error(error);
            return Ok(ExitCode::FAILURE);
        }
    };
    let signature = signature(&project.config, &files, &args.locale, requested.as_deref(), args.all);
    let mut checkpoint = checkpoint(&project.root.join(CHECKPOINT_FILE), &signature, args, input)?;

    let options = TranslateOptions::from_config(ai, default_language);
    let mut progress = ProgressView::new(io::stderr().is_terminal(), !args.no_details);
    let mut written = Vec::new();
    let mut write_errors = Vec::new();
    let result = translify_ai::translate(chat.as_ref(), &options, &jobs, Some(&mut checkpoint), &mut |event| {
        progress.show(event);
        if let Progress::FileComplete { result, .. } = event {
            match write(&files, result) {
                Ok(true) => written.push(result.file.clone()),
                Ok(false) => {}
                Err(error) => write_errors.push(error),
            }
        }
    });
    progress.finish();
    for error in &write_errors {
        report::error(format!("{error:#}"));
    }
    let results = match result {
        Ok(results) => results,
        Err(error) => {
            report::error(error);
            if checkpoint.path().exists() {
                report::info("The translated batches are saved: run the same command again to resume.");
            }
            return Ok(ExitCode::FAILURE);
        }
    };

    let translated: usize = results.iter().map(|result| result.translations.len()).sum();
    report::success(format!("Translated {} with {} {}", report::plural(translated, "key", "keys"), ai.provider_name(), ai.model));
    report::heading("Translation results");
    let width = results.iter().map(|result| report::width(&result.language)).max().unwrap_or(0).max(8);
    let mut usage: Option<Usage> = None;
    for (result, target) in results.iter().zip(&plan) {
        let skipped = target.reference_keys.saturating_sub(result.translations.len());
        let cost = result.usage.as_ref().map(report::usage_inline).filter(|text| !text.is_empty()).map(|text| format!("  {text}"));
        println!(
            "  {INFO}{}{INFO:#} {}  {SUCCESS}{} translated{SUCCESS:#}  {DIM}{skipped} skipped{}{DIM:#}",
            report::pad(&result.language, width),
            target.file.relative,
            result.translations.len(),
            cost.unwrap_or_default()
        );
        usage = Usage::merge(usage, result.usage);
    }
    if let Some(usage) = &usage {
        report::usage(usage);
    }
    Ok(if write_errors.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// The catalogs `--file` names, as relative paths: relative to the current directory or to the
/// project root, or absolute. `None` without `--file`.
fn requested_files(project: &Project, files: &[CatalogFile], requested: &[String]) -> anyhow::Result<Option<Vec<String>>> {
    if requested.is_empty() {
        return Ok(None);
    }
    let current = std::env::current_dir().unwrap_or_else(|_| project.root.clone());
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for path in requested.iter().map(|path| path.trim()).filter(|path| !path.is_empty()) {
        let candidates = [catalog::normalize(&current.join(path)), catalog::normalize(&project.root.join(path))];
        match files.iter().find(|file| candidates.contains(&catalog::normalize(&file.path))) {
            Some(file) if !found.contains(&file.relative) => found.push(file.relative.clone()),
            Some(_) => {}
            None => missing.push(path.to_owned()),
        }
    }
    if !missing.is_empty() {
        bail!("not a catalog of translations.files: {}", missing.join(", "));
    }
    Ok(Some(found))
}

/// What identifies a run, so that a checkpoint is only resumed by the same command on the same
/// catalogs: the translations of another model or another service are never mixed in. How long to
/// wait and which variable holds the key change nothing to them, and may change before resuming.
/// `locales` are the languages chosen, none for all; `requested` the files, if chosen.
pub fn signature(config: &Config, files: &[CatalogFile], locales: &[String], requested: Option<&[String]>, all: bool) -> String {
    let ai = &config.ai;
    let default_language = &config.translations.default_language;
    let mut references: Vec<&CatalogFile> = files.iter().filter(|file| &file.language == default_language).collect();
    references.sort_by(|a, b| catalog::locale_compare(&a.relative, &b.relative));
    let mut targets: Vec<&CatalogFile> = files.iter().filter(|file| &file.language != default_language).collect();
    targets.sort_by(|a, b| catalog::locale_compare(&a.relative, &b.relative));
    let mut parts = json!({
        "provider": ai.provider.name(),
        "model": ai.model,
        "defaultLanguage": default_language,
        "targetLocales": (!locales.is_empty()).then_some(locales),
        "targetFiles": requested,
        "onlyMissing": !all,
        "batchSize": ai.batch_size,
        "valuesOnly": ai.values_only,
        "verify": ai.verify,
        "verifyModel": ai.verify_model,
        "referenceFiles": references.iter().map(|file| json!({ "path": file.relative, "data": file.data })).collect::<Vec<_>>(),
        "scannedTargetFiles": targets.iter().map(|file| json!({ "language": file.language, "path": file.relative })).collect::<Vec<_>>(),
    });
    // Only when set, so that the checkpoints of the versions without these settings stay valid.
    if let Some(base_url) = &ai.base_url {
        parts["baseUrl"] = json!(base_url.trim_end_matches('/'));
    }
    if !ai.extra_body.is_empty() {
        parts["extraBody"] = json!(ai.extra_body);
    }
    Checkpoint::signature(&parts)
}

/// The checkpoint of this run: a saved one of the same run is resumed (after asking, in a
/// terminal, unless `--resume`), any other one is replaced.
fn checkpoint(path: &Path, signature: &str, args: &TranslateArgs, input: Option<&mut dyn BufRead>) -> anyhow::Result<Checkpoint> {
    let fresh = Checkpoint::new(path, signature);
    if !path.exists() {
        return Ok(fresh);
    }
    if args.restart {
        fresh.clear()?;
        report::info("Discarded the saved translate checkpoint.");
        return Ok(fresh);
    }
    let Some(summary) = Checkpoint::summary(path).filter(|summary| summary.signature == signature) else {
        report::warning("the saved translate checkpoint belongs to another command or configuration: starting over");
        return Ok(fresh);
    };
    let counts = if summary.total_keys > 0 {
        format!(" ({}/{} keys)", report::thousands(summary.translated_keys as u64), report::thousands(summary.total_keys as u64))
    } else {
        String::new()
    };
    let description = format!("the saved translate checkpoint{counts} from {}", summary.updated_at);
    let resume = match input {
        _ if args.resume => true,
        Some(input) => prompt::confirm(input, &mut anstream::stderr(), &format!("Resume {description}?"), true)?,
        None => {
            report::info(format!("Resuming {description}."));
            true
        }
    };
    Ok(if resume { Checkpoint::resume(path, signature).unwrap_or(fresh) } else { fresh })
}

/// Writes a translated catalog, keeping its formatting. Whether the file changed.
fn write(files: &[CatalogFile], result: &JobResult) -> anyhow::Result<bool> {
    if result.translations.is_empty() {
        return Ok(false);
    }
    let file =
        files.iter().find(|file| file.relative == result.file).with_context(|| format!("{} is not a loaded catalog", result.file))?;
    let values: Vec<(String, String)> = result.translations.iter().map(|(key, value)| (key.clone(), value.clone())).collect();
    let set = catalog::set_values(&file.text, &file.style(), &values)
        .map_err(|source| catalog::Error::InvalidJson { path: file.path.clone(), source })?;
    for key in &set.conflicts {
        report::warning(format!("{}: {key} was not written: it, or one of its parents, holds another value", file.relative));
    }
    if set.text == file.text {
        return Ok(false);
    }
    fs::write(&file.path, &set.text).with_context(|| format!("cannot write {}", file.path.display()))?;
    Ok(true)
}

/// How often the number of keys translated is written outside a terminal.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(30);

/// Progress on standard error. In a terminal, one line is rewritten as batches complete;
/// elsewhere, a line now and then tells how many keys are done. With details, each finished
/// file gets its own line.
struct ProgressView {
    terminal: bool,
    details: bool,
    files: IndexMap<String, (usize, usize)>,
    open_line: bool,
    /// When the last line of progress was written outside a terminal.
    told: Instant,
}

impl ProgressView {
    fn new(terminal: bool, details: bool) -> Self {
        Self { terminal, details, files: IndexMap::new(), open_line: false, told: Instant::now() }
    }

    fn show(&mut self, event: &Progress<'_>) {
        match event {
            Progress::Start { files } | Progress::Complete { files } => {
                for file in files {
                    self.files.insert(file.file.clone(), (file.translated_keys, file.total_keys));
                }
                if matches!(event, Progress::Start { .. }) && !self.terminal {
                    let (done, total) = self.totals();
                    eprintln!(
                        "{INFO}Translating{INFO:#} {} in {}",
                        report::plural(total - done, "key", "keys"),
                        report::plural(files.len(), "file", "files")
                    );
                }
            }
            Progress::FileStart { file } | Progress::FileProgress { file } => {
                self.files.insert(file.file.clone(), (file.translated_keys, file.total_keys));
                if self.terminal {
                    let (done, total) = self.totals();
                    let current = if self.details {
                        format!(
                            "  [{}] {} {} ({}/{})",
                            file.language.to_uppercase(),
                            file.file,
                            bar(file.translated_keys, file.total_keys),
                            file.translated_keys,
                            file.total_keys
                        )
                    } else {
                        String::new()
                    };
                    eprint!("\r\x1b[2K{INFO}Translating{INFO:#} {done}/{total}{current}");
                    self.open_line = true;
                } else if let Some(line) = self.line_due(Instant::now()) {
                    eprintln!("{line}");
                }
            }
            Progress::FileComplete { file, .. } => {
                self.files.insert(file.file.clone(), (file.translated_keys, file.total_keys));
                if self.details && file.total_keys > 0 {
                    if self.open_line {
                        eprint!("\r\x1b[2K");
                        self.open_line = false;
                    }
                    eprintln!(
                        "  {SUCCESS}✔{SUCCESS:#} [{}] {} {DIM}({}/{}){DIM:#}",
                        file.language.to_uppercase(),
                        file.file,
                        file.translated_keys,
                        file.total_keys
                    );
                }
            }
        }
    }

    /// The line of progress to write outside a terminal, once per [`PROGRESS_INTERVAL`].
    fn line_due(&mut self, now: Instant) -> Option<String> {
        if now.saturating_duration_since(self.told) < PROGRESS_INTERVAL {
            return None;
        }
        self.told = now;
        let (done, total) = self.totals();
        Some(format!("{INFO}Translating{INFO:#} {done}/{total} keys"))
    }

    fn totals(&self) -> (usize, usize) {
        self.files.values().fold((0, 0), |(done, total), (file_done, file_total)| (done + file_done, total + file_total))
    }

    fn finish(&mut self) {
        if self.open_line {
            eprintln!();
            self.open_line = false;
        }
    }
}

/// A 24-character progress bar.
fn bar(done: usize, total: usize) -> String {
    const WIDTH: usize = 24;
    let filled = (done.min(total) * WIDTH + total / 2).checked_div(total).unwrap_or(WIDTH);
    format!("[{SUCCESS}{}{SUCCESS:#}{DIM}{}{DIM:#}]", "#".repeat(filled), "-".repeat(WIDTH - filled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_the_progress_now_and_then_outside_a_terminal() {
        let mut view = ProgressView::new(false, false);
        view.files.insert("messages/fr.json".into(), (50, 200));
        view.files.insert("messages/de.json".into(), (0, 200));
        let start = view.told;
        assert_eq!(view.line_due(start + Duration::from_secs(29)), None);
        let line = view.line_due(start + Duration::from_secs(31)).unwrap();
        assert_eq!(anstream::adapter::strip_str(&line).to_string(), "Translating 50/400 keys");
        assert_eq!(view.line_due(start + Duration::from_secs(60)), None, "counted from the last line");
        assert!(view.line_due(start + Duration::from_secs(61)).is_some());
    }
}
