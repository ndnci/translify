//! Any OpenAI-compatible service, and its rate limits, on a server of this machine: what is
//! sent, what is waited for, and what is kept. Hours pass at once, on a fake clock.

#![allow(clippy::unwrap_used, reason = "clippy.toml allows it in test functions, not in the helpers around them")]

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use indexmap::IndexMap;
use serde_json::{Value, json};
use translify_ai::testing::{FakeClock, FakeServer, Reply};
use translify_ai::{
    CHECKPOINT_FILE, Chat, ChatRequest, Checkpoint, Clock, Error, HttpChat, Message, Pause, TranslateJob, TranslateOptions,
};
use translify_config::{Ai, Provider};

const FIVE_HOURS: Duration = Duration::from_secs(18_000);
const KEY: &str = "a-key-of-no-known-shape";

fn server(respond: impl Fn(usize, &Value) -> Reply + Send + Sync + 'static) -> FakeServer {
    FakeServer::start(respond).unwrap()
}

/// The `ai` configuration of a compatible service at `server`, waiting for rate limits.
fn ai(server: &FakeServer) -> Ai {
    Ai {
        base_url: Some(format!("{}/v1/", server.url())),
        model: "vendor/any-model:1b".into(),
        wait_on_rate_limit: true,
        batch_size: 1,
        ..Ai::default()
    }
}

/// A project whose `.env` holds the keys of several services.
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), format!("OPENAI_API_KEY=sk-openai\nOPENROUTER_API_KEY=sk-or-x\nGATEWAY_KEY={KEY}\n")).unwrap();
    dir
}

/// A client of `ai` on a fake clock, and the pauses it tells.
fn client(root: &Path, ai: &Ai) -> (HttpChat, Arc<FakeClock>, Arc<Mutex<Vec<Pause>>>) {
    let (clock, pauses) = (Arc::new(FakeClock::default()), Arc::new(Mutex::new(Vec::new())));
    let told = pauses.clone();
    let chat =
        HttpChat::from_config(root, ai).unwrap().with_clock(clock.clone()).on_pause(move |pause| told.lock().unwrap().push(pause.clone()));
    (chat, clock, pauses)
}

fn request() -> ChatRequest {
    ChatRequest { model: "vendor/any-model:1b".into(), temperature: 0.0, messages: vec![Message::user("Hello")], json: true }
}

fn limited(retry_after: impl Into<String>) -> Reply {
    Reply::HttpWith(429, ("Retry-After", retry_after.into()), json!({"error": {"message": "window used up"}}).to_string())
}

/// Answers a translation prompt with every source text in capitals.
fn shout(body: &Value) -> Reply {
    let prompt = body["messages"][1]["content"].as_str().unwrap();
    let entries: IndexMap<String, String> = serde_json::from_str(&prompt[prompt.find("\n\n").unwrap()..]).unwrap();
    let answer: IndexMap<String, String> = entries.into_iter().map(|(key, text)| (key, text.to_uppercase())).collect();
    Reply::Completion(serde_json::to_string(&answer).unwrap())
}

fn jobs() -> Vec<TranslateJob> {
    let entries = [("one", "One"), ("two", "Two"), ("three", "Three")].map(|(key, text)| (key.into(), text.into())).into();
    vec![TranslateJob { language: "fr".into(), file: "fr.json".into(), entries }]
}

#[test]
fn calls_the_configured_endpoint_with_its_own_key_and_fields() {
    let (dir, server) = (project(), server(|_, _| Reply::Completion("Bonjour".into())));
    let ai = Ai {
        api_key_env: Some("GATEWAY_KEY".into()),
        extra_body: serde_json::from_str(r#"{"thinking": {"type": "disabled"}}"#).unwrap(),
        ..ai(&server)
    };
    let (chat, _, _) = client(dir.path(), &ai);
    chat.check().unwrap();
    assert_eq!(chat.complete(&request()).unwrap().content, "Bonjour");
    let received = server.received();
    assert_eq!(received.iter().map(|request| request.path.as_str()).collect::<Vec<_>>(), ["/v1/models", "/v1/chat/completions"]);
    assert!(received.iter().all(|request| request.authorization.as_deref() == Some(&format!("Bearer {KEY}"))));
    let body = &received[1].body;
    assert_eq!((&body["model"], &body["thinking"]), (&json!("vendor/any-model:1b"), &json!({"type": "disabled"})));
    assert_eq!(body["response_format"], json!({"type": "json_object"}));
}

#[test]
fn never_sends_the_key_of_another_provider() {
    let (dir, server) = (project(), server(|_, _| Reply::Completion("Bonjour".into())));
    // The keys of OpenAI and OpenRouter are there: they are not for this service.
    for provider in [Provider::OpenAi, Provider::OpenRouter] {
        client(dir.path(), &Ai { provider, ..ai(&server) }).0.complete(&request()).unwrap();
    }
    assert!(server.received().iter().all(|request| request.authorization.is_none()));

    // A key that is named and missing stops everything instead of another one being tried.
    let missing = Ai { api_key_env: Some("TRANSLIFY_TEST_MISSING_GATEWAY_KEY".into()), ..ai(&server) };
    let error = HttpChat::from_config(dir.path(), &missing).unwrap_err();
    assert!(matches!(&error, Error::MissingApiKey { variable, .. } if variable == "TRANSLIFY_TEST_MISSING_GATEWAY_KEY"), "{error}");
    assert_eq!(server.requests(), 2);
}

#[test]
fn skips_the_list_of_models_when_asked() {
    let (dir, server) = (project(), server(|_, _| Reply::Http(403, "this key cannot list models".into())));
    let error = client(dir.path(), &ai(&server)).0.check().unwrap_err().to_string();
    assert!(error.contains("this key cannot list models. ") && error.contains("set ai.check_models to false"), "{error}");
    assert_eq!(server.requests(), 1);
    client(dir.path(), &Ai { check_models: false, ..ai(&server) }).0.check().unwrap();
    assert_eq!(server.requests(), 1, "nothing is sent");
}

#[test]
fn waits_for_hours_then_goes_on_by_itself() {
    let dir = project();
    let date = |at: SystemTime| httpdate::fmt_http_date(at);
    // The same five hours, in seconds and as a date.
    let clock_start = SystemTime::now();
    for retry_after in ["18000".to_owned(), date(clock_start + FIVE_HOURS)] {
        let server = server(move |number, body| if number == 2 { limited(retry_after.clone()) } else { shout(body) });
        let ai = ai(&server);
        let (chat, clock, pauses) = client(dir.path(), &ai);
        let options = TranslateOptions::from_config(&ai, "en");
        let start = Instant::now();
        let results = translify_ai::translate(&chat, &options, &jobs(), None, &mut |_| {}).unwrap();
        assert_eq!(results[0].translations.values().collect::<Vec<_>>(), ["ONE", "TWO", "THREE"]);
        assert_eq!(server.requests(), 4, "three batches, one of them asked twice");
        assert!(start.elapsed() < Duration::from_secs(20), "the clock is a fake one");
        let waited = clock.elapsed();
        assert!((FIVE_HOURS - Duration::from_secs(2)..=FIVE_HOURS + Duration::from_secs(60)).contains(&waited), "{waited:?}");

        let pauses = pauses.lock().unwrap();
        let (first, last) = (&pauses[0], &pauses[pauses.len() - 1]);
        let text = first.to_string();
        assert!(text.starts_with("127.0.0.1:"), "{text}");
        assert!(text.contains("answered HTTP 429: window used up: trying again at "), "{text}");
        assert!(text.ends_with(" (1 of 3 done, 2 left)"), "{text}");
        assert_eq!((last.left, last.until), (Duration::ZERO, first.until));
        assert!(pauses.windows(2).all(|pair| pair[0].left > pair[1].left), "counted down");
    }
}

#[test]
fn stops_when_the_wait_is_too_long_and_resumes_later() {
    let dir = project();
    let path = dir.path().join(CHECKPOINT_FILE);
    let limiting = server(|number, body| if number == 1 { shout(body) } else { limited("18000") });
    // Four hours allowed, then no wait at all: the time to come back is told in both cases.
    for (wait, advice) in [(true, "would exceed ai.max_rate_limit_wait (4 h)"), (false, "set ai.wait_on_rate_limit")] {
        let ai = Ai { wait_on_rate_limit: wait, max_rate_limit_wait: 14_400, ..ai(&limiting) };
        let (chat, clock, pauses) = client(dir.path(), &ai);
        let mut checkpoint = Checkpoint::resume(&path, "run").unwrap_or_else(|| Checkpoint::new(&path, "run"));
        let error = translify_ai::translate(&chat, &TranslateOptions::from_config(&ai, "en"), &jobs(), Some(&mut checkpoint), &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("The limit resets at ") && error.contains(", in 5 h") && error.contains(advice), "{error}");
        assert_eq!((clock.elapsed(), pauses.lock().unwrap().len()), (Duration::ZERO, 0), "stopped at once");
        assert_eq!(Checkpoint::summary(&path).unwrap().translated_keys, 1);
    }
    assert_eq!(limiting.requests(), 3, "a batch, then one refused in each run");

    let answering = server(|_, body| shout(body));
    let ai = ai(&answering);
    let (chat, _, _) = client(dir.path(), &ai);
    let mut checkpoint = Checkpoint::resume(&path, "run").unwrap();
    let results =
        translify_ai::translate(&chat, &TranslateOptions::from_config(&ai, "en"), &jobs(), Some(&mut checkpoint), &mut |_| {}).unwrap();
    assert_eq!(results[0].translations.len(), 3);
    assert_eq!(answering.requests(), 2, "the first batch is not translated again");
    assert!(!path.exists());
}

#[test]
fn a_long_wait_can_be_cancelled() {
    let (dir, server) = (project(), server(|_, _| limited("18000")));
    let cancel = Arc::new(AtomicBool::new(false));
    let (chat, clock, _) = client(dir.path(), &ai(&server));
    let cancelled = cancel.clone();
    let chat = chat.with_cancel(cancel).on_pause(move |pause| {
        if pause.left <= Duration::from_secs(10_000) {
            cancelled.store(true, Ordering::Relaxed);
        }
    });
    assert!(matches!(chat.complete(&request()), Err(Error::Cancelled)));
    assert!((Duration::from_secs(8_000)..Duration::from_secs(8_002)).contains(&clock.elapsed()), "{:?}", clock.elapsed());
    assert_eq!(server.requests(), 1);
}

#[test]
fn never_waits_for_a_refused_key_or_an_empty_account() {
    let dir = project();
    let no_credit = json!({"error": {"message": "check your plan", "code": "insufficient_quota"}}).to_string();
    for (status, body) in [(401, String::new()), (402, String::new()), (403, String::new()), (429, no_credit)] {
        let server = server(move |_, _| Reply::HttpWith(status, ("Retry-After", "60".into()), body.clone()));
        let (chat, clock, pauses) = client(dir.path(), &ai(&server));
        let error = chat.complete(&request()).unwrap_err().to_string();
        assert!(error.contains(&format!("answered HTTP {status}")), "{error}");
        assert_eq!((server.requests(), clock.elapsed(), pauses.lock().unwrap().len()), (1, Duration::ZERO, 0), "{error}");
    }
}

#[test]
fn reads_an_answer_in_a_markdown_fence() {
    let server = server(|_, _| Reply::Completion("```json\n{\"one\": \"UN\"}\n```".into()));
    let (dir, ai) = (project(), ai(&server));
    let batch = translify_ai::translate_batch(
        &client(dir.path(), &ai).0,
        &TranslateOptions::from_config(&ai, "en"),
        "fr",
        &[("one".to_owned(), "One".to_owned())].into(),
    );
    assert_eq!(batch.unwrap().translations["one"], "UN");
}
