// Sample translations, not English. cspell:ignore Bonjour Bienvenue Salut
//! The AI tab's work, without the interface: translating the missing keys and reviewing the
//! translations, with progress, cancelling and writing kept apart from the window. The runs
//! are blocking: the interface starts them on a thread of their own.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use indexmap::IndexMap;
use translify_ai::review::{self, Issue, ReviewCache, ReviewOptions, ReviewProgress, ReviewReport, Suggestion};
use translify_ai::{Chat, ChatRequest, ChatResponse, Error, FileProgress, Progress, TranslateJob, TranslateOptions};
use translify_config::Ai;
use translify_core::catalog::{self, CatalogFile, Plan, References};

/// The provider, the model, and whether the API key is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// `openai` or `openrouter`.
    pub name: &'static str,
    /// The model.
    pub model: String,
    /// The environment variable of the API key.
    pub variable: String,
    /// Whether that variable is set, in the environment or the project's `.env` files.
    pub has_key: bool,
}

impl Provider {
    /// The AI settings of the project at `root`.
    pub fn of(root: &Path, ai: &Ai) -> Provider {
        let variable = ai.key_variable().to_owned();
        Provider {
            name: ai.provider.name(),
            model: ai.model.clone(),
            has_key: translify_config::env::var(root, &variable).is_some(),
            variable,
        }
    }
}

/// A chat that stops answering once the run is cancelled: the run then ends with
/// [`Error::Cancelled`] at its next request, and what it already wrote stays. [`connect`] ends
/// the request in progress too.
pub struct Cancellable<'a> {
    chat: &'a dyn Chat,
    cancel: &'a AtomicBool,
}

impl<'a> Cancellable<'a> {
    /// Wraps `chat`; setting `cancel` stops the run.
    pub fn new(chat: &'a dyn Chat, cancel: &'a AtomicBool) -> Self {
        Cancellable { chat, cancel }
    }
}

impl Chat for Cancellable<'_> {
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let response = self.chat.complete(request)?;
        // An answer received after Cancel is dropped too: nothing more is written.
        if self.cancel.load(Ordering::Relaxed) { Err(Error::Cancelled) } else { Ok(response) }
    }
}

/// The state of a run that shows its retries.
pub trait Retrying: Send + 'static {
    /// Shows a request about to be made again.
    fn retrying(&mut self, retry: String);
}

/// Ties `chat` to a run: setting `cancel` ends the request in progress, its waits and its
/// retries, which are shown in `state`.
pub fn connect<S: Retrying>(chat: translify_ai::HttpChat, cancel: &Arc<AtomicBool>, state: &Arc<Mutex<S>>) -> translify_ai::HttpChat {
    let state = state.clone();
    chat.with_cancel(cancel.clone()).on_retry(move |retry| {
        if let Ok(mut state) = state.lock() {
            state.retrying(retry.to_string());
        }
    })
}

/// The files to translate into `languages`: each one's keys missing or empty, with the source
/// text of the default language's matching file, as `translify translate` pairs them. An error
/// when a file has no source that can be told.
pub fn translate_jobs(files: &[CatalogFile], default_language: &str, languages: &[String]) -> Result<Vec<TranslateJob>, catalog::Error> {
    let references = References::new(files, default_language);
    let mut jobs = Vec::new();
    for file in files.iter().filter(|file| file.language != default_language && languages.contains(&file.language)) {
        let entries = translify_ai::entries_to_translate(&references.of(file)?, &file.flat(), true);
        if !entries.is_empty() {
            jobs.push(TranslateJob { language: file.language.clone(), file: file.relative.clone(), entries });
        }
    }
    Ok(jobs)
}

/// How a translation run goes, shared with the interface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranslateState {
    /// Every file of the run, as far as it got.
    pub files: Vec<FileProgress>,
    /// The files written so far.
    pub written: Vec<String>,
    /// Files that could not be written, or keys left out.
    pub warnings: Vec<String>,
    /// The request being made again, until an answer comes.
    pub retry: Option<String>,
    /// The end: the number of keys translated, or why it stopped.
    pub finished: Option<Result<usize, String>>,
}

impl Retrying for TranslateState {
    fn retrying(&mut self, retry: String) {
        self.retry = Some(retry);
    }
}

/// Translates `jobs` with `chat`, writing each catalog as soon as its last batch is translated.
/// Progress goes to `state`; setting `cancel` stops the run, at once with a chat of [`connect`].
pub fn translate(
    root: &Path,
    chat: &dyn Chat,
    options: &TranslateOptions,
    jobs: &[TranslateJob],
    cancel: &AtomicBool,
    state: &Mutex<TranslateState>,
) {
    let chat = Cancellable::new(chat, cancel);
    let update = |change: &mut dyn FnMut(&mut TranslateState)| {
        if let Ok(mut state) = state.lock() {
            change(&mut state);
        }
    };
    let mut on_progress = |event: &Progress<'_>| match event {
        Progress::Start { files } | Progress::Complete { files } => update(&mut |state| state.files.clone_from(files)),
        Progress::FileStart { file } | Progress::FileProgress { file } => update(&mut |state| set_progress(state, file)),
        Progress::FileComplete { file, result } => {
            let written = write(root, &result.file, &result.translations);
            update(&mut |state| {
                set_progress(state, file);
                match &written {
                    Ok(conflicts) => {
                        state.written.push(result.file.clone());
                        state.warnings.extend(
                            conflicts.iter().map(|key| format!("{}: {key} was not written: one of its parents holds a text", result.file)),
                        );
                    }
                    Err(error) => state.warnings.push(format!("{error:#}")),
                }
            });
        }
    };
    let result = translify_ai::translate(&chat, options, jobs, None, &mut on_progress);
    let finished = result.map(|results| results.iter().map(|result| result.translations.len()).sum()).map_err(|error| error.to_string());
    update(&mut |state| {
        state.retry = None;
        state.finished = Some(finished.clone());
    });
}

fn set_progress(state: &mut TranslateState, file: &FileProgress) {
    state.retry = None;
    match state.files.iter_mut().find(|known| known.file == file.file) {
        Some(known) => *known = file.clone(),
        None => state.files.push(file.clone()),
    }
}

/// Writes translations into a catalog, read again from disk, keeping its formatting. Returns
/// the keys left out because a parent holds a text.
pub fn write(root: &Path, relative: &str, translations: &IndexMap<String, String>) -> anyhow::Result<Vec<String>> {
    if translations.is_empty() {
        return Ok(Vec::new());
    }
    let path = root.join(relative);
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {relative}"))?;
    let values: Vec<(String, String)> = translations.iter().map(|(key, value)| (key.clone(), value.clone())).collect();
    let set = catalog::set_values(&text, &catalog::Style::detect(&text), &values)
        .map_err(|source| catalog::Error::InvalidJson { path: path.clone(), source })?;
    if set.text != text {
        std::fs::write(&path, &set.text).with_context(|| format!("cannot write {relative}"))?;
    }
    Ok(set.conflicts)
}

/// How a review goes, shared with the interface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReviewState {
    /// The latest progress of each language reviewed so far.
    pub languages: Vec<ReviewProgress>,
    /// Problems that did not stop the review.
    pub warnings: Vec<String>,
    /// The end: the report, or why it stopped.
    pub finished: Option<Result<ReviewReport, String>>,
    /// The request being made again, until an answer comes.
    pub retry: Option<String>,
}

impl Retrying for ReviewState {
    fn retrying(&mut self, retry: String) {
        self.retry = Some(retry);
    }
}

/// Reviews the translations of `options.languages` with `chat`, reusing and updating
/// `.translify/review.json`. Progress goes to `state`; setting `cancel` stops the run, and the
/// verdicts already received stay in the cache.
pub fn review(
    root: &Path,
    chat: &dyn Chat,
    options: &ReviewOptions,
    files: &[CatalogFile],
    cancel: &AtomicBool,
    state: &Mutex<ReviewState>,
) {
    let chat = Cancellable::new(chat, cancel);
    if let (Some(message), Ok(mut state)) = (translify_cli::review::conflicts_message(files), state.lock()) {
        state.warnings.push(format!("{message}."));
    }
    let source = catalog::language_flat(files, &options.source_language);
    let targets: IndexMap<String, IndexMap<String, String>> = catalog::by_language(files)
        .into_iter()
        .filter(|(language, _)| *language != options.source_language)
        .map(|(language, language_files)| (language.to_owned(), catalog::flatten(&catalog::merge(&language_files))))
        .collect();
    let mut cache = ReviewCache::load(root);
    let result = review::review(&chat, options, &source, &targets, &mut cache, &mut |progress| {
        if let Ok(mut state) = state.lock() {
            state.retry = None;
            match state.languages.iter_mut().find(|known| known.language == progress.language) {
                Some(known) => *known = progress.clone(),
                None => state.languages.push(progress.clone()),
            }
        }
    });
    // The verdicts already paid for are kept, even when the review stopped half-way.
    let saved = cache.save();
    if let Ok(mut state) = state.lock() {
        if let Err(error) = saved {
            state.warnings.push(format!("The review cache was not saved: {error}"));
        }
        state.finished = Some(result.map_err(|error| error.to_string()));
        state.retry = None;
    }
}

/// What the user decided about a suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Not decided yet.
    Pending,
    /// To write.
    Accepted,
    /// To leave.
    Rejected,
}

/// A translation the review scored low, with its suggestion.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    /// The language.
    pub language: String,
    /// The dot key.
    pub key: String,
    /// The source text.
    pub source: String,
    /// The current translation.
    pub current: String,
    /// The suggested translation, as the user may have edited it.
    pub suggested: String,
    /// The current translation's score.
    pub score: u8,
    /// What is wrong with it.
    pub issues: Vec<Issue>,
    /// What the user decided.
    pub decision: Decision,
}

/// The suggestions of a review, lowest score first in each language.
pub fn proposals(report: &ReviewReport) -> Vec<Proposal> {
    report
        .languages
        .iter()
        .flat_map(|language| {
            language.items.iter().filter_map(|item| {
                item.suggestion.as_ref().map(|suggested| Proposal {
                    language: language.language.clone(),
                    key: item.key.clone(),
                    source: item.source.clone(),
                    current: item.translation.clone(),
                    suggested: suggested.clone(),
                    score: item.score,
                    issues: item.issues.clone(),
                    decision: Decision::Pending,
                })
            })
        })
        .collect()
}

/// The writes of the accepted proposals, as `translify review` makes them.
pub fn apply_plan(files: &[CatalogFile], proposals: &[Proposal]) -> anyhow::Result<Plan> {
    let accepted: Vec<Suggestion> = proposals
        .iter()
        .filter(|proposal| proposal.decision == Decision::Accepted)
        .map(|proposal| Suggestion {
            language: proposal.language.clone(),
            key: proposal.key.clone(),
            current: proposal.current.clone(),
            suggested: proposal.suggested.clone(),
            score: proposal.score,
        })
        .collect();
    translify_cli::review::write_plan(files, &accepted)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use std::time::{Duration, Instant};

    use translify_ai::testing::{FakeChat, FakeServer, Reply};
    use translify_ai::{HttpChat, RetryPolicy};

    use super::*;
    use crate::workspace::Workspace;
    use crate::workspace::tests::project;

    /// Answers a translation prompt with every source value in capitals.
    fn shouting() -> FakeChat<'static> {
        FakeChat::new(|request| {
            let prompt = &request.messages[1].content;
            let start = prompt.find("\n\n").unwrap() + 2;
            let Value::Object(object) = serde_json::from_str::<Value>(&prompt[start..]).unwrap() else { unreachable!() };
            Ok(Value::Object(object.into_iter().map(|(key, value)| (key, json!(value.as_str().unwrap().to_uppercase()))).collect())
                .to_string())
        })
    }

    fn sample() -> tempfile::TempDir {
        project(&[
            ("messages/en.json", "{\n  \"a\": \"Hello\",\n  \"b\": \"Bye\"\n}\n"),
            ("messages/fr.json", "{\n  \"a\": \"Bonjour\"\n}\n"),
            ("messages/de.json", "{\n  \"a\": \"\"\n}\n"),
        ])
    }

    #[test]
    fn translates_the_missing_keys_and_writes_each_file() {
        let dir = sample();
        let workspace = Workspace::load(dir.path());
        let jobs = translate_jobs(&workspace.files, "en", &["fr".into(), "de".into()]).unwrap();
        assert_eq!(
            jobs.iter().map(|job| (job.file.as_str(), job.entries.len())).collect::<Vec<_>>(),
            [("messages/de.json", 2), ("messages/fr.json", 1)]
        );
        let state = Mutex::new(TranslateState::default());
        let options = TranslateOptions::from_config(&workspace.config.ai, "en");
        translate(dir.path(), &shouting(), &options, &jobs, &AtomicBool::new(false), &state);
        let state = state.into_inner().unwrap();
        assert_eq!(state.finished, Some(Ok(3)));
        assert_eq!(state.written, ["messages/de.json", "messages/fr.json"]);
        assert!(state.files.iter().all(|file| file.translated_keys == file.total_keys));
        let french = std::fs::read_to_string(dir.path().join("messages/fr.json")).unwrap();
        assert_eq!(french, "{\n  \"a\": \"Bonjour\",\n  \"b\": \"BYE\"\n}\n");
        assert!(translate_jobs(&Workspace::load(dir.path()).files, "en", &["fr".into()]).unwrap().is_empty());
    }

    /// The file and the keys of each job of French.
    fn french_jobs(files: &[(&str, &str)]) -> Vec<(String, Vec<String>)> {
        let mut project_files =
            vec![(".translify/config.yml", "translations:\n  files: ['messages/**/*.json', 'apps/*/messages/**/*.json']\n")];
        project_files.extend_from_slice(files);
        let dir = project(&project_files);
        translate_jobs(&Workspace::load(dir.path()).files, "en", &["fr".into()])
            .unwrap()
            .into_iter()
            .map(|job| (job.file, job.entries.into_keys().collect()))
            .collect()
    }

    #[test]
    fn gives_each_catalog_the_keys_of_its_own_folder() {
        let jobs = french_jobs(&[
            ("messages/extension/en.json", r#"{"pair":{"title":"Pair"}}"#),
            ("messages/extension/fr.json", "{}"),
            ("messages/mobile/en.json", r#"{"scan":"Scan","help":"Help"}"#),
            ("messages/mobile/fr.json", "{}"),
            ("messages/web/en.json", r#"{"a":"A","b":"B","c":"C"}"#),
            ("messages/web/fr.json", "{}"),
        ]);
        let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            jobs,
            [
                ("messages/extension/fr.json".to_owned(), keys(&["pair.title"])),
                ("messages/mobile/fr.json".to_owned(), keys(&["scan", "help"])),
                ("messages/web/fr.json".to_owned(), keys(&["a", "b", "c"])),
            ]
        );

        let jobs = french_jobs(&[
            ("apps/api/messages/en/common.json", r#"{"x":"X","y":"Y"}"#),
            ("apps/api/messages/fr/common.json", "{}"),
            ("apps/web/messages/en/common.json", r#"{"title":"Home"}"#),
            ("apps/web/messages/fr/common.json", "{}"),
        ]);
        assert_eq!(
            jobs,
            [
                ("apps/api/messages/fr/common.json".to_owned(), keys(&["x", "y"])),
                ("apps/web/messages/fr/common.json".to_owned(), keys(&["title"])),
            ]
        );
    }

    #[test]
    fn names_the_files_when_a_source_cannot_be_told() {
        let dir = project(&[
            ("messages/admin/fr.json", "{}"),
            ("messages/mobile/en.json", "{\"a\":\"A\"}"),
            ("messages/web/en.json", "{\"b\":\"B\"}"),
        ]);
        let error = translate_jobs(&Workspace::load(dir.path()).files, "en", &["fr".into()]).unwrap_err().to_string();
        assert!(
            ["messages/admin/fr.json", "messages/mobile/en.json", "messages/web/en.json"].iter().all(|path| error.contains(path)),
            "{error}"
        );
    }

    #[test]
    fn cancelling_stops_before_the_next_request() {
        let dir = sample();
        let workspace = Workspace::load(dir.path());
        let jobs = translate_jobs(&workspace.files, "en", &["fr".into(), "de".into()]).unwrap();
        let cancel = AtomicBool::new(true);
        let state = Mutex::new(TranslateState::default());
        let chat = shouting();
        translate(dir.path(), &chat, &TranslateOptions::from_config(&workspace.config.ai, "en"), &jobs, &cancel, &state);
        assert_eq!(state.into_inner().unwrap().finished, Some(Err("Cancelled.".into())));
        assert!(chat.requests().is_empty());
        assert_eq!(std::fs::read_to_string(dir.path().join("messages/fr.json")).unwrap(), "{\n  \"a\": \"Bonjour\"\n}\n");
    }

    #[test]
    fn cancelling_ends_a_stalled_request_and_its_retries() {
        let dir = sample();
        let workspace = Workspace::load(dir.path());
        let options = TranslateOptions::from_config(&workspace.config.ai, "en");
        // An answer that never comes, then a provider that fails: cancelled during the wait
        // for the answer, then for the next attempt.
        for reply in [Reply::Silence, Reply::Http(503, "down".into())] {
            let failing = reply != Reply::Silence;
            let server = FakeServer::start(move |_, _| reply.clone()).unwrap();
            let state = Arc::new(Mutex::new(TranslateState::default()));
            let cancel = Arc::new(AtomicBool::new(false));
            let retry = RetryPolicy { retries: 4, base_delay: Duration::from_secs(60), max_delay: Duration::from_secs(60) };
            let chat = HttpChat::new(translify_config::Provider::OpenAi, "key").with_base_url(server.url()).with_retry(retry);
            let chat = connect(chat, &cancel, &state);
            let entries = [("b".to_owned(), "Bye".to_owned())].into();
            let jobs = [TranslateJob { language: "fr".into(), file: "messages/fr.json".into(), entries }];
            let (root, options) = (dir.path().to_path_buf(), options.clone());
            let (thread_state, thread_cancel) = (state.clone(), cancel.clone());
            let run = std::thread::spawn(move || translate(&root, &chat, &options, &jobs, &thread_cancel, &thread_state));

            let start = Instant::now();
            let waited = |done: &dyn Fn() -> bool| {
                while !done() {
                    assert!(start.elapsed() < Duration::from_secs(10), "still waiting");
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            waited(&|| if failing { state.lock().unwrap().retry.is_some() } else { server.requests() == 1 });
            if failing {
                let shown = state.lock().unwrap().retry.clone().unwrap();
                assert_eq!(shown, "openai answered HTTP 503: down: trying again in 60 s (retry 1 of 4)");
            }
            cancel.store(true, Ordering::Relaxed);
            waited(&|| run.is_finished());
            let state = state.lock().unwrap();
            assert_eq!((&state.finished, &state.retry), (&Some(Err("Cancelled.".into())), &None));
            assert_eq!(server.requests(), 1, "no retry after Cancel");
        }
    }

    #[test]
    fn reviews_then_writes_the_accepted_suggestions() {
        let dir = sample();
        let workspace = Workspace::load(dir.path());
        let chat = FakeChat::new(|_| {
            Ok(json!({"reviews": [{"key": "a", "score": 20, "suggestion": "Salut", "issues": [{"category": "tone", "explanation": "Too formal."}]}]}).to_string())
        });
        let options = ReviewOptions { languages: vec!["fr".into()], ..ReviewOptions::from_config(&workspace.config.ai, "en") };
        let state = Mutex::new(ReviewState::default());
        review(dir.path(), &chat, &options, &workspace.files, &AtomicBool::new(false), &state);
        let state = state.into_inner().unwrap();
        assert!(state.warnings.is_empty());
        assert_eq!(state.languages[0].total, 1);
        let report = state.finished.unwrap().unwrap();
        let mut proposals = proposals(&report);
        assert_eq!(proposals.len(), 1);
        assert_eq!((proposals[0].score, proposals[0].source.as_str(), proposals[0].current.as_str()), (20, "Hello", "Bonjour"));
        assert!(proposals[0].issues.iter().any(|issue| issue.explanation == "Too formal."));
        assert!(dir.path().join(review::REVIEW_CACHE_FILE).is_file());

        assert!(apply_plan(&workspace.files, &proposals).unwrap().is_empty(), "nothing accepted");
        proposals[0].decision = Decision::Accepted;
        proposals[0].suggested = "Bienvenue".into();
        apply_plan(&workspace.files, &proposals).unwrap().apply().unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("messages/fr.json")).unwrap(), "{\n  \"a\": \"Bienvenue\"\n}\n");
    }

    #[test]
    fn tells_whether_the_api_key_is_set() {
        let dir = project(&[(".env", "TRANSLIFY_DESKTOP_TEST_KEY=x\n")]);
        let ai = Ai { api_key_env: Some("TRANSLIFY_DESKTOP_TEST_KEY".into()), ..Ai::default() };
        let provider = Provider::of(dir.path(), &ai);
        assert!(provider.has_key);
        assert_eq!((provider.name, provider.variable.as_str()), ("openai", "TRANSLIFY_DESKTOP_TEST_KEY"));
        let missing = Provider::of(dir.path(), &Ai { api_key_env: Some("TRANSLIFY_DESKTOP_TEST_UNSET".into()), ..Ai::default() });
        assert!(!missing.has_key);
    }
}
