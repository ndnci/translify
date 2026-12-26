// cspell:ignore Anmelden Bienvenue Connexion Créer Enregistrez espace modifications Ouvrir Partager Renommer Supprimer travail votre Willkommen

use std::cell::Cell;

use serde_json::{Value, json};

use super::*;
use crate::testing::FakeChat;

fn map(pairs: &[(&str, &str)]) -> IndexMap<String, String> {
    pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
}

fn source() -> IndexMap<String, String> {
    map(&[("home.title", "Welcome {name}"), ("home.save", "Save your changes"), ("auth.login", "Sign in")])
}

fn targets() -> IndexMap<String, IndexMap<String, String>> {
    [
        ("en".to_owned(), source()),
        ("fr".to_owned(), map(&[("home.title", "Bienvenue"), ("home.save", "Enregistrez vos modifications"), ("auth.login", "Connexion")])),
        ("de".to_owned(), map(&[("home.title", "Willkommen {name}"), ("auth.login", "Anmelden")])),
    ]
    .into_iter()
    .collect()
}

fn options() -> ReviewOptions {
    ReviewOptions { languages: vec!["fr".into()], ..ReviewOptions::from_config(&Ai::default(), "en") }
}

/// The items of a review prompt.
fn prompt_items(request: &ChatRequest) -> Vec<Value> {
    let prompt = &request.messages[1].content;
    let start = prompt.find("Items to review (").unwrap();
    let json = &prompt[start..][prompt[start..].find('\n').unwrap() + 1..];
    serde_json::from_str::<Vec<Value>>(json).unwrap()
}

/// A reviewer that scores every item with `verdict(key)`: a score and a suggestion.
fn reviewer<'a>(verdict: impl Fn(&str) -> (u8, Option<&'a str>) + 'a) -> FakeChat<'a> {
    FakeChat::new(move |request| {
        let reviews: Vec<Value> = prompt_items(request)
            .iter()
            .map(|item| {
                let key = item["key"].as_str().unwrap();
                let (score, suggestion) = verdict(key);
                let issues = if score < 80 { json!([{"category": "meaning", "explanation": "Drops the name."}]) } else { json!([]) };
                json!({ "key": key, "score": score, "issues": issues, "suggestion": suggestion })
            })
            .collect();
        Ok(json!({ "reviews": reviews }).to_string())
    })
}

fn welcome_is_bad<'a>() -> FakeChat<'a> {
    reviewer(|key| if key == "home.title" { (40, Some("Bienvenue {name}")) } else { (95, None) })
}

fn run(chat: &FakeChat<'_>, options: &ReviewOptions, cache: &mut ReviewCache) -> ReviewReport {
    review(chat, options, &source(), &targets(), cache, &mut |_| {}).unwrap()
}

#[test]
fn groups_batches_by_first_key_segment() {
    let keys = ["a.1", "a.2", "b.1", "b.2", "b.3", "c.1"];
    assert_eq!(batches(&keys, 3), [vec!["a.1", "a.2"], vec!["b.1", "b.2", "b.3"], vec!["c.1"]]);
    assert_eq!(batches(&keys, 2), [vec!["a.1", "a.2"], vec!["b.1", "b.2"], vec!["b.3", "c.1"]]);
    assert_eq!(batches(&keys, 60), [keys.to_vec()]);
    assert!(batches(&[], 10).is_empty());
}

#[test]
fn scores_translations_and_suggests_fixes_below_the_threshold() {
    let chat = welcome_is_bad();
    let mut progress = Vec::new();
    let report = review(&chat, &options(), &source(), &targets(), &mut ReviewCache::default(), &mut |event| {
        progress.push((event.reviewed, event.total));
    })
    .unwrap();
    assert_eq!(progress, [(0, 3), (3, 3)]);

    let request = &chat.requests()[0];
    assert_eq!(request.model, "gpt-5.6-luna");
    assert!(request.json);
    assert!(request.messages[0].content.contains("from \"en\" to \"fr\""));
    let items = prompt_items(request);
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["hints"][0], "placeholder: Missing placeholders: {name}.");

    let french = &report.languages[0];
    assert_eq!((french.language.as_str(), french.reviewed, french.cached), ("fr", 3, 0));
    assert_eq!(french.average_score, Some(76.7));
    assert_eq!(french.items.len(), 1);
    let item = &french.items[0];
    assert_eq!((item.key.as_str(), item.score, item.suggestion.as_deref()), ("home.title", 40, Some("Bienvenue {name}")));
    assert_eq!(item.issues.iter().map(|issue| issue.origin).collect::<Vec<_>>(), [Origin::Local, Origin::Model]);

    let suggestions = report.suggestions();
    assert_eq!(suggestions.len(), 1);
    let changes = apply(&suggestions);
    assert_eq!(changes["fr"], map(&[("home.title", "Bienvenue {name}")]));

    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["minScore"], 80);
    assert_eq!(json["languages"][0]["averageScore"], 76.7);
    assert_eq!(json["languages"][0]["items"][0]["issues"][0]["category"], "placeholder");
}

#[test]
fn drops_suggestions_that_break_placeholders_and_caps_broken_scores() {
    let chat = reviewer(|key| if key == "home.title" { (30, Some("Bienvenue !")) } else { (95, None) });
    let report = run(&chat, &options(), &mut ReviewCache::default());
    let item = &report.languages[0].items[0];
    assert_eq!(item.suggestion, None);
    assert!(item.issues.last().unwrap().explanation.starts_with("The model's suggestion was discarded"));

    // The model missed the lost placeholder: the local check still caps the score.
    let lenient = reviewer(|_| (90, None));
    let report = run(&lenient, &options(), &mut ReviewCache::default());
    let items = &report.languages[0].items;
    assert_eq!(items.iter().map(|item| (item.key.as_str(), item.score)).collect::<Vec<_>>(), [("home.title", 50)]);
}

#[test]
fn reuses_cached_verdicts() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = ReviewCache::load(dir.path());
    run(&welcome_is_bad(), &options(), &mut cache);
    cache.save().unwrap();

    let mut cache = ReviewCache::load(dir.path());
    let chat = welcome_is_bad();
    let report = run(&chat, &options(), &mut cache);
    assert!(chat.requests().is_empty());
    let french = &report.languages[0];
    assert_eq!((french.reviewed, french.cached), (3, 3));
    assert!(french.items[0].cached);
    assert_eq!(french.items[0].suggestion.as_deref(), Some("Bienvenue {name}"));

    // A changed translation is reviewed again; so is a score left without suggestion once the
    // threshold rises above it.
    let mut changed = targets();
    changed["fr"]["auth.login"] = "Se connecter".into();
    let chat = welcome_is_bad();
    review(&chat, &options(), &source(), &changed, &mut cache, &mut |_| {}).unwrap();
    assert_eq!(prompt_items(&chat.requests()[0]).iter().map(|item| item["key"].clone()).collect::<Vec<_>>(), ["auth.login"]);
    let chat = welcome_is_bad();
    run(&chat, &ReviewOptions { min_score: 96, ..options() }, &mut cache);
    assert_eq!(prompt_items(&chat.requests()[0]).len(), 2);
}

#[test]
fn prunes_the_cache_after_a_full_review_only() {
    let mut cache = ReviewCache::default();
    let everything = ReviewOptions { languages: Vec::new(), ..options() };
    run(&welcome_is_bad(), &everything, &mut cache);
    assert_eq!(cache.len(), 5);
    let mut fewer = targets();
    fewer.shift_remove("de");
    review(&welcome_is_bad(), &options(), &source(), &fewer, &mut cache, &mut |_| {}).unwrap();
    assert_eq!(cache.len(), 5);
    review(&welcome_is_bad(), &everything, &source(), &fewer, &mut cache, &mut |_| {}).unwrap();
    assert_eq!(cache.len(), 3);
}

#[test]
fn retries_a_batch_once_on_invalid_json() {
    let calls = Cell::new(0);
    let inner = welcome_is_bad();
    let flaky = FakeChat::new(|request| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 { Ok("Here is my review: ...".into()) } else { inner.complete(request).map(|response| response.content) }
    });
    let report = run(&flaky, &options(), &mut ReviewCache::default());
    assert_eq!(flaky.requests().len(), 2);
    assert_eq!(report.languages[0].reviewed, 3);

    let broken = FakeChat::new(|_| Ok("{\"reviews\": ".into()));
    let report = run(&broken, &options(), &mut ReviewCache::default());
    assert_eq!(broken.requests().len(), 2);
    let french = &report.languages[0];
    assert_eq!((french.reviewed, french.average_score), (0, None));
    assert_eq!(french.unreviewed, ["home.title", "home.save", "auth.login"]);
}

#[test]
fn asks_again_for_missing_keys_and_ignores_unknown_or_repeated_ones() {
    let chat = FakeChat::new(|request| {
        let keys: Vec<String> = prompt_items(request).iter().map(|item| item["key"].as_str().unwrap().to_owned()).collect();
        Ok(if keys.len() == 3 {
            json!({"reviews": [
                {"key": "home.save", "score": 91, "issues": []},
                {"key": "home.save", "score": 10, "issues": []},
                {"key": "nope", "score": 0},
                {"key": "auth.login", "score": "not a number"},
            ]})
        } else {
            json!([{"key": "home.title", "score": 120.4, "issues": [{"category": "Fluency", "message": "Odd."}]}])
        }
        .to_string())
    });
    let report = run(&chat, &options(), &mut ReviewCache::default());
    let requests = chat.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(prompt_items(&requests[1]).iter().map(|item| item["key"].clone()).collect::<Vec<_>>(), ["home.title", "auth.login"]);
    let french = &report.languages[0];
    assert_eq!(french.reviewed, 2);
    assert_eq!(french.unreviewed, ["auth.login"]);
    // home.title: 120 is clamped to 100, then capped at 50 for its lost placeholder.
    assert_eq!(french.items[0].score, 50);
    assert_eq!(french.items[0].issues.last().unwrap().category, Category::Grammar);
    assert_eq!(french.average_score, Some(70.5));
}

#[test]
fn selects_languages_and_keys() {
    let chat = reviewer(|_| (100, None));
    let options = ReviewOptions { languages: Vec::new(), keys: vec!["auth".into()], ..options() };
    let report = run(&chat, &options, &mut ReviewCache::default());
    assert_eq!(report.languages.iter().map(|language| language.language.as_str()).collect::<Vec<_>>(), ["fr", "de"]);
    assert!(chat.requests().iter().all(|request| prompt_items(request).len() == 1));

    let chat = reviewer(|_| (100, None));
    let options = ReviewOptions { keys: vec!["home.*".into()], ..self::options() };
    assert_eq!(run(&chat, &options, &mut ReviewCache::default()).languages[0].reviewed, 2);

    let missing = ReviewOptions { languages: vec!["it".into()], ..self::options() };
    let error = review(&chat, &missing, &source(), &targets(), &mut ReviewCache::default(), &mut |_| {}).unwrap_err();
    assert!(matches!(error, Error::UnknownLanguage { language } if language == "it"));
    let invalid = ReviewOptions { keys: vec!["a[".into()], ..self::options() };
    assert!(matches!(review(&chat, &invalid, &source(), &targets(), &mut ReviewCache::default(), &mut |_| {}), Err(Error::Pattern { .. })));
}

#[test]
fn sends_the_glossary_and_flags_inconsistent_terms() {
    let source = map(&[
        ("ws.create", "Create a workspace"),
        ("ws.open", "Open the workspace"),
        ("ws.share", "Share your workspace"),
        ("ws.delete", "Delete this workspace"),
        ("ws.rename", "Rename workspace"),
    ]);
    let french = map(&[
        ("ws.create", "Créer un espace de travail"),
        ("ws.open", "Ouvrir l'espace de travail"),
        ("ws.share", "Partager votre espace de travail"),
        ("ws.delete", "Supprimer cet espace de travail"),
        ("ws.rename", "Renommer le workspace"),
    ]);
    let targets: IndexMap<String, IndexMap<String, String>> = [("fr".to_owned(), french)].into_iter().collect();
    let chat = reviewer(|_| (100, None));
    let report = review(&chat, &options(), &source, &targets, &mut ReviewCache::default(), &mut |_| {}).unwrap();
    assert_eq!(report.languages[0].glossary[0].translation, "espace de travail");
    let request = &chat.requests()[0];
    assert!(request.messages[1].content.contains("- \"workspace\": \"espace de travail\"\n"));
    let items = prompt_items(request);
    assert_eq!(items[4]["hints"][0], "terminology: \"workspace\" is usually translated as \"espace de travail\" in this catalog.");
    assert!(items[0].get("hints").is_none());
}

#[test]
fn stops_on_provider_errors() {
    let chat = FakeChat::new(|_| Err(Error::Http { provider: "openai".into(), status: 401, message: "Incorrect API key".into() }));
    let error = review(&chat, &options(), &source(), &targets(), &mut ReviewCache::default(), &mut |_| {}).unwrap_err();
    assert!(error.to_string().contains("HTTP 401"));
}
