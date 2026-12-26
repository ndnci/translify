// cspell:ignore Accueil Bienvenue Enregistrez Startseite Willkommen
//! `translate` and `review` with a fake model: what they write, what they ask, and how they
//! end. No request reaches the network.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;
use translify_ai::testing::{FakeChat, FakeClock, FakeServer, Reply};
use translify_ai::{CHECKPOINT_FILE, Chat, ChatRequest, Clock, Error, HttpChat, Limits, RateLimits, RetryPolicy};
use translify_cli::project::{self, Project};
use translify_cli::review::{self, ReviewArgs};
use translify_cli::translate::{self, TranslateArgs};
use translify_config::Provider;

const CONFIG: &str = "translations:\n  default_language: en\n  files: [\"messages/**/*.json\"]\nai:\n  batch_size: 1\n";
const EN: &str =
    "{\n  \"home\": {\n    \"title\": \"Welcome {name}\",\n    \"save\": \"Save your changes\"\n  },\n  \"nav\": \"Home\"\n}\n";
const FR: &str = "{\n    \"home\": {\n        \"title\": \"Bienvenue\"\n    },\n    \"nav\": \"\"\n}\n";

fn setup(extra: &[(&str, &str)]) -> (TempDir, Project) {
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    let mut files = vec![(".translify/config.yml", CONFIG), ("messages/en.json", EN), ("messages/fr.json", FR)];
    files.extend_from_slice(extra);
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap_or(dir.path())).unwrap_or_else(|error| panic!("{error}"));
        fs::write(path, text).unwrap_or_else(|error| panic!("{error}"));
    }
    let project = project::open(dir.path(), None).unwrap_or_else(|error| panic!("{error}"));
    (dir, project)
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{error}"))
}

/// The JSON a prompt ends with, after `marker` and the end of its line.
fn prompt_json(request: &ChatRequest, marker: &str) -> Value {
    let prompt = &request.messages[1].content;
    let start = prompt.find(marker).unwrap_or_else(|| panic!("no {marker} in {prompt}"));
    let json = prompt[start..].split_once('\n').map_or("", |(_, json)| json);
    serde_json::from_str(json.trim()).unwrap_or_else(|error| panic!("{error}"))
}

/// A translator answering `[language] source` for every value, counting its requests, and
/// failing the request numbered `fail_at` (1-based) if any.
fn translator(calls: Rc<Cell<usize>>, fail_at: Option<usize>) -> FakeChat<'static> {
    FakeChat::new(move |request| {
        calls.set(calls.get() + 1);
        if Some(calls.get()) == fail_at {
            return Err(Error::Http { provider: "openai".into(), status: 400, message: "simulated failure".into() });
        }
        let target = request.messages[1].content.split('"').nth(3).unwrap_or_default().to_owned();
        let Value::Object(entries) = prompt_json(request, "Translate the following JSON") else { panic!("not an object") };
        let answer: serde_json::Map<String, Value> =
            entries.into_iter().map(|(key, value)| (key, json!(format!("[{target}] {}", value.as_str().unwrap_or_default())))).collect();
        Ok(Value::Object(answer).to_string())
    })
}

fn run_translate(project: &Project, args: &TranslateArgs, chat: FakeChat<'static>, input: Option<&str>) -> ExitCode {
    let chat = std::cell::RefCell::new(Some(chat));
    let connect =
        || -> Result<Box<dyn Chat>, Error> { Ok(Box::new(chat.borrow_mut().take().unwrap_or_else(|| panic!("connected twice")))) };
    let mut answers = input.map(str::as_bytes);
    let input = answers.as_mut().map(|answers| answers as &mut dyn std::io::BufRead);
    translate::run(project, args, &connect, input).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn translate_writes_the_missing_and_empty_keys_keeping_the_formatting() {
    let (dir, project) = setup(&[]);
    let calls = Rc::new(Cell::new(0));
    let code = run_translate(&project, &TranslateArgs::default(), translator(calls.clone(), None), None);
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(calls.get(), 2, "one key per batch: home.save and nav");
    assert_eq!(
        read(dir.path(), "messages/fr.json"),
        "{\n    \"home\": {\n        \"title\": \"Bienvenue\",\n        \"save\": \"[fr] Save your changes\"\n    },\n    \"nav\": \"[fr] Home\"\n}\n"
    );
    assert!(!dir.path().join(CHECKPOINT_FILE).exists());

    let code = run_translate(&project, &TranslateArgs::default(), translator(Rc::new(Cell::new(0)), Some(1)), None);
    assert_eq!(code, ExitCode::SUCCESS, "nothing left to translate: no request");
}

#[test]
fn translate_all_replaces_existing_translations_of_the_chosen_languages_only() {
    let de = "{\"home\": {\"title\": \"Willkommen {name}\"}}";
    let (dir, project) = setup(&[("messages/de.json", de)]);
    let args = TranslateArgs { all: true, locale: vec!["fr".into()], ..TranslateArgs::default() };
    let calls = Rc::new(Cell::new(0));
    assert_eq!(run_translate(&project, &args, translator(calls.clone(), None), None), ExitCode::SUCCESS);
    assert_eq!(calls.get(), 3);
    assert!(read(dir.path(), "messages/fr.json").contains("\"title\": \"[fr] Welcome {name}\""));
    assert_eq!(read(dir.path(), "messages/de.json"), de);

    let args = TranslateArgs { file: vec!["messages/de.json".into()], dry_run: true, ..TranslateArgs::default() };
    let connect = || -> Result<Box<dyn Chat>, Error> { panic!("a dry run does not connect") };
    assert_eq!(translate::run(&project, &args, &connect, None).unwrap(), ExitCode::SUCCESS);
    let args = TranslateArgs { file: vec!["messages/nope.json".into()], ..TranslateArgs::default() };
    assert!(translate::run(&project, &args, &connect, None).is_err());
}

#[test]
fn translate_resumes_a_failed_run_from_its_checkpoint() {
    let (dir, project) = setup(&[]);
    let code = run_translate(&project, &TranslateArgs::default(), translator(Rc::new(Cell::new(0)), Some(2)), None);
    assert_eq!(code, ExitCode::FAILURE);
    assert!(dir.path().join(CHECKPOINT_FILE).exists());
    assert_eq!(read(dir.path(), "messages/fr.json"), FR, "a file is written once all its batches are translated");

    // Declining in a terminal starts over: both keys are translated again.
    let calls = Rc::new(Cell::new(0));
    let code = run_translate(&project, &TranslateArgs::default(), translator(calls.clone(), Some(2)), Some("n\n"));
    assert_eq!(code, ExitCode::FAILURE);
    assert_eq!(calls.get(), 2);

    // Outside a terminal, the saved batch is reused: one request is left.
    let calls = Rc::new(Cell::new(0));
    let code = run_translate(&project, &TranslateArgs::default(), translator(calls.clone(), None), None);
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(calls.get(), 1);
    assert!(read(dir.path(), "messages/fr.json").contains("\"save\": \"[fr] Save your changes\""));
    assert!(!dir.path().join(CHECKPOINT_FILE).exists());
}

/// A project holding only `files`, on top of the configuration.
fn project_of(files: &[(&str, &str)]) -> (TempDir, Project) {
    let (dir, project) = setup(files);
    for path in ["messages/en.json", "messages/fr.json"] {
        fs::remove_file(dir.path().join(path)).unwrap_or_else(|error| panic!("{error}"));
    }
    (dir, project)
}

#[test]
fn translate_gives_each_catalog_the_texts_of_its_own_folder() {
    let (dir, project) = project_of(&[
        ("messages/extension/en.json", r#"{"pair":{"title":"Pair"}}"#),
        ("messages/extension/fr.json", "{}"),
        ("messages/mobile/en.json", r#"{"scan":{"title":"Scan","help":"Help"},"name":"Mobile"}"#),
        ("messages/mobile/fr.json", "{}"),
        ("messages/web/en.json", r#"{"a":"A","b":"B","name":"Web"}"#),
        ("messages/web/fr.json", "{}"),
    ]);
    let calls = Rc::new(Cell::new(0));
    assert_eq!(run_translate(&project, &TranslateArgs::default(), translator(calls.clone(), None), None), ExitCode::SUCCESS);
    assert_eq!(calls.get(), 7, "one key per batch: 1 + 3 + 3");
    let json = |path: &str| serde_json::from_str::<Value>(&read(dir.path(), path)).unwrap();
    assert_eq!(json("messages/extension/fr.json"), json!({"pair": {"title": "[fr] Pair"}}));
    assert_eq!(json("messages/mobile/fr.json"), json!({"scan": {"title": "[fr] Scan", "help": "[fr] Help"}, "name": "[fr] Mobile"}));
    assert_eq!(json("messages/web/fr.json"), json!({"a": "[fr] A", "b": "[fr] B", "name": "[fr] Web"}));
}

#[test]
fn translate_pairs_language_folders_within_their_application() {
    let config = CONFIG.replace("messages/**/*.json", "apps/*/messages/**/*.json");
    let (dir, project) = project_of(&[
        (".translify/config.yml", &config),
        ("apps/api/messages/en/common.json", r#"{"x":"X","y":"Y","z":"Z"}"#),
        ("apps/api/messages/fr/common.json", "{}"),
        ("apps/web/messages/en/common.json", r#"{"title":"Home"}"#),
        ("apps/web/messages/fr/common.json", "{}"),
    ]);
    let args = TranslateArgs { file: vec!["apps/web/messages/fr/common.json".into()], ..TranslateArgs::default() };
    let calls = Rc::new(Cell::new(0));
    assert_eq!(run_translate(&project, &args, translator(calls.clone(), None), None), ExitCode::SUCCESS);
    assert_eq!(calls.get(), 1);
    assert_eq!(run_translate(&project, &TranslateArgs::default(), translator(calls.clone(), None), None), ExitCode::SUCCESS);
    assert_eq!(calls.get(), 4);
    let json = |path: &str| serde_json::from_str::<Value>(&read(dir.path(), path)).unwrap();
    assert_eq!(json("apps/api/messages/fr/common.json"), json!({"x": "[fr] X", "y": "[fr] Y", "z": "[fr] Z"}));
    assert_eq!(json("apps/web/messages/fr/common.json"), json!({"title": "[fr] Home"}));
}

/// A reviewer: `home.title` scores 40 with a suggestion, `nav` 60 without, the rest 95. Fails
/// for `fail_language`.
fn reviewer(calls: Rc<Cell<usize>>, fail_language: Option<&'static str>) -> FakeChat<'static> {
    FakeChat::new(move |request| {
        calls.set(calls.get() + 1);
        if fail_language.is_some_and(|language| request.messages[1].content.contains(&format!("to \"{language}\""))) {
            return Err(Error::Http { provider: "openai".into(), status: 500, message: "simulated failure".into() });
        }
        let Value::Array(items) = prompt_json(request, "Items to review (") else { panic!("not an array") };
        let reviews: Vec<Value> = items
            .iter()
            .map(|item| {
                let key = item["key"].as_str().unwrap_or_default();
                match key {
                    "home.title" => json!({"key": key, "score": 40, "issues": [{"category": "meaning", "explanation": "Drops the name."}], "suggestion": "Bienvenue {name}"}),
                    "nav" => json!({"key": key, "score": 60, "issues": []}),
                    _ => json!({"key": key, "score": 95, "issues": []}),
                }
            })
            .collect();
        Ok(json!({ "reviews": reviews }).to_string())
    })
}

const FR_REVIEWED: &str = "{\n    \"home\": {\n        \"title\": \"Bienvenue\",\n        \"save\": \"Enregistrez vos modifications\"\n    },\n    \"nav\": \"Accueil\"\n}\n";

fn run_review(project: &Project, args: &ReviewArgs, chat: &FakeChat<'_>, input: Option<&str>) -> ExitCode {
    let mut answers = input.map(str::as_bytes);
    let input = answers.as_mut().map(|answers| answers as &mut dyn std::io::BufRead);
    review::run(project, args, chat, input, false).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn review_reports_outside_a_terminal_and_fails_below_the_threshold() {
    let (dir, project) = setup(&[("messages/fr.json", FR_REVIEWED)]);
    let args = ReviewArgs { output: Some(dir.path().join("review.json")), ..ReviewArgs::default() };
    let calls = Rc::new(Cell::new(0));
    let chat = reviewer(calls.clone(), None);
    assert_eq!(run_review(&project, &args, &chat, None), ExitCode::FAILURE);
    assert_eq!(read(dir.path(), "messages/fr.json"), FR_REVIEWED, "nothing is accepted without --yes");
    let report: Value = serde_json::from_str(&read(dir.path(), "review.json")).unwrap();
    assert_eq!(report["languages"][0]["language"], "fr");
    assert_eq!(report["languages"][0]["reviewed"], 3);
    let items: Vec<&str> = report["languages"][0]["items"].as_array().unwrap().iter().map(|item| item["key"].as_str().unwrap()).collect();
    assert_eq!(items, ["home.title", "nav"]);
    assert!(dir.path().join(".translify/review.json").exists());

    // The cache answers the second run; with a lower threshold nothing is below it.
    let args = ReviewArgs { min_score: 30, ..ReviewArgs::default() };
    let requests = calls.get();
    assert_eq!(run_review(&project, &args, &chat, None), ExitCode::SUCCESS);
    assert_eq!(calls.get(), requests);
}

#[test]
fn review_yes_writes_the_suggestions_in_place_unless_dry_run() {
    let (dir, project) = setup(&[("messages/fr.json", FR_REVIEWED)]);
    let chat = reviewer(Rc::new(Cell::new(0)), None);
    let args = ReviewArgs { yes: true, dry_run: true, no_cache: true, ..ReviewArgs::default() };
    assert_eq!(run_review(&project, &args, &chat, None), ExitCode::SUCCESS);
    assert_eq!(read(dir.path(), "messages/fr.json"), FR_REVIEWED);
    assert!(!dir.path().join(".translify/review.json").exists(), "--no-cache saves nothing");

    let args = ReviewArgs { yes: true, ..ReviewArgs::default() };
    assert_eq!(run_review(&project, &args, &chat, None), ExitCode::SUCCESS);
    assert_eq!(read(dir.path(), "messages/fr.json"), FR_REVIEWED.replace("\"Bienvenue\"", "\"Bienvenue {name}\""));
}

#[test]
fn review_goes_through_suggestions_one_by_one_in_a_terminal() {
    let split_fr = "{\n  \"home\": {\n    \"title\": \"Bienvenue\"\n  }\n}\n";
    let (dir, project) = setup(&[
        ("messages/en.json", "{\"home\": {\"title\": \"Welcome {name}\"}, \"nav\": \"Home\"}"),
        ("messages/fr.json", "{\"nav\": \"Accueil\"}"),
        ("messages/fr/home.json", split_fr),
        ("messages/de.json", "{\"home\": {\"title\": \"Willkommen\"}, \"nav\": \"Startseite\"}"),
    ]);
    let chat = reviewer(Rc::new(Cell::new(0)), None);
    // Languages come in catalog order: de rejected, then fr edited.
    let code = run_review(&project, &ReviewArgs::default(), &chat, Some("o\nr\ne\nBienvenue, {name}\n"));
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(read(dir.path(), "messages/fr/home.json"), "{\n  \"home\": {\n    \"title\": \"Bienvenue, {name}\"\n  }\n}\n");
    assert_eq!(read(dir.path(), "messages/fr.json"), "{\"nav\": \"Accueil\"}");
    assert_eq!(read(dir.path(), "messages/de.json"), "{\"home\": {\"title\": \"Willkommen\"}, \"nav\": \"Startseite\"}");

    let code = run_review(&project, &ReviewArgs { languages: vec!["de".into()], ..ReviewArgs::default() }, &chat, Some("a\n"));
    assert_eq!(code, ExitCode::SUCCESS);
    assert_eq!(read(dir.path(), "messages/de.json"), "{\"home\": {\"title\": \"Bienvenue {name}\"}, \"nav\": \"Startseite\"}");
}

#[test]
fn review_tells_which_texts_it_leaves_out_with_several_catalogs() {
    let (_dir, project) = project_of(&[
        ("messages/mobile/en.json", r#"{"title":"Scan","ok":"OK"}"#),
        ("messages/mobile/fr.json", r#"{"ok":"OK"}"#),
        ("messages/web/en.json", r#"{"title":"Home","ok":"OK"}"#),
    ]);
    let message = review::conflicts_message(&project.catalogs().unwrap()).unwrap();
    assert!(message.starts_with("1 key has different texts"), "{message}");
    assert!(message.contains("title in messages/mobile/en.json, messages/web/en.json"), "{message}");
    let (_dir, project) = setup(&[]);
    assert_eq!(review::conflicts_message(&project.catalogs().unwrap()), None);
}

#[test]
fn translate_refuses_a_file_whose_catalog_has_no_source() {
    let (dir, project) = project_of(&[
        ("messages/admin/fr.json", "{}"),
        ("messages/mobile/en.json", r#"{"scan":"Scan"}"#),
        ("messages/mobile/fr.json", "{}"),
        ("messages/web/en.json", r#"{"home":"Home"}"#),
    ]);
    let connect = || -> Result<Box<dyn Chat>, Error> { panic!("nothing is sent") };
    let error = translate::run(&project, &TranslateArgs::default(), &connect, None).unwrap_err().to_string();
    assert!(error.contains("messages/admin/fr.json") && error.contains("messages/mobile/en.json, messages/web/en.json"), "{error}");
    assert_eq!(read(dir.path(), "messages/admin/fr.json"), "{}");

    let args = TranslateArgs { file: vec!["messages/mobile/fr.json".into()], ..TranslateArgs::default() };
    assert_eq!(run_translate(&project, &args, translator(Rc::new(Cell::new(0)), None), None), ExitCode::SUCCESS);
    assert_eq!(serde_json::from_str::<Value>(&read(dir.path(), "messages/mobile/fr.json")).unwrap(), json!({"scan": "[fr] Scan"}));
}

#[test]
fn review_keeps_the_verdicts_paid_for_when_a_language_fails() {
    let (dir, project) = setup(&[("messages/fr.json", FR_REVIEWED), ("messages/de.json", "{\"nav\": \"Startseite\"}")]);
    let calls = Rc::new(Cell::new(0));
    let args = ReviewArgs { languages: vec!["fr".into(), "de".into()], ..ReviewArgs::default() };
    assert_eq!(run_review(&project, &args, &reviewer(calls.clone(), Some("de")), None), ExitCode::FAILURE);
    assert!(dir.path().join(".translify/review.json").exists());

    // fr comes from the cache, but for nav: a score below the threshold left without
    // suggestion is asked again.
    let chat = reviewer(calls.clone(), None);
    assert_eq!(run_review(&project, &args, &chat, None), ExitCode::FAILURE);
    let keys: Vec<Vec<String>> = chat
        .requests()
        .iter()
        .map(|request| {
            let items = prompt_json(request, "Items to review (");
            items.as_array().unwrap().iter().map(|item| item["key"].as_str().unwrap().to_owned()).collect()
        })
        .collect();
    assert_eq!(keys, [vec!["nav".to_owned()], vec!["nav".to_owned()]]);

    let unknown = ReviewArgs { languages: vec!["it".into()], ..ReviewArgs::default() };
    assert!(review::run(&project, &unknown, &reviewer(calls, None), None, false).is_err());
}

#[test]
fn translate_ends_when_the_provider_stalls_and_resumes_after_its_last_batch() {
    let (dir, project) = setup(&[]);
    let answer = |body: &Value| {
        let prompt = body["messages"][1]["content"].as_str().unwrap_or_default();
        let entries: Value = serde_json::from_str(&prompt[prompt.find("\n\n").unwrap_or_default()..]).unwrap_or_default();
        Reply::Completion(entries.to_string())
    };
    let run = |server: &FakeServer| {
        let connect = || -> Result<Box<dyn Chat>, Error> {
            let attempt = Duration::from_millis(400);
            let limits = Limits { answer: attempt, answer_total: attempt * 5, ..Limits::default() };
            let retry = RetryPolicy { retries: 1, base_delay: Duration::from_millis(5), max_delay: Duration::from_millis(5) };
            Ok(Box::new(HttpChat::new(Provider::OpenRouter, "key").with_base_url(server.url()).with_limits(limits).with_retry(retry)))
        };
        translate::run(&project, &TranslateArgs { no_details: true, ..TranslateArgs::default() }, &connect, None).unwrap()
    };

    let stalling = FakeServer::start(move |number, body| if number == 1 { answer(body) } else { Reply::Silence }).unwrap();
    let start = Instant::now();
    assert_eq!(run(&stalling), ExitCode::FAILURE);
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    assert_eq!(stalling.requests(), 3, "a batch, then one tried twice");
    assert!(dir.path().join(CHECKPOINT_FILE).exists());

    let answering = FakeServer::start(move |_, body| answer(body)).unwrap();
    assert_eq!(run(&answering), ExitCode::SUCCESS);
    assert_eq!(answering.requests(), 1, "the finished batch is not translated again");
    assert!(read(dir.path(), "messages/fr.json").contains("\"nav\": \"Home\""));
}

#[test]
fn translate_keeps_its_checkpoint_when_only_the_waiting_changes() {
    let (dir, project) = setup(&[]);
    let stopped = |project: &Project| {
        assert_eq!(run_translate(project, &TranslateArgs::default(), translator(Rc::default(), Some(2)), None), ExitCode::FAILURE);
    };
    // The requests of the next run with this configuration: one when it resumes, two when not.
    let next = |ai: &str| {
        fs::write(dir.path().join(".translify/config.yml"), format!("{CONFIG}{ai}")).unwrap();
        let calls = Rc::new(Cell::new(0));
        let project = project::open(dir.path(), None).unwrap();
        assert_eq!(run_translate(&project, &TranslateArgs::default(), translator(calls.clone(), None), None), ExitCode::SUCCESS);
        fs::write(dir.path().join("messages/fr.json"), FR).unwrap();
        calls.get()
    };
    stopped(&project);
    assert_eq!(next("  wait_on_rate_limit: true\n  max_rate_limit_wait: 60\n  check_models: false\n  api_key_env: OTHER_KEY\n"), 1);
    stopped(&project);
    assert_eq!(next("  base_url: https://gateway.example.com/v1\n"), 2, "another service");
    stopped(&project);
    assert_eq!(next("  extra_body: {reasoning_effort: none}\n"), 2, "other answers");
}

#[test]
fn translate_waits_for_the_quota_and_ends_without_help() {
    let (dir, project) = setup(&[]);
    let server = FakeServer::start(|number, body| {
        let prompt = body["messages"][1]["content"].as_str().unwrap_or_default();
        match number {
            2 => Reply::HttpWith(429, ("Retry-After", "18000".into()), "quota used up".into()),
            _ => Reply::Completion(prompt[prompt.find("\n\n").unwrap_or_default()..].trim().to_owned()),
        }
    })
    .unwrap();
    let clock = Arc::new(FakeClock::default());
    let connect = || -> Result<Box<dyn Chat>, Error> {
        let limits = RateLimits::waiting_up_to(Duration::from_secs(21_600));
        let chat = HttpChat::new(Provider::OpenAi, "key").with_base_url(server.url());
        Ok(Box::new(chat.with_rate_limits(limits).with_clock(clock.clone())))
    };
    assert_eq!(translate::run(&project, &TranslateArgs::default(), &connect, None).unwrap(), ExitCode::SUCCESS);
    assert_eq!((server.requests(), clock.elapsed()), (3, Duration::from_secs(18_000)));
    assert!(read(dir.path(), "messages/fr.json").contains("\"nav\": \"Home\""));
    assert!(!dir.path().join(CHECKPOINT_FILE).exists());
}
