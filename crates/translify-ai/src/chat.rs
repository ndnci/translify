//! The transport: chat completions over HTTP with OpenAI, OpenRouter or any service with the
//! same API, behind the [`Chat`] trait so that tests use a fake.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use translify_config::{Ai, Provider, env};

use crate::error::{Error, Reset, Stage, seconds};
use crate::wait::{Clock, Pause, RateLimits, SystemClock, jitter, retry_after};

/// A chat completion to request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatRequest {
    /// The model's identifier, such as `gpt-5.6-luna` or `deepseek/deepseek-v4.1-flash`.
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

    /// Hears how many of the run's translations are done, to tell it during a long wait.
    fn progress(&self, _done: usize, _total: usize) {}
}

/// How often and how patiently failed requests are retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Retries after the first attempt.
    pub retries: u32,
    /// Delay before the first retry; it doubles for each next one.
    pub base_delay: Duration,
    /// The longest delay. A `Retry-After` header may ask for more: it is never shortened.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { retries: 4, base_delay: Duration::from_secs(1), max_delay: Duration::from_secs(60) }
    }
}

impl RetryPolicy {
    /// The delay before retry number `attempt` (0-based).
    fn delay(&self, attempt: u32) -> Duration {
        self.base_delay.saturating_mul(2u32.saturating_pow(attempt)).min(self.max_delay)
    }
}

/// How long requests may take. Each limit covers everything from the connection to the last byte
/// of the answer: bytes that keep arriving do not extend it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Connecting to the provider, or to the proxy.
    pub connect: Duration,
    /// One attempt at a chat completion.
    pub answer: Duration,
    /// A chat completion, retries and the waits between them included, but not the waits of
    /// [`RateLimits`].
    pub answer_total: Duration,
    /// One attempt at checking the provider.
    pub check: Duration,
    /// Checking the provider, retries and waits included.
    pub check_total: Duration,
}

impl Limits {
    /// The limits for answers that take up to `answer`: a request ends after three times as
    /// long, and never before five minutes so that rate limits have the time to pass.
    pub fn for_answers_within(answer: Duration) -> Self {
        Self {
            connect: Duration::from_secs(10),
            answer,
            answer_total: answer.saturating_mul(3).max(Duration::from_secs(300)),
            check: Duration::from_secs(20),
            check_total: Duration::from_secs(60),
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::for_answers_within(Duration::from_secs(Ai::default().request_timeout.into()))
    }
}

/// A failed attempt about to be made again. Displayed on one line, without the API key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retry {
    /// Why the attempt failed.
    pub reason: String,
    /// The number of this retry, from 1.
    pub attempt: u32,
    /// The most retries of a request.
    pub retries: u32,
    /// The wait before it.
    pub delay: Duration,
}

impl fmt::Display for Retry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { reason, attempt, retries, delay } = self;
        write!(formatter, "{reason}: trying again in {} (retry {attempt} of {retries})", seconds(*delay))
    }
}

/// How long one attempt, and all of them, may take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Budget {
    pub attempt: Duration,
    pub total: Duration,
}

/// A failed attempt, with the wait the server's `Retry-After` asks for, if any.
#[derive(Debug)]
pub(crate) struct Failure {
    pub error: Error,
    pub retry_after: Option<Duration>,
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self { error, retry_after: None }
    }
}

/// A wait between two attempts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wait {
    /// A short one, after a failure that may not happen again.
    Retry(Retry),
    /// Until a rate limit resets.
    RateLimit { reason: String, delay: Duration },
}

/// Runs `send` until it succeeds, fails with a lasting error, or the retries or the time run
/// out. `send` gets the time it has; `wait` announces a wait and makes it, or stops everything
/// with an error.
///
/// Failures and rate limits are counted apart. Once a rate limit has been waited for, as
/// `rate_limits` allows, the request starts afresh with its whole `budget`.
pub(crate) fn with_retries<T>(
    policy: &RetryPolicy,
    rate_limits: &RateLimits,
    budget: Budget,
    clock: &dyn Clock,
    mut wait: impl FnMut(Wait) -> Result<(), Error>,
    mut send: impl FnMut(Duration) -> Result<T, Failure>,
) -> Result<T, Error> {
    let mut start = clock.elapsed();
    // The short retries after failures and after rate limits, then the long waits: those after
    // a limit without a reset time, all of them, and their total.
    let (mut failures, mut limits) = (0, 0);
    let (mut blind, mut pauses, mut waited) = (0, 0, Duration::ZERO);
    loop {
        let left = budget.total.saturating_sub(clock.elapsed() - start);
        let Failure { error, retry_after } = match send(left.min(budget.attempt)) {
            Ok(value) => return Ok(value),
            Err(failure) => failure,
        };
        if !error.is_transient() {
            return Err(error);
        }
        let limited = error.is_rate_limit();
        if limited && rate_limits.wait {
            let delay = match retry_after {
                // The growing delay spares a server that keeps asking for no wait at all.
                Some(after) => after.max(policy.delay(pauses)),
                None if blind == rate_limits.blind.retries => return Err(error.rate_limited(None, Some(rate_limits.max_wait))),
                None => jitter(rate_limits.blind.delay(blind)),
            };
            if waited + delay > rate_limits.max_wait {
                return Err(error.rate_limited(Reset::after(retry_after, clock.now()), Some(rate_limits.max_wait)));
            }
            blind += u32::from(retry_after.is_none());
            pauses += 1;
            waited += delay;
            wait(Wait::RateLimit { reason: error.reason(), delay })?;
            (start, failures) = (clock.elapsed(), 0);
            continue;
        }

        let count = if limited { &mut limits } else { &mut failures };
        let backoff = policy.delay(*count);
        let delay = match retry_after {
            Some(after) => after.max(backoff),
            None if limited => jitter(backoff),
            None => backoff,
        };
        // An attempt with too little time left would fail for that alone, and hide this error.
        let too_long = clock.elapsed() - start + delay + budget.attempt / 4 > budget.total;
        if *count == policy.retries || too_long || (limited && retry_after.is_some_and(|after| after > policy.max_delay)) {
            return Err(if limited { error.rate_limited(Reset::after(retry_after, clock.now()), None) } else { error });
        }
        *count += 1;
        wait(Wait::Retry(Retry { reason: error.reason(), attempt: *count, retries: policy.retries, delay }))?;
    }
}

/// How often a cancellable wait looks at its flag.
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// The same between two attempts, which may be hours apart.
const CANCEL_POLL_WAITING: Duration = Duration::from_millis(500);

/// The longest sleep of a wait: the time left is told again after each, and a computer that
/// slept notices that the time has come.
const TICK: Duration = Duration::from_secs(1);

/// What is told about each retry.
type OnRetry = Arc<dyn Fn(&Retry) + Send + Sync>;

/// What is told while a request waits for a rate limit.
type OnPause = Arc<dyn Fn(&Pause) + Send + Sync>;

/// The chat completions API of OpenAI, OpenRouter or a compatible service, over HTTP.
#[derive(Clone)]
pub struct HttpChat {
    provider: Provider,
    /// The service's name in messages.
    name: String,
    api_key: String,
    base_url: String,
    check_models: bool,
    extra_body: Map<String, Value>,
    agent: ureq::Agent,
    retry: RetryPolicy,
    rate_limits: RateLimits,
    limits: Limits,
    clock: Arc<dyn Clock>,
    /// The translations done, and all those of the run.
    progress: Arc<Mutex<Option<(usize, usize)>>>,
    on_retry: Option<OnRetry>,
    on_pause: Option<OnPause>,
    cancel: Option<Arc<AtomicBool>>,
}

impl HttpChat {
    /// The client of the `ai` configuration, with the API key read from the variable named by
    /// `ai.key_variable()`, in the process environment or the `.env` files of `root`. A key
    /// that is configured and missing is an error: no other one is tried.
    pub fn from_config(root: &Path, ai: &Ai) -> Result<Self, Error> {
        let name = ai.provider_name().to_owned();
        let api_key = match ai.key_variable() {
            Some(variable) => {
                env::var(root, variable).ok_or_else(|| Error::MissingApiKey { provider: name.clone(), variable: variable.to_owned() })?
            }
            None => String::new(),
        };
        let mut chat =
            Self::new(ai.provider, api_key).with_limits(Limits::for_answers_within(Duration::from_secs(ai.request_timeout.into())));
        if let Some(base_url) = &ai.base_url {
            chat = chat.with_base_url(base_url);
        }
        if ai.wait_on_rate_limit {
            chat = chat.with_rate_limits(RateLimits::waiting_up_to(Duration::from_secs(ai.max_rate_limit_wait.into())));
        }
        Ok(Self { name, check_models: ai.check_models, extra_body: ai.extra_body.clone(), ..chat })
    }

    /// A client of `provider` with `api_key`; without a key when it is empty.
    pub fn new(provider: Provider, api_key: impl Into<String>) -> Self {
        let base_url = match provider {
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
        };
        let config =
            ureq::Agent::config_builder().http_status_as_error(false).user_agent(concat!("translify/", env!("CARGO_PKG_VERSION"))).build();
        Self {
            provider,
            name: provider.name().to_owned(),
            api_key: api_key.into(),
            base_url: base_url.to_owned(),
            check_models: true,
            extra_body: Map::new(),
            agent: ureq::Agent::new_with_config(config),
            retry: RetryPolicy::default(),
            rate_limits: RateLimits::default(),
            limits: Limits::default(),
            clock: Arc::new(SystemClock::default()),
            progress: Arc::default(),
            on_retry: None,
            on_pause: None,
            cancel: None,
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

    /// Handles rate limits in another way.
    pub fn with_rate_limits(mut self, rate_limits: RateLimits) -> Self {
        self.rate_limits = rate_limits;
        self
    }

    /// Uses another clock for the waits, such as [`FakeClock`](crate::testing::FakeClock).
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Uses other time limits.
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Calls `on_retry` before waiting to make a failed attempt again.
    pub fn on_retry(mut self, on_retry: impl Fn(&Retry) + Send + Sync + 'static) -> Self {
        self.on_retry = Some(Arc::new(on_retry));
        self
    }

    /// Calls `on_pause` while a request waits for a rate limit to reset: see [`Pause`].
    pub fn on_pause(mut self, on_pause: impl Fn(&Pause) + Send + Sync + 'static) -> Self {
        self.on_pause = Some(Arc::new(on_pause));
        self
    }

    /// Ends the request in progress, its waits and its retries with [`Error::Cancelled`] once
    /// `cancel` is set.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// Checks that the provider is reachable and accepts the key, by listing its models; does
    /// nothing when `ai.check_models` is off.
    pub fn check(&self) -> Result<(), Error> {
        if !self.check_models {
            return Ok(());
        }
        let budget = Budget { attempt: self.limits.check, total: self.limits.check_total };
        self.send(budget, Stage::Check, |chat, limits| {
            let request = chat.agent.get(format!("{}/models", chat.base_url)).config();
            let request = request.timeout_connect(Some(limits.connect)).timeout_global(Some(limits.answer)).build();
            chat.authorize(request).call()
        })
        .map(|_| ())
        .map_err(|error| match error {
            Error::Http { provider, status: status @ (403 | 404 | 405 | 501), message } => {
                Error::ModelsRefused { provider, status, message: message.trim_end_matches('.').to_owned() }
            }
            error => error,
        })
    }

    /// Makes a request until it is answered, within `budget`. `call` makes one attempt, within
    /// the `connect` and `answer` limits it is given, and returns the response.
    fn send(
        &self,
        budget: Budget,
        stage: Stage,
        call: impl Fn(&Self, Limits) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> + Clone + Send + 'static,
    ) -> Result<String, Error> {
        let wait = |wait: Wait| match wait {
            Wait::Retry(retry) => {
                if let Some(on_retry) = &self.on_retry {
                    on_retry(&retry);
                }
                self.sleep(retry.delay, &mut |_, _| {})
            }
            Wait::RateLimit { reason, delay } => {
                let progress = self.progress.lock().ok().and_then(|progress| *progress);
                self.sleep(delay, &mut |left, until| {
                    if let Some(on_pause) = &self.on_pause {
                        on_pause(&Pause { reason: reason.clone(), left, until, progress });
                    }
                })
            }
        };
        with_retries(&self.retry, &self.rate_limits, budget, self.clock.as_ref(), wait, |time| {
            let limits = Limits { connect: self.limits.connect.min(time), answer: time, ..self.limits };
            let (chat, call) = (self.clone(), call.clone());
            self.cancellable(move || match call(&chat, limits) {
                Ok(response) => chat.read(response, stage, limits),
                Err(error) => Err(chat.failure(&error, stage, limits).into()),
            })
        })
    }

    /// Runs an attempt. When the client can be cancelled, it runs on a thread of its own, left
    /// behind on Cancel: it ends at its time limit at the latest, and its answer is dropped.
    fn cancellable<T: Send + 'static>(&self, attempt: impl FnOnce() -> Result<T, Failure> + Send + 'static) -> Result<T, Failure> {
        let Some(cancel) = &self.cancel else { return attempt() };
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || sender.send(attempt()));
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled.into());
            }
            match receiver.recv_timeout(CANCEL_POLL) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let message = "the request stopped unexpectedly".to_owned();
                    return Err(Error::Transport { provider: self.name.clone(), message }.into());
                }
            }
        }
    }

    /// Waits for `delay`, unless the client is cancelled. `tell` gets the time left and the end,
    /// at the start, about every second, and at the end.
    fn sleep(&self, delay: Duration, tell: &mut dyn FnMut(Duration, SystemTime)) -> Result<(), Error> {
        let (start, until) = (self.clock.elapsed(), self.clock.now() + delay);
        let mut told = None;
        loop {
            if self.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
                return Err(Error::Cancelled);
            }
            // The time of day also counts the hours the computer slept; the other clock ends the
            // wait if the time of day is set back.
            let by_date = until.duration_since(self.clock.now()).unwrap_or_default();
            let left = by_date.min(delay.saturating_sub(self.clock.elapsed() - start));
            if told != Some(left.as_secs()) || left.is_zero() {
                told = Some(left.as_secs());
                tell(left, until);
            }
            if left.is_zero() {
                return Ok(());
            }
            self.clock.sleep(left.min(if self.cancel.is_some() { CANCEL_POLL_WAITING } else { TICK }));
        }
    }

    fn authorize<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        let request = if self.api_key.is_empty() { request } else { request.header("Authorization", format!("Bearer {}", self.api_key)) };
        match self.provider {
            Provider::OpenAi => request,
            // The headers @openrouter/sdk sends, which credit the requests to Translify.
            Provider::OpenRouter => request.header("X-OpenRouter-Title", "Translify").header("X-Title", "Translify"),
        }
    }

    /// The error of an attempt that got no answer within `limits`, or none at all.
    fn failure(&self, error: &ureq::Error, stage: Stage, limits: Limits) -> Error {
        let provider = self.name.clone();
        match error {
            ureq::Error::Timeout(ureq::Timeout::Connect) => Error::Timeout { provider, stage: Stage::Connect, limit: limits.connect },
            ureq::Error::Timeout(_) => Error::Timeout { provider, stage, limit: limits.answer },
            error => Error::Transport { provider, message: self.hide_key(&redact(&error.to_string())) },
        }
    }

    /// Hides this client's own key, whatever it looks like.
    fn hide_key(&self, text: &str) -> String {
        if self.api_key.is_empty() { text.to_owned() } else { text.replace(&self.api_key, "[redacted]") }
    }

    /// The body of a successful response, or the error with the server's `Retry-After`.
    fn read(&self, mut response: ureq::http::Response<ureq::Body>, stage: Stage, limits: Limits) -> Result<String, Failure> {
        let status = response.status().as_u16();
        let header = |name: &str| response.headers().get(name).and_then(|value| value.to_str().ok());
        let retry_after = header("retry-after").and_then(|value| retry_after(value, header("date"), self.clock.now()));
        let body = response.body_mut().read_to_string().map_err(|error| self.failure(&error, stage, limits))?;
        if (200..300).contains(&status) {
            return Ok(body);
        }
        let (provider, message) = (self.name.clone(), self.hide_key(&provider_message(&body)));
        let error = if status == 429 && is_out_of_credit(&body) {
            Error::OutOfCredit { provider, message }
        } else {
            Error::Http { provider, status, message }
        };
        Err(Failure { error, retry_after })
    }

    /// The JSON body of a completion: the fields Translify needs, then those of `ai.extra_body`
    /// it does not set. A `null` there leaves out a field that some providers refuse.
    fn body(&self, request: &ChatRequest) -> Map<String, Value> {
        let mut body = Map::new();
        body.insert("model".into(), json!(request.model));
        body.insert("temperature".into(), json!(request.temperature));
        body.insert("messages".into(), json!(request.messages));
        if request.json {
            body.insert("response_format".into(), json!({ "type": "json_object" }));
        }
        if self.provider == Provider::OpenRouter {
            // Puts the cost in `usage`.
            body.insert("usage".into(), json!({ "include": true }));
        }
        for (field, value) in &self.extra_body {
            if value.is_null() && ["temperature", "response_format"].contains(&field.as_str()) {
                body.shift_remove(field);
            } else {
                body.entry(field.as_str()).or_insert_with(|| value.clone());
            }
        }
        body
    }
}

impl fmt::Debug for HttpChat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpChat")
            .field("provider", &self.provider)
            .field("api_key", &"[redacted]")
            .field("base_url", &self.base_url)
            .field("retry", &self.retry)
            .field("rate_limits", &self.rate_limits)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Chat for HttpChat {
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, Error> {
        let budget = Budget { attempt: self.limits.answer, total: self.limits.answer_total };
        let body = Arc::new(self.body(request));
        let text = self.send(budget, Stage::Answer, move |chat, limits| {
            let request = chat.agent.post(format!("{}/chat/completions", chat.base_url)).config();
            let request = request.timeout_connect(Some(limits.connect)).timeout_global(Some(limits.answer)).build();
            chat.authorize(request.header("Accept", "application/json")).send_json(&*body)
        })?;
        parse_completion(&self.name, &text)
    }

    fn progress(&self, done: usize, total: usize) {
        if let Ok(mut progress) = self.progress.lock() {
            *progress = Some((done, total));
        }
    }
}

/// Reads a chat completion's JSON body.
pub(crate) fn parse_completion(provider: &str, text: &str) -> Result<ChatResponse, Error> {
    let value: Value = serde_json::from_str(text).map_err(|error| Error::Transport {
        provider: provider.to_owned(),
        message: format!("unreadable response ({error}): {}", truncate(text, 500)),
    })?;
    let content = match &value["choices"][0]["message"]["content"] {
        Value::String(content) => content.clone(),
        // Some providers send the content as a list of text parts.
        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect(),
        _ => return Err(Error::EmptyResponse { provider: provider.to_owned() }),
    };
    let usage = value.get("usage").filter(|usage| usage.is_object()).map(|usage| Usage {
        prompt_tokens: usage["prompt_tokens"].as_u64(),
        completion_tokens: usage["completion_tokens"].as_u64(),
        total_tokens: usage["total_tokens"].as_u64(),
        cost_usd: usage["cost"].as_f64(),
    });
    Ok(ChatResponse { content, usage })
}

/// Whether the error body of a 429 says that the account has no credit left, which some services
/// answer like a rate limit: waiting changes nothing.
fn is_out_of_credit(body: &str) -> bool {
    const CODES: [&str; 3] = ["insufficient_quota", "billing_hard_limit_reached", "budget_exceeded"];
    let Ok(value) = serde_json::from_str::<Value>(body) else { return false };
    ["code", "type"].iter().any(|field| value["error"][*field].as_str().is_some_and(|code| CODES.contains(&code)))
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
    use crate::testing::FakeClock;

    /// A failed attempt with this status, and its `Retry-After` in seconds.
    fn failure(status: u16, retry_after: Option<u64>) -> Failure {
        let error = Error::Http { provider: "openai".into(), status, message: String::new() };
        Failure { error, retry_after: retry_after.map(Duration::from_secs) }
    }

    fn millis(delays: &[u64]) -> Vec<Duration> {
        delays.iter().map(|delay| Duration::from_millis(*delay)).collect()
    }

    /// More time than a test needs.
    const AMPLE: Budget = Budget { attempt: Duration::from_secs(60), total: Duration::from_secs(3_600) };
    /// 100 ms, 200 ms, then 300 ms.
    const POLICY: RetryPolicy = RetryPolicy { retries: 3, base_delay: Duration::from_millis(100), max_delay: Duration::from_millis(300) };
    const NO_WAIT: RateLimits = RateLimits {
        wait: false,
        max_wait: Duration::ZERO,
        blind: RetryPolicy { retries: 2, base_delay: Duration::from_secs(5), ..POLICY },
    };

    /// Makes the attempts fail as `answers` say, then succeed. Returns the waits and the end.
    fn attempts(rate_limits: RateLimits, budget: Budget, answers: Vec<Failure>) -> (Vec<Wait>, Result<usize, Error>) {
        let clock = FakeClock::default();
        let (mut waits, mut calls, mut answers) = (Vec::new(), 0, answers.into_iter());
        let wait = |wait: Wait| {
            clock.sleep(match &wait {
                Wait::Retry(retry) => retry.delay,
                Wait::RateLimit { delay, .. } => *delay,
            });
            waits.push(wait);
            Ok(())
        };
        let result = with_retries(&POLICY, &rate_limits, budget, &clock, wait, |time| {
            assert_eq!(time, budget.attempt);
            calls += 1;
            answers.next().map_or(Ok(calls), Err)
        });
        (waits, result)
    }

    fn retry_delays(waits: &[Wait]) -> Vec<Duration> {
        waits.iter().map(|wait| if let Wait::Retry(retry) = wait { retry.delay } else { panic!("{wait:?}") }).collect()
    }

    fn pauses(waits: &[Wait]) -> Vec<Duration> {
        waits.iter().map(|wait| if let Wait::RateLimit { delay, .. } = wait { *delay } else { panic!("{wait:?}") }).collect()
    }

    #[test]
    fn retries_server_errors_with_backoff() {
        let (waits, result) = attempts(NO_WAIT, AMPLE, [503, 500, 408].map(|status| failure(status, None)).into());
        assert_eq!(result.unwrap(), 4);
        assert_eq!(retry_delays(&waits), millis(&[100, 200, 300]));
        let (waits, result) = attempts(NO_WAIT, AMPLE, [503; 9].map(|status| failure(status, None)).into());
        assert!(matches!(result, Err(Error::Http { status: 503, .. })));
        assert_eq!(waits.len(), 3);
    }

    #[test]
    fn backs_off_at_random_from_a_rate_limit_without_reset() {
        let (waits, result) = attempts(NO_WAIT, AMPLE, [429; 9].map(|status| failure(status, None)).into());
        assert!(matches!(result, Err(Error::RateLimited { reset: None, max_wait: None, .. })), "{result:?}");
        let delays = retry_delays(&waits);
        assert_eq!(delays.len(), 3);
        for (delay, base) in delays.iter().zip(millis(&[100, 200, 300])) {
            assert!((base..=base * 3 / 2).contains(delay), "{delays:?}");
        }
    }

    #[test]
    fn never_comes_back_before_retry_after() {
        // A minute is more than the longest delay: the request ends instead of being made early.
        let (waits, result) = attempts(NO_WAIT, AMPLE, vec![failure(429, Some(60))]);
        assert!(waits.is_empty());
        let Err(Error::RateLimited { reset: Some(reset), max_wait: None, .. }) = result else { panic!("{result:?}") };
        assert_eq!(reset.left, Duration::from_secs(60));

        // The same after a server error, when the time of the request allows it.
        let (waits, result) = attempts(NO_WAIT, AMPLE, vec![failure(503, Some(60))]);
        assert_eq!((retry_delays(&waits), result.unwrap()), (vec![Duration::from_secs(60)], 2));
        let short = Budget { attempt: Duration::from_secs(10), total: Duration::from_secs(30) };
        let (waits, result) = attempts(NO_WAIT, short, vec![failure(503, Some(28))]);
        assert!(waits.is_empty() && matches!(result, Err(Error::Http { status: 503, .. })), "{result:?}");
    }

    #[test]
    fn waits_for_hours_until_the_quota_resets() {
        let day = RateLimits { wait: true, max_wait: Duration::from_secs(86_400), ..NO_WAIT };
        let short = Budget { attempt: Duration::from_secs(10), total: Duration::from_secs(30) };
        // Neither the retries nor the time of a request limit these waits, and failures around
        // them are counted apart.
        let mut answers = vec![failure(503, None), failure(503, None), failure(429, Some(18_000))];
        answers.extend([503, 503, 503].map(|status| failure(status, None)));
        answers.extend([1, 18_000, 60, 60, 60].map(|after| failure(429, Some(after))));
        let (waits, result) = attempts(day, short, answers);
        assert_eq!(result.unwrap(), 12);
        let seconds: Vec<u64> =
            waits.iter().filter_map(|wait| if let Wait::RateLimit { delay, .. } = wait { Some(delay.as_secs()) } else { None }).collect();
        assert_eq!(seconds, [18_000, 1, 18_000, 60, 60, 60]);
    }

    #[test]
    fn stops_before_a_wait_above_the_maximum() {
        let hour = RateLimits { wait: true, max_wait: Duration::from_secs(3_600), ..NO_WAIT };
        let (waits, result) = attempts(hour, AMPLE, vec![failure(429, Some(3_601))]);
        assert!(waits.is_empty());
        let Err(Error::RateLimited { reset: Some(reset), max_wait: Some(max_wait), .. }) = result else { panic!("{result:?}") };
        assert_eq!((reset.left, max_wait), (Duration::from_secs(3_601), hour.max_wait));

        // The waits of a request add up.
        let (waits, result) = attempts(hour, AMPLE, vec![failure(429, Some(3_000)), failure(429, Some(3_000))]);
        assert_eq!(pauses(&waits), [Duration::from_secs(3_000)]);
        assert!(matches!(result, Err(Error::RateLimited { .. })));

        // Even with a server that always asks to come back at once.
        let (waits, result) = attempts(hour, AMPLE, (0..100_000).map(|_| failure(429, Some(0))).collect());
        assert!(matches!(result, Err(Error::RateLimited { .. })));
        assert_eq!(pauses(&waits)[..4], millis(&[100, 200, 300, 300]));
    }

    #[test]
    fn limits_the_attempts_when_the_reset_is_unknown() {
        let hour = RateLimits { wait: true, max_wait: Duration::from_secs(3_600), ..NO_WAIT };
        let (waits, result) = attempts(hour, AMPLE, [429; 9].map(|status| failure(status, None)).into());
        assert!(matches!(result, Err(Error::RateLimited { reset: None, max_wait: Some(_), .. })), "{result:?}");
        assert_eq!(waits.len(), 2, "the attempts of `blind`");
    }

    #[test]
    fn never_retries_lasting_errors() {
        let waiting = RateLimits { wait: true, max_wait: Duration::from_secs(3_600), ..NO_WAIT };
        for rate_limits in [NO_WAIT, waiting] {
            for status in [400, 401, 402, 403, 404, 422] {
                let (waits, result) = attempts(rate_limits, AMPLE, vec![failure(status, Some(1))]);
                assert!(waits.is_empty() && matches!(result, Err(Error::Http { status: given, .. }) if given == status));
            }
            let error = Error::OutOfCredit { provider: "openai".into(), message: String::new() };
            let (waits, result) = attempts(rate_limits, AMPLE, vec![Failure { error, retry_after: Some(Duration::from_secs(1)) }]);
            assert!(waits.is_empty() && matches!(result, Err(Error::OutOfCredit { .. })));
        }
    }

    #[test]
    fn tells_an_empty_account_from_a_rate_limit() {
        assert!(is_out_of_credit(
            r#"{"error":{"message":"You exceeded your current quota","type":"insufficient_quota","code":"insufficient_quota"}}"#
        ));
        assert!(!is_out_of_credit(r#"{"error":{"message":"insufficient_quota","type":"rate_limit_exceeded","code":429}}"#));
        assert!(!is_out_of_credit("insufficient_quota"));
    }

    #[test]
    fn adds_the_extra_fields_without_touching_its_own() {
        let ai = Ai {
            base_url: Some("http://localhost:1/v1".into()),
            extra_body: serde_json::from_str(
                r#"{"thinking":{"type":"disabled"},"model":"other","messages":[],"temperature":1,"response_format":{"type":"text"}}"#,
            )
            .unwrap(),
            ..Ai::default()
        };
        let request = ChatRequest { model: "m".into(), temperature: 0.5, messages: vec![Message::user("Hello")], json: true };
        let body = |ai: &Ai| Value::Object(HttpChat::from_config(Path::new("."), ai).unwrap().body(&request));
        assert_eq!(
            body(&ai),
            json!({
                "model": "m", "temperature": 0.5, "messages": [{"role": "user", "content": "Hello"}],
                "response_format": {"type": "json_object"}, "thinking": {"type": "disabled"}
            })
        );
        let ai = Ai { extra_body: serde_json::from_str(r#"{"temperature":null,"response_format":null}"#).unwrap(), ..ai };
        assert_eq!(body(&ai), json!({"model": "m", "messages": [{"role": "user", "content": "Hello"}]}));
    }

    #[test]
    fn bounds_requests_from_the_configured_timeout() {
        let limits = |seconds| Limits::for_answers_within(Duration::from_secs(seconds));
        assert_eq!(Limits::default(), limits(180));
        assert_eq!((limits(180).answer, limits(180).answer_total), (Duration::from_secs(180), Duration::from_secs(540)));
        assert_eq!(limits(30).answer_total, Duration::from_secs(300));
    }

    #[test]
    fn explains_provider_errors_without_leaking_keys() {
        let body = r#"{"error":{"message":"Incorrect API key provided: sk-proj-abcdefghijklmnop","type":"invalid_request_error","code":"invalid_api_key"}}"#;
        let message = provider_message(body);
        assert_eq!(message, "Incorrect API key provided: [redacted] (code: invalid_api_key, type: invalid_request_error)");
        assert_eq!(provider_message(r#"{"error":{"message":"No endpoints found","code":404}}"#), "No endpoints found (code: 404)");
        assert_eq!(provider_message("Bad gateway"), "Bad gateway");
        assert_eq!(provider_message(""), "no details");
        let error = Error::Http { provider: "openrouter".into(), status: 404, message: "No endpoints found".into() };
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
