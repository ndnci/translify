//! Requests that a provider leaves without an answer, on a server of this machine: each one ends
//! in a bounded time, says why it is tried again, and keeps what was translated.

#![allow(clippy::unwrap_used, reason = "clippy.toml allows it in test functions, not in the helpers around them")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde_json::Value;
use translify_ai::testing::{FakeServer, Reply};
use translify_ai::{
    CHECKPOINT_FILE, Chat, ChatRequest, Checkpoint, Error, HttpChat, Limits, Message, RetryPolicy, TranslateJob, TranslateOptions,
};
use translify_config::{Ai, Provider};

const KEY: &str = "a-key-of-no-known-shape";
/// The time of one attempt: short, but enough for this machine to answer.
const ATTEMPT: Duration = Duration::from_millis(400);

fn limits() -> Limits {
    Limits { connect: ATTEMPT, answer: ATTEMPT, answer_total: ATTEMPT * 10, check: ATTEMPT, check_total: ATTEMPT * 10 }
}

fn server(respond: impl Fn(usize, &Value) -> Reply + Send + Sync + 'static) -> FakeServer {
    FakeServer::start(respond).unwrap_or_else(|error| panic!("{error}"))
}

/// A client of `server` with short limits and two retries, and the retries it announces.
fn client(server: &FakeServer) -> (HttpChat, Arc<Mutex<Vec<String>>>) {
    let said = Arc::new(Mutex::new(Vec::new()));
    let log = said.clone();
    let retry = RetryPolicy { retries: 2, base_delay: Duration::from_millis(10), max_delay: Duration::from_millis(50) };
    let chat = HttpChat::new(Provider::OpenRouter, KEY)
        .with_base_url(server.url())
        .with_retry(retry)
        .with_limits(limits())
        .on_retry(move |retry| log.lock().unwrap().push(retry.to_string()));
    (chat, said)
}

/// Runs `work` on a thread of its own, and fails the test if it takes longer than `limit`
/// instead of hanging with it.
fn within<T: Send + 'static>(limit: Duration, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(work()));
    receiver.recv_timeout(limit).unwrap_or_else(|_| panic!("still waiting after {limit:?}"))
}

fn request() -> ChatRequest {
    ChatRequest { model: "m".into(), temperature: 0.0, messages: vec![Message::user("Hello")], json: false }
}

/// Every attempt fails for lack of time: an error that says so, after all the retries.
fn assert_gives_up(reply: Reply) {
    let server = server(move |_, _| reply.clone());
    let (chat, said) = client(&server);
    let error = within(Duration::from_secs(5), move || chat.complete(&request())).unwrap_err();
    assert!(matches!(error, Error::Timeout { .. }), "{error:?}");
    let message = error.to_string();
    assert!(message.starts_with("openrouter did not finish answering within 400 ms."), "{message}");
    assert!(message.contains("ai.request_timeout"), "{message}");
    assert_eq!(server.requests(), 3, "one attempt and two retries");
    assert_eq!(
        *said.lock().unwrap(),
        [
            "openrouter did not finish answering within 400 ms: trying again in 10 ms (retry 1 of 2)",
            "openrouter did not finish answering within 400 ms: trying again in 20 ms (retry 2 of 2)",
        ]
    );
}

#[test]
fn gives_up_on_a_server_that_never_answers() {
    assert_gives_up(Reply::Silence);
}

#[test]
fn gives_up_on_a_body_that_never_comes() {
    assert_gives_up(Reply::HeadersOnly);
}

#[test]
fn gives_up_on_spaces_without_end() {
    assert_gives_up(Reply::Spaces);
}

#[test]
fn gives_up_on_a_check_that_never_answers() {
    let server = server(|_, _| Reply::Silence);
    let (chat, said) = client(&server);
    let error = within(Duration::from_secs(5), move || chat.check()).unwrap_err().to_string();
    assert!(error.starts_with("openrouter did not list its models within 400 ms."), "{error}");
    assert_eq!(said.lock().unwrap().len(), 2);
}

#[test]
fn bounds_the_whole_request_retries_included() {
    let server = server(|_, _| Reply::Silence);
    let (chat, _) = client(&server);
    let chat = chat
        .with_retry(RetryPolicy { retries: 1_000, base_delay: Duration::from_millis(1), max_delay: Duration::from_millis(1) })
        .with_limits(Limits { answer_total: ATTEMPT * 3, ..limits() });
    let start = Instant::now();
    assert!(within(Duration::from_secs(5), move || chat.complete(&request())).is_err());
    assert!(start.elapsed() < ATTEMPT * 5, "{:?}", start.elapsed());
    assert_eq!(server.requests(), 3);
}

#[test]
fn succeeds_after_one_stall_and_announces_the_retry() {
    let server = server(|number, _| if number == 1 { Reply::Silence } else { Reply::Completion("Bonjour".into()) });
    let (chat, said) = client(&server);
    assert_eq!(within(Duration::from_secs(5), move || chat.complete(&request())).unwrap().content, "Bonjour");
    assert_eq!(said.lock().unwrap().len(), 1);
}

#[test]
fn never_repeats_the_key() {
    let server = server(|_, _| Reply::Http(500, format!("upstream refused\nBearer {KEY}")));
    let (chat, said) = client(&server);
    let error = within(Duration::from_secs(5), move || chat.complete(&request())).unwrap_err().to_string();
    let said = said.lock().unwrap().join("\n");
    assert!(error.contains("HTTP 500: upstream refused"), "{error}");
    assert!(said.starts_with("openrouter answered HTTP 500: upstream refused Bearer [redacted]: trying again"), "{said}");
    assert!(!error.contains(KEY) && !said.contains(KEY), "{error}\n{said}");
}

#[test]
fn cancelling_stops_the_wait_and_the_retries() {
    // While an answer is awaited, then while the next attempt is.
    for (reply, delay) in [(Reply::Silence, Duration::ZERO), (Reply::Http(503, String::new()), Duration::from_secs(60))] {
        let server = server(move |_, _| reply.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let (chat, _) = client(&server);
        let chat = chat
            .with_limits(Limits::for_answers_within(Duration::from_secs(60)))
            .with_retry(RetryPolicy { retries: 4, base_delay: delay, max_delay: delay })
            .with_cancel(cancel.clone());
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            cancel.store(true, Ordering::Relaxed);
        });
        let error = within(Duration::from_secs(5), move || chat.complete(&request())).unwrap_err();
        assert!(matches!(error, Error::Cancelled), "{error}");
        canceller.join().unwrap();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(server.requests(), 1, "nothing is sent after Cancel");
    }
}

/// Answers a translation prompt with every source text in capitals.
fn shout(body: &Value) -> Reply {
    let prompt = body["messages"][1]["content"].as_str().unwrap();
    let Value::Object(entries) = serde_json::from_str(&prompt[prompt.find("\n\n").unwrap()..]).unwrap() else { panic!("{prompt}") };
    let answer: IndexMap<String, String> = entries.into_iter().map(|(key, text)| (key, text.as_str().unwrap().to_uppercase())).collect();
    Reply::Completion(serde_json::to_string(&answer).unwrap())
}

#[test]
fn a_stalled_run_keeps_its_batches_and_resumes_after_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(CHECKPOINT_FILE);
    let options = TranslateOptions::from_config(&Ai { batch_size: 1, ..Ai::default() }, "en");
    let entries: IndexMap<String, String> = [("one", "One"), ("two", "Two"), ("three", "Three")].map(|(k, v)| (k.into(), v.into())).into();
    let jobs = vec![TranslateJob { language: "fr".into(), file: "fr.json".into(), entries }];

    // The first batch is answered, the second never.
    let stalling = server(|number, body| if number == 1 { shout(body) } else { Reply::Silence });
    let (chat, _) = client(&stalling);
    let mut checkpoint = Checkpoint::new(&path, "run");
    let (run_options, run_jobs) = (options.clone(), jobs.clone());
    let error = within(Duration::from_secs(5), move || {
        translify_ai::translate(&chat, &run_options, &run_jobs, Some(&mut checkpoint), &mut |_| {}).unwrap_err()
    });
    assert!(matches!(error, Error::Timeout { .. }), "{error}");
    assert_eq!(Checkpoint::summary(&path).unwrap().translated_keys, 1);

    let answering = server(|_, body| shout(body));
    let (chat, _) = client(&answering);
    let mut checkpoint = Checkpoint::resume(&path, "run").unwrap();
    let results = translify_ai::translate(&chat, &options, &jobs, Some(&mut checkpoint), &mut |_| {}).unwrap();
    assert_eq!(answering.requests(), 2, "the first batch is not paid for again");
    assert_eq!(results[0].translations.values().collect::<Vec<_>>(), ["ONE", "TWO", "THREE"]);
    assert!(!path.exists());
}
