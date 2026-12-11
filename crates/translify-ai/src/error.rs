//! The errors of AI translation and review.

use std::path::PathBuf;

/// Something that stopped a translation or a review.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The API key's environment variable is not set.
    #[error("The {provider} API key is missing: set the environment variable {variable}, in the shell or in the project's .env file.")]
    MissingApiKey {
        /// The provider's name.
        provider: &'static str,
        /// The environment variable that should hold the key.
        variable: String,
    },

    /// The provider answered with an HTTP error.
    #[error("{provider} answered HTTP {status}: {message}")]
    Http {
        /// The provider's name.
        provider: &'static str,
        /// The HTTP status.
        status: u16,
        /// The provider's own explanation, or the start of the response body.
        message: String,
    },

    /// The provider could not be reached, or its answer could not be read.
    #[error("Could not reach {provider}: {message}. Check the network connection.")]
    Transport {
        /// The provider's name.
        provider: &'static str,
        /// What went wrong.
        message: String,
    },

    /// The provider answered without any message content.
    #[error("{provider} returned no message content.")]
    EmptyResponse {
        /// The provider's name.
        provider: &'static str,
    },

    /// A response was not the JSON that was asked for.
    #[error("{label} response was not valid JSON.\n\nRaw response:\n{raw}")]
    InvalidJson {
        /// What the response was for: `Translation`, `Verification` or `Review`.
        label: &'static str,
        /// The response, as received.
        raw: String,
    },

    /// A keyed response left keys out.
    #[error(
        "{label} response was incomplete: {count}/{total} keys were missing.\n\n\
         Missing keys: {preview}\n\n\
         This usually means the model stopped early or truncated a large JSON response. \
         No translations from this incomplete batch were written.\n\n\
         Try one of these fixes:\n  \
         - reduce ai.batch_size (for example 10, or 5 for long legal/FAQ text)\n  \
         - enable ai.values_only to make provider responses shorter\n  \
         - use a model with a larger output limit or stronger JSON reliability\n  \
         - rerun the same command to resume from the saved checkpoint, if one was created",
        count = missing.len(),
        preview = preview(missing, 30)
    )]
    IncompleteKeys {
        /// What the response was for: `Translation` or `Verification`.
        label: &'static str,
        /// The keys left out.
        missing: Vec<String>,
        /// How many keys were asked for.
        total: usize,
    },

    /// A values-only response did not have one value per source value.
    #[error(
        "Translation response was incomplete: expected {expected} translated values, received {received}.\n\n\
         This usually means the model stopped early or returned the wrong JSON shape. \
         No translations from this incomplete batch were written.\n\n\
         Try reducing ai.batch_size or using a model with a larger output limit. \
         Then rerun the same command to resume from the saved checkpoint, if one was created.",
        received = received.map_or_else(|| "none".to_owned(), |count| count.to_string())
    )]
    IncompleteValues {
        /// How many values were sent.
        expected: usize,
        /// How many came back, if the response had a list at all.
        received: Option<usize>,
    },

    /// A language to review has no catalog.
    #[error("No catalog to review for the language {language:?}.")]
    UnknownLanguage {
        /// The language.
        language: String,
    },

    /// A key filter of the review is not a valid glob.
    #[error("Invalid key pattern {pattern:?}: {message}")]
    Pattern {
        /// The pattern.
        pattern: String,
        /// Why it is invalid.
        message: String,
    },

    /// The caller stopped the run, such as the desktop application's Cancel button. What was
    /// done before stays done.
    #[error("Cancelled.")]
    Cancelled,

    /// A file could not be read or written.
    #[error("Could not access {}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// The cause.
        source: std::io::Error,
    },
}

impl Error {
    /// Whether retrying the same request later may succeed: rate limits, server errors and
    /// network failures.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Http { status, .. } => *status == 408 || *status == 429 || *status >= 500,
            Self::Transport { .. } => true,
            _ => false,
        }
    }
}

/// The first `limit` values, joined, with a count of the rest.
fn preview(values: &[String], limit: usize) -> String {
    let shown = values.iter().take(limit).map(String::as_str).collect::<Vec<_>>().join(", ");
    match values.len().saturating_sub(limit) {
        0 => shown,
        rest => format!("{shown}, ...and {rest} more"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_incomplete_responses_with_fixes() {
        let error = Error::IncompleteKeys {
            label: "Translation",
            missing: vec!["LegalPage.s4Title".into(), "LegalPage.s4Intro".into(), "LegalPage.s4Item1".into()],
            total: 25,
        };
        let message = error.to_string();
        assert!(message.contains("Translation response was incomplete: 3/25 keys were missing."));
        assert!(message.contains("Missing keys: LegalPage.s4Title, LegalPage.s4Intro, LegalPage.s4Item1\n"));
        assert!(message.contains("reduce ai.batch_size"));
        assert!(message.contains("enable ai.values_only"));
        assert!(message.contains("resume from the saved checkpoint"));
    }

    #[test]
    fn previews_long_lists() {
        let values: Vec<String> = (0..35).map(|index| format!("k{index}")).collect();
        assert!(preview(&values, 30).ends_with("k29, ...and 5 more"));
        let message = Error::IncompleteValues { expected: 4, received: None }.to_string();
        assert!(message.starts_with("Translation response was incomplete: expected 4 translated values, received none."));
    }

    #[test]
    fn names_the_missing_key_variable() {
        let message = Error::MissingApiKey { provider: "openrouter", variable: "OPENROUTER_API_KEY".into() }.to_string();
        assert!(message.contains("OPENROUTER_API_KEY"));
    }
}
