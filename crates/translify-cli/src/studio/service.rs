// Sample translations, not English. cspell:ignore Allez Bonjour Salut
//! The studio's data: the project's catalogs grouped by logical file, their entries, edits that
//! keep each file's formatting, and AI suggestions.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, bail};
use indexmap::IndexMap;
use serde::Serialize;
use translify_ai::{Chat, HttpChat, RateLimits, TranslateOptions, Usage, translate_batch};
use translify_config::{Ai, Config};
use translify_core::catalog::{self, CatalogFile};

/// The most suggestions one request may ask for.
pub const MAX_SUGGESTIONS: usize = 10;

/// What the page shows of the project, as `GET /api/meta` returns it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    /// The default language: the source of translations.
    pub default_language: String,
    /// Every language with a catalog, sorted.
    pub languages: Vec<String>,
    /// The logical files, sorted by id.
    pub groups: Vec<Group>,
    /// The AI settings.
    pub ai: AiStatus,
}

/// One logical file: the catalogs of every language that hold the same keys, such as
/// `messages/en/auth.json` and `messages/fr/auth.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    /// The path without its language: `messages/auth.json`, or `messages/index.json` for
    /// `messages/en.json`.
    pub id: String,
    /// The id without `.json` and `/index`.
    pub label: String,
    /// Each language's file, relative to the project root.
    pub files: IndexMap<String, String>,
}

/// The AI settings shown to the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AiStatus {
    /// Whether the API key was found when the studio started.
    pub enabled: bool,
    /// `openai`, `openrouter`, or the host of `ai.base_url`.
    pub provider: String,
    /// The model.
    pub model: String,
}

/// One key of a logical file in the default language and in another one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// The dot key.
    pub key: String,
    /// The default language's text, or `""`.
    pub source: String,
    /// The other language's text, or `""`.
    pub target: String,
    /// Whether the other language's text is missing or empty.
    pub missing: bool,
}

/// A text to translate, with the number of suggestions wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateInput {
    /// The text.
    pub text: String,
    /// Its language.
    pub source_language: String,
    /// The language to translate it into.
    pub target_language: String,
    /// How many suggestions, from 1 to [`MAX_SUGGESTIONS`].
    pub suggestions: usize,
    /// A translation to start from: the suggestions are alternatives to it.
    pub candidate: Option<String>,
}

/// The suggestions of a translation, as `POST /api/translate` returns them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TranslateResult {
    /// The suggestions, in order.
    pub translations: Vec<String>,
    /// The provider's name.
    pub provider: String,
    /// Tokens and cost, when the provider reports them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// A project opened in the studio. The catalogs are found once; their content is read again
/// for every request, so that edits made elsewhere show up.
pub struct Studio {
    root: PathBuf,
    ai: Ai,
    metadata: Metadata,
    chat: Option<Box<dyn Chat + Send + Sync>>,
    writing: Mutex<()>,
}

impl fmt::Debug for Studio {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Studio").field("root", &self.root).field("metadata", &self.metadata).finish_non_exhaustive()
    }
}

impl Studio {
    /// Finds and checks the catalogs of the project at `root`.
    pub fn new(root: &Path, config: &Config) -> anyhow::Result<Self> {
        let files = catalog::load(root, &config.translations)?;
        let groups = group_files(files.iter().map(|file| (file.relative.as_str(), file.language.as_str())));
        let mut languages: Vec<String> = Vec::new();
        for file in &files {
            if !languages.contains(&file.language) {
                languages.push(file.language.clone());
            }
        }
        languages.sort_by(|a, b| catalog::locale_compare(a, b));
        let ai = config.ai.clone();
        let metadata = Metadata {
            default_language: config.translations.default_language.clone(),
            languages,
            groups,
            ai: AiStatus {
                enabled: HttpChat::from_config(root, &ai).is_ok(),
                provider: ai.provider_name().to_owned(),
                model: ai.model.clone(),
            },
        };
        Ok(Self { root: root.to_path_buf(), ai, metadata, chat: None, writing: Mutex::new(()) })
    }

    /// Uses `chat` for AI suggestions instead of the configured provider.
    pub fn with_chat(mut self, chat: impl Chat + Send + Sync + 'static) -> Self {
        self.chat = Some(Box::new(chat));
        self
    }

    /// What the page shows of the project.
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// The keys of a logical file in the default language and `language`, sorted.
    pub fn entries(&self, group: &str, language: &str) -> anyhow::Result<Vec<Entry>> {
        let group = self.group(group)?;
        let source = self.read_flat(group.files.get(&self.metadata.default_language))?;
        let target = self.read_flat(group.files.get(language))?;
        let mut keys: Vec<&String> = source.keys().chain(target.keys().filter(|key| !source.contains_key(*key))).collect();
        keys.sort_by(|a, b| catalog::locale_compare(a, b));
        Ok(keys
            .into_iter()
            .map(|key| {
                let target = target.get(key).cloned().unwrap_or_default();
                Entry { key: key.clone(), source: source.get(key).cloned().unwrap_or_default(), missing: target.is_empty(), target }
            })
            .collect())
    }

    /// Sets the text of a key in a language's file of a logical file. The key must be in the
    /// default language's file or in that file. Only the value changes; the rest of the file
    /// keeps its bytes.
    pub fn update(&self, group: &str, language: &str, key: &str, value: &str) -> anyhow::Result<()> {
        let group = self.group(group)?;
        let Some(relative) = group.files.get(language) else { bail!("No {language} file exists for {}", group.id) };
        if key.trim().is_empty() {
            bail!("Translation key cannot be empty");
        }
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let source = self.read_flat(group.files.get(&self.metadata.default_language))?;
        let file = self.read(relative)?;
        if !source.contains_key(key) && !file.flat().contains_key(key) {
            bail!("Unknown translation key: {key}");
        }
        let set = catalog::set_values(&file.text, &file.style(), &[(key.to_owned(), value.to_owned())])
            .with_context(|| format!("cannot update {relative}"))?;
        if !set.conflicts.is_empty() {
            bail!("Cannot set {key} in {relative}: it holds an object, or one of its parents holds a text");
        }
        if set.text != file.text {
            std::fs::write(&file.path, set.text).with_context(|| format!("cannot write {relative}"))?;
        }
        Ok(())
    }

    /// Translates a text with the configured AI model, as one or more suggestions.
    pub fn translate(&self, input: &TranslateInput) -> anyhow::Result<TranslateResult> {
        let count = input.suggestions;
        if !(1..=MAX_SUGGESTIONS).contains(&count) {
            bail!("Suggestion count must be between 1 and {MAX_SUGGESTIONS}");
        }
        if input.text.trim().is_empty() {
            bail!("Text cannot be empty");
        }
        if input.source_language == input.target_language {
            bail!("Source and target languages must differ");
        }

        let entries: IndexMap<String, String> = (1..=count).map(|index| (format!("suggestion_{index}"), input.text.clone())).collect();
        let mut options = TranslateOptions::from_config(&self.ai, &input.source_language);
        options.values_only = false;
        options.instructions = match input.candidate.as_deref().map(str::trim) {
            Some(candidate) if !candidate.is_empty() => {
                Some(format!("Use \"{candidate}\" as a starting point and produce distinct, natural alternatives."))
            }
            _ if count > 1 => Some("Produce distinct, natural alternatives for every entry.".to_owned()),
            _ => None,
        };

        let batch = match &self.chat {
            Some(chat) => translate_batch(chat.as_ref(), &options, &input.target_language, &entries)?,
            None => {
                // The page waits for this answer: it is told when a limit resets rather than left
                // waiting for hours, even with `ai.wait_on_rate_limit`.
                let chat =
                    HttpChat::from_config(&self.root, &self.ai)?.on_retry(crate::report::retry).with_rate_limits(RateLimits::default());
                translate_batch(&chat, &options, &input.target_language, &entries)?
            }
        };
        Ok(TranslateResult {
            translations: entries.keys().map(|key| batch.translations.get(key).cloned().unwrap_or_default()).collect(),
            provider: self.ai.provider_name().to_owned(),
            usage: batch.usage,
        })
    }

    fn group(&self, id: &str) -> anyhow::Result<&Group> {
        self.metadata.groups.iter().find(|group| group.id == id).with_context(|| format!("Unknown translation file group: {id}"))
    }

    /// Reads one of the catalogs found at start: the page names a group and a language, never a
    /// path, so nothing outside them can be read or written.
    fn read(&self, relative: &str) -> anyhow::Result<CatalogFile> {
        let path = self.root.join(relative);
        let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {relative}"))?;
        Ok(CatalogFile::parse(&self.root, relative, text)?)
    }

    fn read_flat(&self, relative: Option<&String>) -> anyhow::Result<IndexMap<String, String>> {
        relative.map_or_else(|| Ok(IndexMap::new()), |relative| Ok(self.read(relative)?.flat()))
    }
}

/// Groups catalogs, given as relative path and language, into logical files: one per path
/// without its language.
pub fn group_files<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Group> {
    let mut groups: IndexMap<String, Group> = IndexMap::new();
    for (relative, language) in files {
        let id = logical_id(relative, language);
        let group = groups.entry(id.clone()).or_insert_with(|| {
            let label = strip_suffix_ignore_case(&id, ".json");
            Group { label: strip_suffix_ignore_case(label, "/index").to_owned(), id, files: IndexMap::new() }
        });
        group.files.insert(language.to_owned(), relative.to_owned());
    }
    let mut groups: Vec<Group> = groups.into_values().collect();
    groups.sort_by(|a, b| catalog::locale_compare(&a.id, &b.id));
    groups
}

/// A catalog's path without its language: the first directory named after it is dropped, or
/// a file named after it becomes `index.json`.
fn logical_id(relative: &str, language: &str) -> String {
    let mut parts: Vec<&str> = relative.split('/').collect();
    if let Some(position) = parts.iter().position(|part| part.eq_ignore_ascii_case(language)) {
        parts.remove(position);
    } else if let Some(last) = parts.last_mut()
        && strip_suffix_ignore_case(last, ".json").eq_ignore_ascii_case(language)
    {
        *last = "index.json";
    }
    parts.join("/")
}

fn strip_suffix_ignore_case<'a>(text: &'a str, suffix: &str) -> &'a str {
    match text.len().checked_sub(suffix.len()) {
        Some(split) if text.is_char_boundary(split) && text[split..].eq_ignore_ascii_case(suffix) => &text[..split],
        _ => text,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs;
    use std::sync::Arc;

    use translify_ai::{ChatRequest, ChatResponse, Error};
    use translify_config::Provider;

    use super::*;

    /// A chat that records its requests and answers with three suggestions.
    #[derive(Clone, Default)]
    struct Suggestions(Arc<Mutex<Vec<ChatRequest>>>);

    impl Chat for Suggestions {
        fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error> {
            self.0.lock().unwrap().push(request.clone());
            Ok(ChatResponse {
                content: r#"{"suggestion_1": "Suggestion 1", "suggestion_2": "Suggestion 2", "suggestion_3": "Suggestion 3"}"#.into(),
                usage: Some(Usage { prompt_tokens: Some(12), completion_tokens: Some(8), total_tokens: Some(20), cost_usd: Some(0.0002) }),
            })
        }
    }

    fn config(files: &[&str]) -> Config {
        let mut config = Config::default();
        config.translations.default_language = "en".into();
        config.translations.files = files.iter().map(|file| (*file).to_owned()).collect();
        config.ai.provider = Provider::OpenRouter;
        config.ai.model = "test-model".into();
        config.ai.api_key_env = Some("TRANSLIFY_STUDIO_TEST_UNSET_KEY".into());
        config
    }

    pub(crate) fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        dir
    }

    pub(crate) fn studio(dir: &tempfile::TempDir) -> Studio {
        Studio::new(dir.path(), &config(&["messages/**/*.json"])).unwrap()
    }

    #[test]
    fn groups_equivalent_locale_files_into_one_sidebar_item() {
        let groups = group_files([
            ("messages/en/common.json", "en"),
            ("messages/fr/common.json", "fr"),
            ("messages/en/auth.json", "en"),
            ("messages/fr/auth.json", "fr"),
        ]);
        assert_eq!(groups.iter().map(|group| group.id.as_str()).collect::<Vec<_>>(), ["messages/auth.json", "messages/common.json"]);
        assert_eq!(groups[1].label, "messages/common");
        assert_eq!(
            groups[1].files,
            IndexMap::from([
                ("en".to_owned(), "messages/en/common.json".to_owned()),
                ("fr".to_owned(), "messages/fr/common.json".to_owned())
            ])
        );

        let groups = group_files([("messages/en.json", "en"), ("messages/pt-BR.JSON", "pt-BR")]);
        assert_eq!(groups.len(), 1);
        assert_eq!((groups[0].id.as_str(), groups[0].label.as_str()), ("messages/index.json", "messages"));
    }

    #[test]
    fn reads_aligned_entries_and_surgically_updates_one_value() {
        let dir = project(&[
            ("messages/en/common.json", "{\n    \"home\": { \"title\": \"Hello\", \"cta\": \"Go\" }\n}\n"),
            ("messages/fr/common.json", "{\n    \"home\": { \"title\": \"Bonjour\" }\n}\n"),
        ]);
        let studio = studio(&dir);
        let metadata = studio.metadata();
        assert_eq!(metadata.languages, ["en", "fr"]);
        assert_eq!(metadata.ai, AiStatus { enabled: false, provider: "openrouter".into(), model: "test-model".into() });
        let group = metadata.groups[0].id.clone();
        assert_eq!(
            studio.entries(&group, "fr").unwrap(),
            [
                Entry { key: "home.cta".into(), source: "Go".into(), target: String::new(), missing: true },
                Entry { key: "home.title".into(), source: "Hello".into(), target: "Bonjour".into(), missing: false },
            ]
        );

        studio.update(&group, "fr", "home.title", "Salut").unwrap();
        let french = dir.path().join("messages/fr/common.json");
        assert_eq!(fs::read_to_string(&french).unwrap(), "{\n    \"home\": { \"title\": \"Salut\" }\n}\n");

        studio.update(&group, "fr", "home.cta", "Allez").unwrap();
        assert_eq!(fs::read_to_string(&french).unwrap(), "{\n    \"home\": { \"title\": \"Salut\", \"cta\": \"Allez\" }\n}\n");
        assert!(!studio.entries(&group, "fr").unwrap()[0].missing);
    }

    #[test]
    fn refuses_unknown_groups_languages_and_keys() {
        let dir = project(&[("messages/en.json", "{\"a\": \"A\", \"a.b\": \"B\"}"), ("messages/fr.json", "{\"a\": \"A\"}")]);
        let studio = studio(&dir);
        let group = "messages/index.json";
        let message = |error: anyhow::Error| format!("{error:#}");
        assert_eq!(message(studio.entries("../secret.json", "fr").unwrap_err()), "Unknown translation file group: ../secret.json");
        assert_eq!(message(studio.update(group, "de", "a", "x").unwrap_err()), "No de file exists for messages/index.json");
        assert_eq!(message(studio.update(group, "fr", " ", "x").unwrap_err()), "Translation key cannot be empty");
        assert_eq!(message(studio.update(group, "fr", "b", "x").unwrap_err()), "Unknown translation key: b");
        assert_eq!(fs::read_to_string(dir.path().join("messages/fr.json")).unwrap(), "{\"a\": \"A\"}");
        assert_eq!(
            message(studio.update(group, "fr", "a.b", "x").unwrap_err()),
            "Cannot set a.b in messages/fr.json: it holds an object, or one of its parents holds a text"
        );
    }

    #[test]
    fn returns_between_one_and_ten_suggestions_with_usage() {
        let dir = project(&[]);
        let chat = Suggestions::default();
        let studio = studio(&dir).with_chat(chat.clone());
        let input = TranslateInput {
            text: "Hello".into(),
            source_language: "en".into(),
            target_language: "fr".into(),
            suggestions: 3,
            candidate: Some("Bonjour".into()),
        };
        let result = studio.translate(&input).unwrap();
        assert_eq!(result.translations, ["Suggestion 1", "Suggestion 2", "Suggestion 3"]);
        assert_eq!(result.provider, "openrouter");
        assert_eq!(
            serde_json::to_value(&result).unwrap()["usage"],
            serde_json::json!({"promptTokens": 12, "completionTokens": 8, "totalTokens": 20, "costUsd": 0.0002})
        );
        let requests = chat.0.lock().unwrap();
        let prompt = &requests[0].messages[1].content;
        assert!(prompt.contains("from \"en\" to \"fr\""), "{prompt}");
        assert!(prompt.contains("Use \"Bonjour\" as a starting point"), "{prompt}");
        assert_eq!(requests[0].model, "test-model");
    }

    #[test]
    fn rejects_invalid_suggestion_counts_and_texts() {
        let dir = project(&[]);
        let studio = studio(&dir).with_chat(Suggestions::default());
        let input = |text: &str, target: &str, suggestions| TranslateInput {
            text: text.into(),
            source_language: "en".into(),
            target_language: target.into(),
            suggestions,
            candidate: None,
        };
        let message = |input| format!("{:#}", studio.translate(&input).unwrap_err());
        assert_eq!(message(input("Hello", "fr", 11)), "Suggestion count must be between 1 and 10");
        assert_eq!(message(input("Hello", "fr", 0)), "Suggestion count must be between 1 and 10");
        assert_eq!(message(input("  ", "fr", 1)), "Text cannot be empty");
        assert_eq!(message(input("Hello", "en", 1)), "Source and target languages must differ");
    }

    #[test]
    fn says_which_variable_holds_the_missing_api_key() {
        let dir = project(&[]);
        let studio = studio(&dir);
        let input = TranslateInput {
            text: "Hello".into(),
            source_language: "en".into(),
            target_language: "fr".into(),
            suggestions: 1,
            candidate: None,
        };
        let message = format!("{:#}", studio.translate(&input).unwrap_err());
        assert!(message.contains("TRANSLIFY_STUDIO_TEST_UNSET_KEY"), "{message}");
        assert!(message.contains("API key is missing"), "{message}");
    }
}
