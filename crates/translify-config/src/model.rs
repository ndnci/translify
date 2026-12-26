//! The structure of `.translify/config.yml`. Every field has a default, so an empty file is a
//! valid configuration; unknown fields are errors.

use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A Translify project's configuration.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// The source files to scan for translation keys and hardcoded text.
    pub source: Source,
    /// The translation catalogs.
    pub translations: Translations,
    /// How the application runtime maps locales to URLs.
    pub routing: Routing,
    /// Options of the application runtime.
    pub runtime: Runtime,
    /// How translation calls are recognized in source files.
    pub extraction: Extraction,
    /// Files to leave out of hardcoded-text detection.
    pub detection: Detection,
    /// The AI model used by `translate` and `review`.
    pub ai: Ai,
}

/// The source files to scan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Source {
    /// Glob patterns of the files to scan, relative to the project.
    pub include: Vec<String>,
    /// Glob patterns of the files to leave out.
    pub exclude: Vec<String>,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            include: strings(&["src/**/*.{ts,tsx,js,jsx}", "app/**/*.{ts,tsx,js,jsx}"]),
            exclude: strings(&[
                "**/*.test.*",
                "**/*.spec.*",
                "**/*.stories.*",
                "**/node_modules/**",
                "**/dist/**",
                "**/build/**",
                "**/.next/**",
                "**/.turbo/**",
            ]),
        }
    }
}

/// The translation catalogs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Translations {
    /// BCP 47 tag of the reference language, the source of truth for every other one.
    pub default_language: String,
    /// Glob patterns of the JSON catalogs: one file per language (`messages/en.json`) or one
    /// directory per language (`messages/en/auth.json`).
    pub files: Vec<String>,
    /// How `split-translations` and new keys distribute keys between the files of a language.
    pub split: Split,
}

impl Default for Translations {
    fn default() -> Self {
        Self {
            default_language: "en".into(),
            files: strings(&["messages/**/*.json", "locales/**/*.json", "i18n/**/*.json"]),
            split: Split::default(),
        }
    }
}

/// How keys are distributed between the files of a language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Split {
    /// Dot-key depth of the default grouping: 1 puts `auth.login.title` in `auth.json`.
    #[schemars(range(min = 1))]
    pub depth: u32,
    /// Custom groups. A name alone (`tools`) is short for `{ name: tools, match: [tools] }`.
    pub groups: Vec<SplitGroup>,
    /// What the matchers of the custom groups look at.
    pub group_match: GroupMatch,
    /// Path of a group's file, with `{language}` and `{group}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_pattern: Option<String>,
}

impl Default for Split {
    fn default() -> Self {
        Self { depth: 1, groups: Vec::new(), group_match: GroupMatch::Keys, output_pattern: None }
    }
}

/// A custom group of keys, written to its own file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SplitGroup {
    /// The group's name, also its only matcher.
    Name(String),
    /// A group with its own matchers.
    Group {
        /// File name without `.json`.
        name: String,
        /// Case-insensitive substrings or regular expressions.
        #[serde(default, rename = "match")]
        matches: Vec<String>,
    },
}

impl SplitGroup {
    /// The group's file name, without `.json`.
    pub fn name(&self) -> &str {
        match self {
            Self::Name(name) | Self::Group { name, .. } => name,
        }
    }

    /// The patterns that put a key in this group.
    pub fn matchers(&self) -> Vec<String> {
        match self {
            Self::Name(name) => vec![name.clone()],
            Self::Group { name, matches } if matches.is_empty() => vec![name.clone()],
            Self::Group { matches, .. } => matches.clone(),
        }
    }
}

/// What custom group matchers look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GroupMatch {
    /// The dot-keys.
    #[default]
    Keys,
    /// The values of the default language.
    Values,
    /// Both.
    Both,
}

/// How the application runtime maps locales to URLs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Routing {
    /// The locales the application serves.
    pub locales: Vec<String>,
    /// Whether URLs carry the locale always, except for the default one, or never.
    pub locale_prefix: LocalePrefix,
    /// Detect the locale from the cookie and the `Accept-Language` header.
    pub locale_detection: bool,
    /// The cookie that remembers a chosen locale, or `false` for none.
    pub locale_cookie: LocaleCookie,
    /// Internal paths mapped to one public path, or to one per locale.
    pub pathnames: IndexMap<String, Pathname>,
    /// The application's base path, such as `/shop`.
    pub base_path: String,
    /// Trailing slashes of the generated URLs.
    pub trailing_slash: TrailingSlash,
}

impl Default for Routing {
    fn default() -> Self {
        Self {
            locales: Vec::new(),
            locale_prefix: LocalePrefix::AsNeeded,
            locale_detection: true,
            locale_cookie: LocaleCookie::default(),
            pathnames: IndexMap::new(),
            base_path: String::new(),
            trailing_slash: TrailingSlash::Preserve,
        }
    }
}

/// Whether URLs carry the locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LocalePrefix {
    /// Every URL.
    Always,
    /// Every URL but those of the default locale.
    #[default]
    AsNeeded,
    /// No URL.
    Never,
}

/// Trailing slashes of the generated URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TrailingSlash {
    /// As written.
    #[default]
    Preserve,
    /// Always added.
    Always,
    /// Always removed.
    Never,
}

/// The locale cookie: its settings, or `false` for none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LocaleCookie {
    /// `false`: no cookie is read or written.
    Disabled(bool),
    /// The cookie's settings.
    Cookie(Cookie),
}

impl Default for LocaleCookie {
    fn default() -> Self {
        Self::Cookie(Cookie::default())
    }
}

/// The settings of the locale cookie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Cookie {
    /// The cookie's name.
    pub name: String,
    /// Its lifetime in seconds: a year by default.
    #[schemars(range(min = 1))]
    pub max_age: u64,
    /// Its `SameSite` attribute.
    pub same_site: SameSite,
    /// Its `Secure` attribute.
    pub secure: bool,
}

impl Default for Cookie {
    fn default() -> Self {
        Self { name: "translify_locale".into(), max_age: 31_536_000, same_site: SameSite::Lax, secure: false }
    }
}

/// The `SameSite` attribute of a cookie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SameSite {
    /// `Lax`.
    #[default]
    Lax,
    /// `Strict`.
    Strict,
    /// `None`.
    None,
}

/// One public path for every locale, or one per locale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Pathname {
    /// The same public path for every locale.
    Common(String),
    /// The public path of each locale.
    Localized(IndexMap<String, String>),
}

/// Options of the application runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Runtime {
    /// The initial locale, or `auto` to detect it.
    pub locale: String,
    /// What a missing message renders as.
    pub missing_message: MissingMessage,
    /// A fixed IANA time zone, so that server and browser render dates alike.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self { locale: "auto".into(), missing_message: MissingMessage::Key, time_zone: None }
    }
}

/// What a missing message renders as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MissingMessage {
    /// Its key.
    #[default]
    Key,
    /// Nothing.
    Empty,
    /// An error.
    Throw,
}

/// How translation calls are recognized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Extraction {
    /// Functions, or member expressions, whose first argument is a key: `t`, `i18n.t`.
    pub translation_functions: Vec<String>,
    /// Functions whose first argument, or `namespace` property, prefixes the keys of the
    /// function they return: `const t = useTranslations("Home")` makes `t("title")` the key
    /// `Home.title`.
    pub namespace_functions: Vec<String>,
    /// Words never reported as hardcoded text.
    pub ignored_words: Vec<String>,
    /// Regular expressions of strings never reported as hardcoded text.
    pub ignored_patterns: Vec<String>,
    /// More regular expressions, added to `ignored_patterns`.
    pub custom_regex_patterns: Vec<String>,
    /// Include comments in the reports.
    pub include_comments: bool,
}

impl Default for Extraction {
    fn default() -> Self {
        Self {
            translation_functions: strings(&["t", "i18n.t", "translate", "$t"]),
            namespace_functions: strings(&["useTranslations", "getTranslations"]),
            ignored_words: strings(&["OK", "API", "ID", "URL", "HTTP", "HTTPS"]),
            ignored_patterns: strings(&[r"^v\d+", r"^\d+(\.\d+)*$", "^[A-Z_]+$", "^https?://"]),
            custom_regex_patterns: Vec::new(),
            include_comments: false,
        }
    }
}

/// Files to leave out of hardcoded-text detection.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Detection {
    /// Files whose content contains one of these strings, such as generated files.
    pub ignore_files_containing: Vec<String>,
    /// Files whose path contains one of these strings.
    pub ignore_paths_containing: Vec<String>,
    /// Files whose name matches one of these regular expressions.
    pub ignore_filenames_matching: Vec<String>,
}

/// The AI provider and model used by `translate` and `review`: OpenAI, OpenRouter, or any
/// service with an OpenAI-compatible API. The API key is read from the environment (or a `.env`
/// file), never from this file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    /// The provider. With `base_url`, the API it is compatible with: `openai` for most.
    pub provider: Provider,
    /// The root of an OpenAI-compatible API to use instead of the provider's own, such as
    /// `http://localhost:11434/v1`: `/chat/completions` and `/models` are added to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// The model: `gpt-5.6-luna` with OpenAI, any slug of openrouter.ai/models with
    /// OpenRouter, such as `deepseek/deepseek-v4.1-flash`, any name the API of `base_url` knows.
    pub model: String,
    /// The environment variable holding the API key; by default `OPENAI_API_KEY` or
    /// `OPENROUTER_API_KEY`. With `base_url` there is no default: no key is sent without it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// Check the provider and the key before a run by listing the models (`/models`). Turn it
    /// off for a provider without that list, or a key not allowed to read it.
    pub check_models: bool,
    /// More fields of the JSON body of each request, such as `reasoning_effort: none`. The
    /// fields Translify needs cannot be set; `temperature` and `response_format` can only be
    /// `null`, to leave them out for a provider that refuses them.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub extra_body: Map<String, Value>,
    /// Sampling temperature: 0 gives the most consistent translations.
    #[schemars(range(min = 0.0, max = 2.0))]
    pub temperature: f64,
    /// Keys sent in one request.
    #[schemars(range(min = 1, max = 500))]
    pub batch_size: u32,
    /// Ask a second pass to check and correct each translated batch.
    pub verify: bool,
    /// The model of that second pass; by default `model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verify_model: Option<String>,
    /// Send only the source values, without their keys.
    pub values_only: bool,
    /// Seconds the provider has to finish answering one request. After that the request is made
    /// again; with its retries, it ends after three times as long, or five minutes if longer.
    #[schemars(range(min = 1, max = 1800))]
    pub request_timeout: u32,
    /// When the provider answers that a rate limit or a quota is reached (HTTP 429), wait until
    /// it resets and go on, even hours later, instead of stopping.
    pub wait_on_rate_limit: bool,
    /// With `wait_on_rate_limit`, the longest a request waits, in seconds, all its waits
    /// included. The run stops at once when the limit resets later than that.
    #[schemars(range(min = 1, max = 2_678_400))]
    pub max_rate_limit_wait: u32,
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            provider: Provider::OpenAi,
            base_url: None,
            model: "gpt-5.6-luna".into(),
            api_key_env: None,
            check_models: true,
            extra_body: Map::new(),
            temperature: 0.0,
            batch_size: 50,
            verify: false,
            verify_model: None,
            values_only: false,
            request_timeout: 180,
            wait_on_rate_limit: false,
            max_rate_limit_wait: 21_600,
        }
    }
}

impl Ai {
    /// The environment variable that holds the API key. `None` when no key is sent: with a
    /// `base_url`, the key of OpenAI or OpenRouter never goes elsewhere unless `api_key_env`
    /// names it.
    pub fn key_variable(&self) -> Option<&str> {
        match (&self.api_key_env, &self.base_url, self.provider) {
            (Some(variable), _, _) => Some(variable),
            (None, Some(_), _) => None,
            (None, None, Provider::OpenAi) => Some("OPENAI_API_KEY"),
            (None, None, Provider::OpenRouter) => Some("OPENROUTER_API_KEY"),
        }
    }

    /// The service's name in messages: the host of `base_url`, such as `localhost:11434`, or
    /// the provider's name.
    pub fn provider_name(&self) -> &str {
        match &self.base_url {
            Some(url) => {
                let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
                rest.split('/').next().unwrap_or(rest)
            }
            None => self.provider.name(),
        }
    }
}

/// An AI provider, or the API a `base_url` is compatible with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub enum Provider {
    /// api.openai.com.
    #[default]
    #[serde(rename = "openai")]
    OpenAi,
    /// openrouter.ai.
    #[serde(rename = "openrouter")]
    OpenRouter,
}

impl Provider {
    /// The name used in the configuration.
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
        }
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}
