// Sample French paths. cspell:ignore propos
//! Finding and reading `.translify/config.yml`.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{Config, LocaleCookie, SplitGroup};

/// The directory of Translify's own files in a project.
pub const DIR: &str = ".translify";
/// The configuration file, relative to the project.
pub const FILE: &str = ".translify/config.yml";
/// Where the JSON Schema of the configuration is published, for editors.
pub const SCHEMA_URL: &str = "https://ndnci.github.io/translify/schema/config.json";

/// Why a configuration could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
    /// The file is not valid YAML, or does not have the expected shape.
    #[error("{path}{location}: {message}")]
    Syntax {
        /// The file.
        path: PathBuf,
        /// `:line:column`, when known.
        location: Location,
        /// What is wrong.
        message: String,
    },
    /// The file has the right shape but values out of range.
    #[error("{path} is not valid:\n{}", problems.iter().map(|problem| format!("  - {problem}")).collect::<Vec<_>>().join("\n"))]
    Invalid {
        /// The file.
        path: PathBuf,
        /// Every problem.
        problems: Vec<Problem>,
    },
}

/// A position in a file, displayed as `:line:column`, or nothing when unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Location(pub Option<(usize, usize)>);

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some((line, column)) => write!(f, ":{line}:{column}"),
            None => Ok(()),
        }
    }
}

/// A value out of range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Dotted path of the value, such as `ai.batch_size`.
    pub path: String,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// The nearest directory, from `start` upwards, with a `.translify/config.yml`.
pub fn find_root(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|dir| dir.join(FILE).is_file()).map(Path::to_path_buf)
}

/// Reads and checks a configuration file. An empty file is the default configuration.
pub fn load(path: &Path) -> Result<Config, Error> {
    let text = fs::read_to_string(path).map_err(|source| Error::Read { path: path.to_path_buf(), source })?;
    parse(&text, path)
}

/// Parses and checks the text of a configuration file; `path` names it in errors.
pub fn parse(text: &str, path: &Path) -> Result<Config, Error> {
    let config = if text.lines().all(|line| line.trim().is_empty() || line.trim_start().starts_with('#')) {
        Config::default()
    } else {
        serde_norway::from_str::<Config>(text).map_err(|error| Error::Syntax {
            path: path.to_path_buf(),
            location: Location(error.location().map(|location| (location.line(), location.column()))),
            message: error.to_string().split(" at line ").next().unwrap_or_default().to_owned(),
        })?
    };
    let problems = validate(&config);
    if problems.is_empty() { Ok(config) } else { Err(Error::Invalid { path: path.to_path_buf(), problems }) }
}

/// The values of `config` out of range, and its regular expressions that do not compile.
pub fn validate(config: &Config) -> Vec<Problem> {
    let mut problems = Vec::new();
    let mut fail = |path: &str, message: String| problems.push(Problem { path: path.to_owned(), message });
    if config.translations.default_language.trim().is_empty() {
        fail("translations.default_language", "must not be empty".into());
    }
    if config.translations.files.is_empty() {
        fail("translations.files", "needs at least one pattern".into());
    }
    if config.translations.split.depth < 1 {
        fail("translations.split.depth", "must be at least 1".into());
    }
    for (index, group) in config.translations.split.groups.iter().enumerate() {
        if group.name().trim().is_empty() {
            fail(&format!("translations.split.groups[{index}]"), "needs a name".into());
        }
        if let SplitGroup::Group { matches, .. } = group {
            for pattern in matches {
                check_pattern(&format!("translations.split.groups[{index}].match"), pattern, &mut fail);
            }
        }
    }
    if let LocaleCookie::Cookie(cookie) = &config.routing.locale_cookie {
        if cookie.name.trim().is_empty() {
            fail("routing.locale_cookie.name", "must not be empty".into());
        }
        if cookie.max_age == 0 {
            fail("routing.locale_cookie.max_age", "must be at least 1".into());
        }
    } else if config.routing.locale_cookie == LocaleCookie::Disabled(true) {
        fail("routing.locale_cookie", "is either false or the cookie's settings".into());
    }
    for (name, patterns) in [
        ("extraction.ignored_patterns", &config.extraction.ignored_patterns),
        ("extraction.custom_regex_patterns", &config.extraction.custom_regex_patterns),
        ("detection.ignore_filenames_matching", &config.detection.ignore_filenames_matching),
    ] {
        for pattern in patterns {
            // JavaScript regular expressions: lookarounds are allowed.
            if let Err(error) = fancy_regex::Regex::new(pattern) {
                fail(name, format!("`{pattern}` is not a valid regular expression ({})", first_line(&error.to_string())));
            }
        }
    }
    if !(0.0..=2.0).contains(&config.ai.temperature) {
        fail("ai.temperature", "must be between 0 and 2".into());
    }
    if !(1..=500).contains(&config.ai.batch_size) {
        fail("ai.batch_size", "must be between 1 and 500".into());
    }
    if !(1..=1800).contains(&config.ai.request_timeout) {
        fail("ai.request_timeout", "must be between 1 and 1800 seconds".into());
    }
    if config.ai.model.trim().is_empty() {
        fail("ai.model", "must not be empty".into());
    }
    problems
}

/// Group matchers may be plain substrings: only patterns that look like regular expressions
/// and do not compile are reported.
fn check_pattern(path: &str, pattern: &str, fail: &mut impl FnMut(&str, String)) {
    let looks_like_regex = pattern.chars().any(|c| "^$*+?()[]{}|\\".contains(c));
    if looks_like_regex && let Err(error) = regex::Regex::new(pattern) {
        fail(path, format!("`{pattern}` is not a valid regular expression ({})", first_line(&error.to_string())));
    }
}

fn first_line(text: &str) -> &str {
    text.lines().last().unwrap_or(text).trim()
}

/// The text of a new configuration file: the schema comment, then `config` as YAML.
pub fn render(config: &serde_json::Value) -> String {
    let mut text = format!("# yaml-language-server: $schema={SCHEMA_URL}\n");
    let is_empty = config.as_object().is_some_and(serde_json::Map::is_empty);
    if !is_empty {
        text.push_str(&serde_norway::to_string(config).unwrap_or_default());
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_text(text: &str) -> Result<Config, Error> {
        parse(text, Path::new(".translify/config.yml"))
    }

    #[test]
    fn an_empty_file_is_the_default_configuration() {
        assert_eq!(parse_text("").unwrap(), Config::default());
        assert_eq!(parse_text("# yaml-language-server: $schema=x\n\n").unwrap(), Config::default());
        let config = Config::default();
        assert_eq!(config.translations.default_language, "en");
        assert_eq!(config.ai.key_variable(), "OPENAI_API_KEY");
    }

    #[test]
    fn reads_every_section() {
        let config = parse_text(
            "translations:\n  default_language: fr\n  files: [messages/*.json]\n  split:\n    groups: [tools, {name: auth, match: ['^auth']}]\n\
             routing:\n  locales: [fr, en]\n  locale_cookie: false\n  pathnames:\n    /about: {fr: /a-propos, en: /about}\n    /: /\n\
             ai:\n  provider: openrouter\n  model: deepseek/deepseek-v4-flash\n",
        )
        .unwrap();
        assert_eq!(config.translations.default_language, "fr");
        assert_eq!(config.translations.split.groups[0].matchers(), ["tools"]);
        assert_eq!(config.translations.split.groups[1].matchers(), ["^auth"]);
        assert_eq!(config.routing.locale_cookie, LocaleCookie::Disabled(false));
        assert!(matches!(config.routing.pathnames["/about"], crate::model::Pathname::Localized(_)));
        assert_eq!(config.ai.key_variable(), "OPENROUTER_API_KEY");
        assert_eq!(config.extraction, crate::model::Extraction::default());
    }

    #[test]
    fn reports_unknown_fields_with_their_line() {
        let Err(Error::Syntax { location, message, .. }) = parse_text("translations:\n  default_lang: fr\n") else {
            panic!("expected a syntax error");
        };
        assert_eq!(location.0.map(|(line, _)| line), Some(2));
        assert!(message.contains("unknown field `default_lang`"), "{message}");
    }

    #[test]
    fn accepts_javascript_lookarounds() {
        let config = parse_text("extraction:\n  ignored_patterns: ['^(?=.*[-:/])\\S+$']\n").unwrap();
        assert_eq!(config.extraction.ignored_patterns.len(), 1);
    }

    #[test]
    fn reports_every_value_out_of_range() {
        let Err(Error::Invalid { problems, .. }) = parse_text(
            "ai:\n  batch_size: 0\n  request_timeout: 0\n  temperature: 3\nextraction:\n  ignored_patterns: ['(']\nrouting:\n  locale_cookie: true\n",
        ) else {
            panic!("expected invalid values");
        };
        let paths: Vec<&str> = problems.iter().map(|problem| problem.path.as_str()).collect();
        assert_eq!(
            paths,
            ["routing.locale_cookie", "extraction.ignored_patterns", "ai.temperature", "ai.batch_size", "ai.request_timeout"]
        );
    }

    #[test]
    fn finds_the_project_root_upwards() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".translify")).unwrap();
        fs::write(dir.path().join(FILE), "").unwrap();
        fs::create_dir_all(dir.path().join("src/app")).unwrap();
        assert_eq!(find_root(&dir.path().join("src/app")).as_deref(), Some(dir.path()));
    }

    #[test]
    fn renders_a_new_file_with_its_schema() {
        assert_eq!(render(&serde_json::json!({})), format!("# yaml-language-server: $schema={SCHEMA_URL}\n"));
        let text = render(&serde_json::json!({"translations": {"default_language": "fr"}}));
        assert!(text.ends_with("translations:\n  default_language: fr\n"), "{text}");
        assert_eq!(parse_text(&text).unwrap().translations.default_language, "fr");
    }
}
