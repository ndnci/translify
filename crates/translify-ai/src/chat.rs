//! The transport: chat completions over HTTP with OpenAI or OpenRouter, behind the [`Chat`]
//! trait so that tests use a fake.

use std::path::Path;
use std::thread;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use translify_config::{Ai, Provider, env};

use crate::Error;

/// A chat completion to request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatRequest {
    /// The model's identifier, such as `gpt-5.6-luna` or `deepseek/deepseek-v4-flash`.
    pub model: String,
    /// Sampling temperature.
    pub temperature: f64,
    /// The conversation: a system message, then the user's.
    pub messages: Vec<Message>,
    /// Ask the provider for a JSON object (`response_format: json_object`).
    pub json: bool,
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    /// Who speaks.
    pub role: Role,
    /// What is said.
    pub content: String,
}

impl Message {
    /// A system message.
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into() }
    }

    /// A user message.
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }
}

/// The author of a [`Message`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Instructions.
    System,
    /// The request.
    User,
}

/// A chat completion's answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChatResponse {
    /// The text of the first choice.
    pub content: String,
    /// Tokens and cost, when the provider reports them.
    pub usage: Option<Usage>,
}

/// Tokens used and their cost, as reported by the provider.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// Prompt (input) tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Completion (output) tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// All tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    /// Cost in US dollars (OpenRouter only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

impl Usage {
    /// Adds two optional usages: each field is the sum of the known values.
    pub fn merge(current: Option<Usage>, next: Option<Usage>) -> Option<Usage> {
        fn sum<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            }
        }
        match (current, next) {
            (Some(a), Some(b)) => Some(Usage {
                prompt_tokens: sum(a.prompt_tokens, b.prompt_tokens),
                completion_tokens: sum(a.completion_tokens, b.completion_tokens),
                total_tokens: sum(a.total_tokens, b.total_tokens),
                cost_usd: sum(a.cost_usd, b.cost_usd),
            }),
            (a, b) => a.or(b),
        }
    }
}

/// Something that answers chat completions: the HTTP client, or a fake in tests.
pub trait Chat {
    /// Sends `request` and returns the answer's text.
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error>;
}

/// How often and how patiently failed requests are retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Retries after the first attempt.
    pub retries: u32,
    /// Delay before the first retry; it doubles for each next one.
    pub base_delay: Duration,
    /// The longest delay, also the cap of a `Retry-After` header.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { retries: 4, base_delay: Duration::from_secs(1), max_delay: Duration::from_secs(60) }
    }
}

impl RetryPolicy {
    /// The delay before retry number `attempt` (0-based), or the server's `Retry-After`.
    fn delay(&self, attempt: u32, retry_after: Option<Duration>) -> Duration {
        let exponential = self.base_delay.saturating_mul(2u32.saturating_pow(attempt));
        retry_after.unwrap_or(exponential).min(self.max_delay)
    }
}

/// Runs `send` until it succeeds, fails with a lasting error, or the retries run out.
/// `send` returns the error and the server's `Retry-After`, if any; `sleep` waits.
pub(crate) fn with_retries<T>(
    policy: &RetryPolicy,
    mut sleep: impl FnMut(Duration),
    mut send: impl FnMut() -> Result<T, (Error, Option<Duration>)>,
) -> Result<T, Error> {
    let mut attempt = 0;
    loop {
        match send() {
            Ok(value) => return Ok(value),
            Err((error, retry_after)) if error.is_transient() && attempt < policy.retries => {
                sleep(policy.delay(attempt, retry_after));
                attempt += 1;
            }
            Err((error, _)) => return Err(error),
        }
    }
}

/// The chat completions API of OpenAI or OpenRouter, over HTTPS.
#[derive(Clone)]
pub struct HttpChat {
    provider: Provider,
    api_key: String,
    base_url: String,
    agent: ureq::Agent,
    retry: RetryPolicy,
}

impl HttpChat {
    /// The client of the configured provider, with the API key read from the variable named
    /// by `ai.key_variable()`, in the process environment or the `.env` files of `root`.
    pub fn from_config(root: &Path, ai: &Ai) -> Result<Self, Error> {
        let variable = ai.key_variable();
        let api_key =
            env::var(root, variable).ok_or_else(|| Error::MissingApiKey { provider: ai.provider.name(), variable: variable.to_owned() })?;
        Ok(Self::new(ai.provider, api_key))
    }

    /// A client of `provider` with `api_key`.
    pub fn new(provider: Provider, api_key: impl Into<String>) -> Self {
        let base_url = match provider {
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
        };
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(600)))
            .user_agent(concat!("translify/", env!("CARGO_PKG_VERSION")))
            .build();
        Self {
            provider,
            api_key: api_key.into(),
            base_url: base_url.to_owned(),
            agent: ureq::Agent::new_with_config(config),
            retry: RetryPolicy::default(),
        }
    }

    /// Uses another API root, such as a proxy speaking the same protocol.
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Uses another retry policy.
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Checks that the provider is reachable and accepts the key, by listing its models.
    pub fn check(&self) -> Result<(), Error> {
        with_retries(&self.retry, thread::sleep, || {
            let request = self.agent.get(format!("{}/models", self.base_url));
            let response = self.authorize(request).call().map_err(|error| (self.transport(&error), None))?;
            self.read(response).map(|_| ())
        })
    }

    fn authorize<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        let request = request.header("Authorization", format!("Bearer {}", self.api_key));
        match self.provider {
            Provider::OpenAi => request,
            // The headers @openrouter/sdk sends, which credit the requests to Translify.
            Provider::OpenRouter => request.header("X-OpenRouter-Title", "Translify").header("X-Title", "Translify"),
        }
    }

    fn transport(&self, error: &ureq::Error) -> Error {
        Error::Transport { provider: self.provider.name(), message: redact(&error.to_string()) }
    }

    /// The body of a successful response, or the error with the server's `Retry-After`.
    fn read(&self, mut response: ureq::http::Response<ureq::Body>) -> Result<String, (Error, Option<Duration>)> {
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let body = response.body_mut().read_to_string().map_err(|error| (self.transport(&error), None))?;
        if (200..300).contains(&status) {
            Ok(body)
        } else {
            Err((Error::Http { provider: self.provider.name(), status, message: provider_message(&body) }, retry_after))
        }
    }
}

impl std::fmt::Debug for HttpChat {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HttpChat")
            .field("provider", &self.provider)
            .field("api_key", &"[redacted]")
            .field("base_url", &self.base_url)
            .field("retry", &self.retry)
            .finish_non_exhaustive()
    }
}

impl Chat for HttpChat {
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error> {
        let mut body = json!({
            "model": request.model,
            "temperature": request.temperature,
            "messages": request.messages,
        });
        if request.json {
            body["response_format"] = json!({ "type": "json_object" });
        }
        if self.provider == Provider::OpenRouter {
            // Puts the cost in `usage`.
            body["usage"] = json!({ "include": true });
        }
        let text = with_retries(&self.retry, thread::sleep, || {
            let request = self.agent.post(format!("{}/chat/completions", self.base_url)).header("Accept", "application/json");
            let response = self.authorize(request).send_json(&body).map_err(|error| (self.transport(&error), None))?;
            self.read(response)
        })?;
        parse_completion(self.provider.name(), &text)
    }
}

/// Reads a chat completion's JSON body.
pub(crate) fn parse_completion(provider: &'static str, text: &str) -> Result<ChatResponse, Error> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| Error::Transport { provider, message: format!("unreadable response ({error}): {}", truncate(text, 500)) })?;
    let content = match &value["choices"][0]["message"]["content"] {
        Value::String(content) => content.clone(),
        // Some providers send the content as a list of text parts.
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect(),
        _ => return Err(Error::EmptyResponse { provider }),
    };
    let usage = value.get("usage").filter(|usage| usage.is_object()).map(|usage| Usage {
        prompt_tokens: usage["prompt_tokens"].as_u64(),
        completion_tokens: usage["completion_tokens"].as_u64(),
        total_tokens: usage["total_tokens"].as_u64(),
        cost_usd: usage["cost"].as_f64(),
    });
    Ok(ChatResponse { content, usage })
}

/// The provider's explanation of an error body: `error.message` with its code and type, or
/// the start of the body.
fn provider_message(body: &str) -> String {
    let message = match serde_json::from_str::<Value>(body) {
        Ok(value) => {
            let error = &value["error"];
            match error {
                Value::String(message) => message.clone(),
                Value::Object(_) => {
                    let mut message = error["message"].as_str().unwrap_or_default().to_owned();
                    let details: Vec<String> = ["code", "type", "param"]
                        .iter()
                        .filter_map(|field| match &error[*field] {
                            Value::String(text) if !text.is_empty() => Some(format!("{field}: {text}")),
                            Value::Number(number) => Some(format!("{field}: {number}")),
                            _ => None,
                        })
                        .collect();
                    if !details.is_empty() {
                        message = format!("{message} ({})", details.join(", "));
                    }
                    message
                }
                _ => body.trim().to_owned(),
            }
        }
        Err(_) => body.trim().to_owned(),
    };
    let message = if message.trim().is_empty() { "no details".to_owned() } else { message };
    truncate(&redact(&message), 1_500)
}

fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((index, _)) => format!("{}...", &text[..index]),
        None => text.to_owned(),
    }
}

/// Hides API keys that an error message might echo.
fn redact(text: &str) -> String {
    static PATTERNS: std::sync::LazyLock<Vec<(Regex, &'static str)>> = std::sync::LazyLock::new(|| {
        [
            (r#"(?i)(authorization["']?\s*[:=]\s*["']?Bearer\s+)[^"',\s}]+"#, "${1}[redacted]"),
            (r#"(?i)(api[_-]?key["']?\s*[:=]\s*["']?)[^"',\s}]+"#, "${1}[redacted]"),
            (r"\bsk-(?:or-)?[A-Za-z0-9_-]{8,}", "[redacted]"),
        ]
        .into_iter()
        .filter_map(|(pattern, replacement)| Regex::new(pattern).ok().map(|regex| (regex, replacement)))
        .collect()
    });
    PATTERNS.iter().fold(text.to_owned(), |text, (regex, replacement)| regex.replace_all(&text, *replacement).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(status: u16) -> Error {
        Error::Http { provider: "openai", status, message: String::new() }
    }

    #[test]
    fn retries_rate_limits_and_server_errors_with_backoff() {
        let policy = RetryPolicy { retries: 3, base_delay: Duration::from_millis(100), max_delay: Duration::from_secs(1) };
        let mut sleeps = Vec::new();
        let mut statuses = vec![429, 503, 500].into_iter();
        let result = with_retries(
            &policy,
            |delay| sleeps.push(delay),
            || match statuses.next() {
                Some(status) => Err((http(status), None)),
                None => Ok("done"),
            },
        );
        assert_eq!(result.unwrap(), "done");
        assert_eq!(sleeps, [Duration::from_millis(100), Duration::from_millis(200), Duration::from_millis(400)]);
    }

    #[test]
    fn honors_retry_after_and_gives_up_eventually() {
        let policy = RetryPolicy { retries: 2, base_delay: Duration::from_millis(100), max_delay: Duration::from_secs(5) };
        let mut sleeps = Vec::new();
        let mut calls = 0;
        let result: Result<(), Error> = with_retries(
            &policy,
            |delay| sleeps.push(delay),
            || {
                calls += 1;
                Err((http(429), Some(Duration::from_secs(30))))
            },
        );
        assert!(matches!(result, Err(Error::Http { status: 429, .. })));
        assert_eq!(calls, 3);
        assert_eq!(sleeps, [Duration::from_secs(5), Duration::from_secs(5)]);
    }

    #[test]
    fn does_not_retry_client_errors() {
        let mut calls = 0;
        let result: Result<(), Error> = with_retries(
            &RetryPolicy::default(),
            |_| panic!("no sleep"),
            || {
                calls += 1;
                Err((http(401), None))
            },
        );
        assert!(matches!(result, Err(Error::Http { status: 401, .. })));
        assert_eq!(calls, 1);
    }

    #[test]
    fn explains_provider_errors_without_leaking_keys() {
        let body = r#"{"error":{"message":"Incorrect API key provided: sk-proj-abcdefghijklmnop","type":"invalid_request_error","code":"invalid_api_key"}}"#;
        let message = provider_message(body);
        assert_eq!(message, "Incorrect API key provided: [redacted] (code: invalid_api_key, type: invalid_request_error)");
        assert_eq!(provider_message(r#"{"error":{"message":"No endpoints found","code":404}}"#), "No endpoints found (code: 404)");
        assert_eq!(provider_message("Bad gateway"), "Bad gateway");
        assert_eq!(provider_message(""), "no details");
        let error = Error::Http { provider: "openrouter", status: 404, message: "No endpoints found".into() };
        assert_eq!(error.to_string(), "openrouter answered HTTP 404: No endpoints found");
    }

    #[test]
    fn reads_completions_and_usage() {
        let body = r#"{"id":"gen-1","choices":[{"message":{"role":"assistant","content":"{\"a\":\"b\"}"}}],
            "usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,"cost":0.0012}}"#;
        let response = parse_completion("openrouter", body).unwrap();
        assert_eq!(response.content, r#"{"a":"b"}"#);
        let usage = response.usage.unwrap();
        assert_eq!((usage.prompt_tokens, usage.completion_tokens, usage.total_tokens), (Some(10), Some(5), Some(15)));
        assert_eq!(usage.cost_usd, Some(0.0012));
        assert!(matches!(parse_completion("openai", r#"{"choices":[]}"#), Err(Error::EmptyResponse { .. })));
    }

    #[test]
    fn merges_usage() {
        let a = Usage { prompt_tokens: Some(1), total_tokens: Some(3), ..Usage::default() };
        let b = Usage { prompt_tokens: Some(2), cost_usd: Some(0.5), ..Usage::default() };
        let merged = Usage::merge(Some(a), Some(b)).unwrap();
        assert_eq!(merged, Usage { prompt_tokens: Some(3), completion_tokens: None, total_tokens: Some(3), cost_usd: Some(0.5) });
        assert_eq!(Usage::merge(None, Some(a)), Some(a));
    }

    #[test]
    fn reports_a_missing_key_with_its_variable() {
        let dir = tempfile::tempdir().unwrap();
        let ai = Ai { api_key_env: Some("TRANSLIFY_TEST_MISSING_AI_KEY".into()), ..Ai::default() };
        let error = HttpChat::from_config(dir.path(), &ai).unwrap_err();
        assert!(error.to_string().contains("TRANSLIFY_TEST_MISSING_AI_KEY"));
        std::fs::write(dir.path().join(".env"), "TRANSLIFY_TEST_MISSING_AI_KEY=sk-test\n").unwrap();
        let chat = HttpChat::from_config(dir.path(), &ai).unwrap();
        assert!(!format!("{chat:?}").contains("sk-test"));
    }
}
