// cspell:ignore Bonjour Salut
//! Translating catalog entries: batches sent to the model, an optional verification pass, and
//! a run over several files with progress events and a resumable checkpoint.

use std::path::Path;

use indexmap::IndexMap;
use serde_json::Value;
use translify_config::Ai;

use crate::chat::{Chat, ChatRequest, Message, Usage};
use crate::checkpoint::{Checkpoint, CheckpointFile};
use crate::{Error, prompts};

/// How entries are translated.
#[derive(Debug, Clone, PartialEq)]
pub struct TranslateOptions {
    /// BCP 47 tag of the source language, the project's default language.
    pub source_language: String,
    /// The translation model.
    pub model: String,
    /// Sampling temperature of the translation (the verification pass always uses 0).
    pub temperature: f64,
    /// Keys per request.
    pub batch_size: usize,
    /// Send only the values, and map the answers back by position.
    pub values_only: bool,
    /// Ask a second pass to check and correct each batch.
    pub verify: bool,
    /// The model of the second pass; by default `model`.
    pub verify_model: Option<String>,
    /// More guidance for the model, added to each prompt.
    pub instructions: Option<String>,
}

impl TranslateOptions {
    /// The options of the project's `ai` configuration.
    pub fn from_config(ai: &Ai, source_language: &str) -> Self {
        Self {
            source_language: source_language.to_owned(),
            model: ai.model.clone(),
            temperature: ai.temperature,
            batch_size: ai.batch_size.max(1) as usize,
            values_only: ai.values_only,
            verify: ai.verify,
            verify_model: ai.verify_model.clone(),
            instructions: None,
        }
    }
}

/// A batch's translations.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BatchTranslation {
    /// Every key of the batch, in its order, with its translation.
    pub translations: IndexMap<String, String>,
    /// Tokens and cost of the requests, when reported.
    pub usage: Option<Usage>,
}

/// Translates one batch of `entries` (key to source text) into `target_language`, then
/// verifies it if `options.verify`. Fails when the answer is not JSON or leaves keys out.
pub fn translate_batch(
    chat: &dyn Chat,
    options: &TranslateOptions,
    target_language: &str,
    entries: &IndexMap<String, String>,
) -> Result<BatchTranslation, Error> {
    if entries.is_empty() {
        return Ok(BatchTranslation::default());
    }
    let request = ChatRequest {
        model: options.model.clone(),
        temperature: options.temperature,
        messages: vec![
            Message::system(prompts::translation_system(options.values_only)),
            Message::user(prompts::translation_user(
                entries,
                &options.source_language,
                target_language,
                options.values_only,
                options.instructions.as_deref(),
            )),
        ],
        json: true,
    };
    let response = chat.complete(&request)?;
    let mut translations = if options.values_only {
        parse_values(&response.content, entries)?
    } else {
        parse_keyed(&response.content, entries, "Translation")?
    };
    let mut usage = response.usage;

    if options.verify {
        let request = ChatRequest {
            model: options.verify_model.clone().unwrap_or_else(|| options.model.clone()),
            temperature: 0.0,
            messages: vec![
                Message::system(prompts::VERIFICATION_SYSTEM),
                Message::user(prompts::verification_user(entries, &translations, &options.source_language, target_language)),
            ],
            json: true,
        };
        let response = chat.complete(&request)?;
        translations = parse_keyed(&response.content, entries, "Verification")?;
        usage = Usage::merge(usage, response.usage);
    }
    Ok(BatchTranslation { translations, usage })
}

/// Reads a `{ key: translation }` answer: every key of `entries` must be there.
fn parse_keyed(raw: &str, entries: &IndexMap<String, String>, label: &'static str) -> Result<IndexMap<String, String>, Error> {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(raw) else {
        return Err(Error::InvalidJson { label, raw: raw.to_owned() });
    };
    let missing: Vec<String> = entries.keys().filter(|key| !object.contains_key(*key)).cloned().collect();
    if !missing.is_empty() {
        return Err(Error::IncompleteKeys { label, missing, total: entries.len() });
    }
    Ok(entries.keys().map(|key| (key.clone(), text(&object[key]))).collect())
}

/// Reads a values-only answer, `{"items": [...]}` or a bare array, with one value per entry.
fn parse_values(raw: &str, entries: &IndexMap<String, String>) -> Result<IndexMap<String, String>, Error> {
    let parsed: Value = serde_json::from_str(raw).map_err(|_| Error::InvalidJson { label: "Translation", raw: raw.to_owned() })?;
    let items = match &parsed {
        Value::Array(items) => Some(items),
        Value::Object(object) => object.get("items").and_then(Value::as_array),
        _ => None,
    };
    match items {
        Some(items) if items.len() == entries.len() => Ok(entries.keys().cloned().zip(items.iter().map(text)).collect()),
        _ => Err(Error::IncompleteValues { expected: entries.len(), received: items.map(Vec::len) }),
    }
}

/// A JSON value as a translation: strings as they are, `null` as empty, the rest as JSON.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A file to translate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateJob {
    /// The file's language.
    pub language: String,
    /// The file, as shown in progress and used as the checkpoint's key: its path.
    pub file: String,
    /// The keys to translate, with their source text: see [`entries_to_translate`].
    pub entries: IndexMap<String, String>,
}

/// A file's progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProgress {
    /// The file's language.
    pub language: String,
    /// The file.
    pub file: String,
    /// Keys translated so far, including those restored from the checkpoint.
    pub translated_keys: usize,
    /// Keys to translate.
    pub total_keys: usize,
}

/// What a translate run reports while it moves through files and batches.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress<'a> {
    /// Before the first request, with every file.
    Start {
        /// Every file of the run.
        files: Vec<FileProgress>,
    },
    /// A file's first batch is about to be sent.
    FileStart {
        /// The file.
        file: FileProgress,
    },
    /// A batch of the file was translated.
    FileProgress {
        /// The file.
        file: FileProgress,
    },
    /// Every batch of the file was translated: its catalog can be written now.
    FileComplete {
        /// The file.
        file: FileProgress,
        /// Its translations.
        result: &'a JobResult,
    },
    /// Every file was translated.
    Complete {
        /// Every file of the run.
        files: Vec<FileProgress>,
    },
}

/// A translated file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobResult {
    /// The file's language.
    pub language: String,
    /// The file.
    pub file: String,
    /// The translated keys, in the job's order, including those restored from the checkpoint.
    pub translations: IndexMap<String, String>,
    /// Keys the job had to translate.
    pub total_keys: usize,
    /// Tokens and cost of this run's requests for the file, when reported.
    pub usage: Option<Usage>,
}

/// Translates every job, batch by batch. With a checkpoint, the keys it already holds for a
/// file are reused (when the file still has the same number of keys to translate), every batch
/// is saved as soon as it is translated, and the checkpoint is deleted once all files are done.
/// The first failed batch stops the run; what was saved lets the next run resume.
pub fn translate(
    chat: &dyn Chat,
    options: &TranslateOptions,
    jobs: &[TranslateJob],
    mut checkpoint: Option<&mut Checkpoint>,
    on_progress: &mut dyn FnMut(&Progress<'_>),
) -> Result<Vec<JobResult>, Error> {
    let mut results: Vec<JobResult> = jobs
        .iter()
        .map(|job| {
            let saved = checkpoint.as_ref().and_then(|checkpoint| checkpoint.data.files.get(&job.file));
            let translations = match saved {
                Some(saved) if saved.total_keys == job.entries.len() => {
                    job.entries.keys().filter_map(|key| saved.translations.get(key).map(|value| (key.clone(), value.clone()))).collect()
                }
                _ => IndexMap::new(),
            };
            JobResult { language: job.language.clone(), file: job.file.clone(), translations, total_keys: job.entries.len(), usage: None }
        })
        .collect();

    if let Some(checkpoint) = checkpoint.as_deref_mut() {
        let files = results
            .iter()
            .map(|result| {
                let completed = checkpoint.data.files.get(&result.file).is_some_and(|file| file.completed)
                    && result.translations.len() == result.total_keys;
                (result.file.clone(), checkpoint_file(result, completed))
            })
            .collect();
        checkpoint.data.files = files;
        checkpoint.save()?;
    }

    on_progress(&Progress::Start { files: results.iter().map(progress).collect() });
    let batch_size = options.batch_size.max(1);
    for (job, result) in jobs.iter().zip(results.iter_mut()) {
        on_progress(&Progress::FileStart { file: progress(result) });
        let pending: Vec<&String> = job.entries.keys().filter(|key| !result.translations.contains_key(*key)).collect();
        for keys in pending.chunks(batch_size) {
            let batch: IndexMap<String, String> = keys.iter().map(|key| ((*key).clone(), job.entries[*key].clone())).collect();
            let translated = translate_batch(chat, options, &job.language, &batch)?;
            result.translations.extend(translated.translations);
            result.usage = Usage::merge(result.usage, translated.usage);
            // Keep the job's key order whatever the order batches completed in.
            result.translations.sort_by_cached_key(|key, _| job.entries.get_index_of(key));
            if let Some(checkpoint) = checkpoint.as_deref_mut() {
                checkpoint.data.files.insert(result.file.clone(), checkpoint_file(result, false));
                checkpoint.save()?;
            }
            on_progress(&Progress::FileProgress { file: progress(result) });
        }
        if let Some(checkpoint) = checkpoint.as_deref_mut() {
            checkpoint.data.files.insert(result.file.clone(), checkpoint_file(result, true));
            checkpoint.save()?;
        }
        on_progress(&Progress::FileComplete { file: progress(result), result });
    }
    on_progress(&Progress::Complete { files: results.iter().map(progress).collect() });
    if let Some(checkpoint) = checkpoint {
        checkpoint.clear()?;
    }
    Ok(results)
}

fn progress(result: &JobResult) -> FileProgress {
    FileProgress {
        language: result.language.clone(),
        file: result.file.clone(),
        translated_keys: result.translations.len(),
        total_keys: result.total_keys,
    }
}

fn checkpoint_file(result: &JobResult, completed: bool) -> CheckpointFile {
    CheckpointFile {
        language: result.language.clone(),
        file: result.file.clone(),
        total_keys: result.total_keys,
        translations: result.translations.clone(),
        completed,
    }
}

/// The entries of a target file to translate: every key of the `reference` (the default
/// language's flat catalog), with its source text, that the `target` lacks or leaves blank;
/// every key when `only_missing` is false.
pub fn entries_to_translate(
    reference: &IndexMap<String, String>,
    target: &IndexMap<String, String>,
    only_missing: bool,
) -> IndexMap<String, String> {
    reference
        .iter()
        .filter(|(key, _)| !only_missing || target.get(*key).is_none_or(|value| value.trim().is_empty()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// What pairs a target file with its default-language file: `__single__` for one file per
/// language (`messages/fr.json`), else the path after the language's directory
/// (`common.json` for `messages/fr/common.json`), else the file name.
pub fn reference_signature(path: &Path, language: &str) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|part| !part.is_empty()).collect();
    let basename = parts.last().copied().unwrap_or(&normalized);
    if basename.strip_suffix(".json").unwrap_or(basename) == language {
        return "__single__".to_owned();
    }
    match parts[..parts.len().saturating_sub(1)].iter().rposition(|part| *part == language) {
        Some(index) => parts[index + 1..].join("/"),
        None => basename.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::checkpoint::CHECKPOINT_FILE;
    use crate::testing::FakeChat;

    fn map(pairs: &[(&str, &str)]) -> IndexMap<String, String> {
        pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    fn options() -> TranslateOptions {
        TranslateOptions::from_config(&Ai { batch_size: 1, ..Ai::default() }, "en")
    }

    /// Answers a translation prompt by appending " translated" to every source value.
    fn translating_chat() -> FakeChat<'static> {
        FakeChat::new(|request| {
            let prompt = &request.messages[1].content;
            let start = prompt.find("\n\n").unwrap() + 2;
            Ok(match serde_json::from_str::<Value>(&prompt[start..]).unwrap() {
                Value::Object(object) => {
                    let translated: serde_json::Map<String, Value> = object
                        .into_iter()
                        .map(|(key, value)| (key, Value::String(format!("{} translated", value.as_str().unwrap()))))
                        .collect();
                    Value::Object(translated).to_string()
                }
                Value::Array(items) => {
                    let items: Vec<String> = items.iter().map(|value| format!("{} translated", value.as_str().unwrap())).collect();
                    serde_json::json!({ "items": items }).to_string()
                }
                _ => unreachable!(),
            })
        })
    }

    #[test]
    fn emits_per_file_progress_events_with_translated_and_total_key_counts() {
        let reference = map(&[("hello", "Hello"), ("bye", "Goodbye")]);
        let target = map(&[("hello", "Bonjour")]);
        let jobs = [TranslateJob {
            language: "fr".into(),
            file: "messages/fr/common.json".into(),
            entries: entries_to_translate(&reference, &target, true),
        }];
        let mut events = Vec::new();
        let results = translate(&translating_chat(), &options(), &jobs, None, &mut |event| {
            events.push(match event {
                Progress::Start { files } => format!("start {}/{}", files[0].translated_keys, files[0].total_keys),
                Progress::FileStart { file } => format!("file-start {}", file.file),
                Progress::FileProgress { file } => format!("file-progress {}/{}", file.translated_keys, file.total_keys),
                Progress::FileComplete { file, result } => format!("file-complete {} {:?}", file.translated_keys, result.translations),
                Progress::Complete { files } => format!("complete {}/{}", files[0].translated_keys, files[0].total_keys),
            });
        })
        .unwrap();
        assert_eq!(
            events,
            [
                "start 0/1",
                "file-start messages/fr/common.json",
                "file-progress 1/1",
                r#"file-complete 1 {"bye": "Goodbye translated"}"#,
                "complete 1/1"
            ]
        );
        assert_eq!(results[0].translations, map(&[("bye", "Goodbye translated")]));
    }

    #[test]
    fn saves_completed_batches_and_resumes_from_checkpoint_after_a_failed_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CHECKPOINT_FILE);
        let jobs = [TranslateJob {
            language: "fr".into(),
            file: "messages/fr.json".into(),
            entries: map(&[("one", "One"), ("two", "Two"), ("three", "Three")]),
        }];

        let calls = Cell::new(0);
        let inner = translating_chat();
        let failing = FakeChat::new(move |request| {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                return Err(Error::Http { provider: "openai", status: 400, message: "simulated provider failure".into() });
            }
            crate::chat::Chat::complete(&inner, request).map(|response| response.content)
        });
        let mut checkpoint = Checkpoint::new(&path, "same-command");
        let error = translate(&failing, &options(), &jobs, Some(&mut checkpoint), &mut |_| {}).unwrap_err();
        assert!(error.to_string().contains("simulated provider failure"));
        assert!(std::fs::read_to_string(&path).unwrap().contains(r#""one": "One translated""#));
        assert_eq!(Checkpoint::summary(&path).unwrap().translated_keys, 1);

        let chat = translating_chat();
        let mut checkpoint = Checkpoint::resume(&path, "same-command").unwrap();
        let results = translate(&chat, &options(), &jobs, Some(&mut checkpoint), &mut |_| {}).unwrap();
        assert_eq!(chat.requests().len(), 2);
        assert!(!path.exists());
        assert_eq!(results[0].translations, map(&[("one", "One translated"), ("two", "Two translated"), ("three", "Three translated")]));
    }

    #[test]
    fn translates_only_the_jobs_given() {
        let chat = translating_chat();
        let jobs = [TranslateJob { language: "de".into(), file: "messages/de/common.json".into(), entries: map(&[("hello", "Hello")]) }];
        let results = translate(&chat, &TranslateOptions { batch_size: 10, ..options() }, &jobs, None, &mut |_| {}).unwrap();
        assert!(chat.requests()[0].messages[1].content.contains("to \"de\""));
        assert_eq!(results.iter().map(|result| result.file.as_str()).collect::<Vec<_>>(), ["messages/de/common.json"]);
    }

    #[test]
    fn batches_keys_and_sends_the_configured_model_and_temperature() {
        let chat = translating_chat();
        let entries = map(&[("a", "A"), ("b", "B"), ("c", "C")]);
        let jobs = [TranslateJob { language: "fr".into(), file: "fr.json".into(), entries }];
        let options = TranslateOptions { batch_size: 2, model: "m1".into(), temperature: 0.3, ..options() };
        translate(&chat, &options, &jobs, None, &mut |_| {}).unwrap();
        let requests = chat.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| request.model == "m1" && request.temperature == 0.3 && request.json));
        assert!(requests[1].messages[1].content.contains("\"c\": \"C\""));
    }

    #[test]
    fn values_only_mode_maps_answers_back_by_position() {
        let chat = translating_chat();
        let options = TranslateOptions { values_only: true, ..options() };
        let entries = map(&[("x.title", "Title"), ("x.body", "Body")]);
        let batch = translate_batch(&chat, &options, "fr", &entries).unwrap();
        assert_eq!(batch.translations, map(&[("x.title", "Title translated"), ("x.body", "Body translated")]));
        let request = &chat.requests()[0];
        assert!(request.messages[0].content.contains("\"items\" array"));
        assert!(!request.messages[1].content.contains("x.title"));

        let short = FakeChat::new(|_| Ok(r#"{"items":["only one"]}"#.into()));
        let error = translate_batch(&short, &options, "fr", &entries).unwrap_err();
        assert!(matches!(error, Error::IncompleteValues { expected: 2, received: Some(1) }));
        let bare = FakeChat::new(|_| Ok(r#"["un", "deux"]"#.into()));
        assert_eq!(translate_batch(&bare, &options, "fr", &entries).unwrap().translations["x.body"], "deux");
    }

    #[test]
    fn verification_pass_uses_its_model_at_temperature_zero() {
        let chat = FakeChat::new(|request| {
            Ok(if request.messages[0].content.starts_with("You are a senior localization reviewer") {
                r#"{"greeting":"Bonjour {name}"}"#.into()
            } else {
                r#"{"greeting":"Salut {nom}"}"#.into()
            })
        });
        let options = TranslateOptions { verify: true, verify_model: Some("checker".into()), temperature: 0.7, ..options() };
        let batch = translate_batch(&chat, &options, "fr", &map(&[("greeting", "Hello {name}")])).unwrap();
        assert_eq!(batch.translations["greeting"], "Bonjour {name}");
        let requests = chat.requests();
        assert_eq!((requests[1].model.as_str(), requests[1].temperature), ("checker", 0.0));
        assert!(requests[1].messages[1].content.contains("Candidate translations:\n{\n  \"greeting\": \"Salut {nom}\"\n}"));
    }

    #[test]
    fn rejects_invalid_or_incomplete_answers() {
        let entries = map(&[("a", "A"), ("b", "B")]);
        let invalid = FakeChat::new(|_| Ok("Sure! Here it is".into()));
        assert!(matches!(translate_batch(&invalid, &options(), "fr", &entries), Err(Error::InvalidJson { label: "Translation", .. })));
        let partial = FakeChat::new(|_| Ok(r#"{"a":"A fr","c":"?"}"#.into()));
        match translate_batch(&partial, &options(), "fr", &entries) {
            Err(Error::IncompleteKeys { missing, total: 2, .. }) => assert_eq!(missing, ["b"]),
            other => panic!("unexpected {other:?}"),
        }
        let odd = FakeChat::new(|_| Ok(r#"{"a":null,"b":3}"#.into()));
        assert_eq!(translate_batch(&odd, &options(), "fr", &entries).unwrap().translations, map(&[("a", ""), ("b", "3")]));
    }

    #[test]
    fn selects_missing_entries_and_pairs_files() {
        let reference = map(&[("a", "A"), ("b", "B"), ("c", "C")]);
        let target = map(&[("a", "A fr"), ("b", "  ")]);
        assert_eq!(entries_to_translate(&reference, &target, true), map(&[("b", "B"), ("c", "C")]));
        assert_eq!(entries_to_translate(&reference, &target, false).len(), 3);
        assert_eq!(reference_signature(Path::new("/p/messages/fr.json"), "fr"), "__single__");
        assert_eq!(reference_signature(Path::new("/p/messages/fr/auth/login.json"), "fr"), "auth/login.json");
        assert_eq!(reference_signature(Path::new(r"C:\p\fr\common.json"), "fr"), "common.json");
        assert_eq!(reference_signature(Path::new("/p/locales/common.fr.json"), "fr"), "common.fr.json");
    }
}
