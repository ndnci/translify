//! Catalogs: discovery, loading, detections, and the fixes that write them without
//! reformatting.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use translify_config::{GroupMatch, SplitGroup, Translations};
use translify_core::catalog::{self, CatalogFile, Error, Plan, Style};
use translify_core::detect::{self, Position};
use translify_core::optimize::optimize;
use translify_core::split::{self, Group, SplitOptions};
use translify_core::sync::{self, Fix};
use translify_core::{Entry, EntryKind};

const ROOT: &str = "/project";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/catalog")
}

fn file(relative: &str, text: &str) -> CatalogFile {
    CatalogFile::parse(Path::new(ROOT), relative, text.to_owned()).unwrap_or_else(|error| panic!("{error}"))
}

fn call(key: &str, source: &str, line: u32) -> Entry {
    Entry {
        key: key.to_owned(),
        file: PathBuf::from(source),
        line,
        column: 0,
        kind: EntryKind::TranslationCall,
        call_expression: Some("t".into()),
        start: None,
        end: None,
        hardcoded_kind: None,
    }
}

fn translations() -> Translations {
    Translations { default_language: "en".into(), files: vec!["messages/**/*.json".into()], ..Translations::default() }
}

fn written<'a>(plan: &'a Plan, relative: &str) -> &'a str {
    let path = Path::new(ROOT).join(relative);
    plan.writes
        .iter()
        .find(|write| write.path == path)
        .map(|write| write.text.as_str())
        .unwrap_or_else(|| panic!("{relative} is not written"))
}

/// A path with `/` separators, so that expectations read the same on Windows.
fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// `value` with `/` separators in every string, so that reports compare the same on Windows.
fn portable(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(text) => serde_json::Value::String(text.replace('\\', "/")),
        serde_json::Value::Array(items) => items.into_iter().map(portable).collect(),
        serde_json::Value::Object(map) => map.into_iter().map(|(key, item)| (key, portable(item))).collect(),
        other => other,
    }
}

fn json_of(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("{error}: {text}"))
}

// ─── Discovery and loading ────────────────────────────────────────────────────

#[test]
fn loads_single_file_catalogs() {
    let root = fixtures().join("single");
    let files = catalog::load(&root, &translations()).unwrap();
    let found: Vec<(&str, &str, Option<&str>)> =
        files.iter().map(|file| (file.relative.as_str(), file.language.as_str(), file.group.as_deref())).collect();
    assert_eq!(found, [("messages/en.json", "en", None), ("messages/fr.json", "fr", None)]);
    assert_eq!(files[0].path, root.join("messages/en.json"));
    // A key declared twice keeps its last value at the place of the first, as JSON.parse does.
    assert_eq!(files[0].data["home"], json!({"title": "Home page", "subtitle": "Welcome"}));
}

#[test]
fn loads_one_directory_per_language_and_skips_dot_directories() {
    let root = fixtures().join("split");
    let files = catalog::load(&root, &translations()).unwrap();
    let found: Vec<(&str, &str, Option<&str>)> =
        files.iter().map(|file| (file.relative.as_str(), file.language.as_str(), file.group.as_deref())).collect();
    // `faq` looks like a language tag; the `en` directory says it is a group.
    assert_eq!(
        found,
        [
            ("messages/en/auth/login.json", "en", Some("auth/login")),
            ("messages/en/faq.json", "en", Some("faq")),
            ("messages/fr/faq.json", "fr", Some("faq")),
        ]
    );
}

#[test]
fn discovers_with_brace_patterns_exclusions_and_named_dot_directories() {
    let root = fixtures().join("split");
    let patterns = |list: &[&str]| list.iter().map(|pattern| (*pattern).to_owned()).collect::<Vec<_>>();
    let relative =
        |paths: Vec<PathBuf>| paths.iter().map(|path| path.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(
        relative(catalog::discover(&root, &patterns(&["messages/{en,fr}/*.json"])).unwrap()),
        ["messages/en/faq.json", "messages/fr/faq.json"]
    );
    assert_eq!(
        relative(catalog::discover(&root, &patterns(&["./messages/**/*.json", "!messages/fr/**"])).unwrap()),
        ["messages/en/auth/login.json", "messages/en/faq.json"]
    );
    assert_eq!(relative(catalog::discover(&root, &patterns(&["messages/.cache/*.json"])).unwrap()), ["messages/.cache/en.json"]);
    assert!(catalog::discover(&root, &patterns(&["missing/**/*.json"])).unwrap().is_empty());
    // Sorted as strings: `en.json` comes before `en/`.
    let mixed = tempfile::tempdir().unwrap();
    fs::create_dir_all(mixed.path().join("messages/en")).unwrap();
    fs::write(mixed.path().join("messages/en/a.json"), "{}").unwrap();
    fs::write(mixed.path().join("messages/en.json"), "{}").unwrap();
    let found: Vec<PathBuf> = catalog::discover(mixed.path(), &patterns(&["messages/**/*.json"])).unwrap();
    assert_eq!(found, [mixed.path().join("messages/en.json"), mixed.path().join("messages/en/a.json")]);
    assert!(matches!(catalog::discover(&root, &patterns(&["messages/{a"])), Err(Error::Glob { .. })));
}

#[test]
fn infers_languages_like_translify_1() {
    assert_eq!(catalog::language_from_path("messages/en.json"), "en");
    assert_eq!(catalog::language_from_path("locales/pt-BR.json"), "pt-BR");
    assert_eq!(catalog::language_from_path("/app/messages/en/tools.json"), "en");
    assert_eq!(catalog::language_from_path("/app/messages/fr/auth/login.json"), "fr");
    assert_eq!(catalog::language_from_path("i18n\\zh_Hant\\common.json"), "zh_Hant");
    assert_eq!(catalog::language_from_path("messages/common.json"), "common");
    assert_eq!(catalog::group_from_path("messages/fr/auth/login.json", "fr").as_deref(), Some("auth/login"));
    assert_eq!(catalog::group_from_path("messages/fr.json", "fr"), None);
    assert!(catalog::is_language_tag("sr-Latn-RS"));
    assert!(!catalog::is_language_tag("EN"));
    assert!(!catalog::is_language_tag("english"));
}

#[test]
fn reports_invalid_catalogs() {
    let error = CatalogFile::parse(Path::new(ROOT), "messages/en.json", "{\n  \"a\": 1,\n}".into()).unwrap_err();
    assert!(
        matches!(error, Error::InvalidJson { ref path, ref source } if path.ends_with("messages/en.json") && source.offset == 12),
        "{error}"
    );
    assert!(matches!(CatalogFile::parse(Path::new(ROOT), "en.json", "[]".into()), Err(Error::NotAnObject { .. })));
    // A byte order mark is accepted, and kept in the text.
    let with_bom = file("en.json", &format!("{}{{\"a\": \"b\"}}", char::from_u32(0xFEFF).unwrap()));
    assert_eq!(with_bom.flat()["a"], "b");
}

// ─── Flattening ───────────────────────────────────────────────────────────────

#[test]
fn flattens_and_unflattens() {
    let data = json!({"home": {"title": "Hello", "nav": {"back": "Back"}}, "global": {"ok": "OK"}, "n": null, "list": [1, "a"]});
    let flat = catalog::flatten(data.as_object().unwrap());
    let pairs: Vec<(&str, &str)> = flat.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
    assert_eq!(pairs, [("home.title", "Hello"), ("home.nav.back", "Back"), ("global.ok", "OK"), ("n", ""), ("list", "1,a")]);

    let mut flat = indexmap::IndexMap::new();
    flat.insert("home.title".to_owned(), "Hello".to_owned());
    flat.insert("home.nav.back".to_owned(), "Back".to_owned());
    assert_eq!(serde_json::Value::Object(catalog::unflatten(&flat)), json!({"home": {"title": "Hello", "nav": {"back": "Back"}}}));
}

#[test]
fn merges_deeply() {
    let mut target = json!({"a": {"x": "1"}, "b": "2"}).as_object().unwrap().clone();
    catalog::deep_merge(&mut target, json!({"a": {"y": "3"}, "b": {"z": "4"}, "c": "5"}).as_object().unwrap());
    assert_eq!(serde_json::Value::Object(target), json!({"a": {"x": "1", "y": "3"}, "b": {"z": "4"}, "c": "5"}));
}

// ─── Detections (ported from detection.test.ts) ───────────────────────────────

fn en_file() -> CatalogFile {
    file(
        "messages/en.json",
        r#"{"home": {"title": "Home", "description": "Welcome"}, "about": {"title": "About"}, "unused": {"key": "Unused value"}, "dup": {"a": "Same text", "b": "Same text"}}"#,
    )
}

fn entries() -> Vec<Entry> {
    vec![
        call("home.title", "src/page.tsx", 5),
        call("home.description", "src/page.tsx", 6),
        call("about.title", "src/about.tsx", 3),
        call("missing.key", "src/other.tsx", 10),
    ]
}

#[test]
fn finds_unused_keys() {
    let keys: Vec<String> = detect::unused_keys(&[en_file()], &entries()).into_iter().map(|unused| unused.key).collect();
    assert_eq!(keys, ["unused.key", "dup.a", "dup.b"]);
}

#[test]
fn ignores_hardcoded_text_entries_when_finding_used_keys() {
    let mut hardcoded = call("unused.key", "src/page.tsx", 1);
    hardcoded.kind = EntryKind::HardcodedText;
    let keys: Vec<String> = detect::unused_keys(&[en_file()], &[hardcoded]).into_iter().map(|unused| unused.key).collect();
    assert!(keys.contains(&"unused.key".to_owned()));
}

#[test]
fn finds_missing_keys() {
    let mut used = entries();
    used.push(call("missing.key", "src/again.tsx", 1));
    let missing = detect::missing_keys(&[en_file()], &used);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].key, "missing.key");
    assert_eq!(missing[0].source_file, PathBuf::from("src/other.tsx"));
    assert_eq!(missing[0].source_line, 10);
}

#[test]
fn checks_all_files_of_a_language_as_one_catalog() {
    let files = [
        file("messages/en/auth.json", r#"{"auth": {"login": "Log in"}}"#),
        file("messages/en/tools.json", r#"{"tools": {"title": "Tools"}}"#),
    ];
    assert!(detect::missing_keys(&files, &[call("auth.login", "src/page.tsx", 1), call("tools.title", "src/page.tsx", 2)]).is_empty());
}

#[test]
fn finds_duplicate_values() {
    let results = detect::duplicate_values(&[en_file()]);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].value, "Same text");
    assert_eq!(results[0].keys, ["dup.a", "dup.b"]);
    assert!(detect::duplicate_values(&[file("en.json", r#"{"a": " ", "b": " "}"#)]).is_empty());
}

#[test]
fn finds_duplicate_keys_with_positions() {
    let text = ["{", "  \"home\": {", "    \"title\": \"Home\",", "    \"title\": \"Home page\"", "  }", "}"].join("\n");
    let results = detect::duplicate_keys(&[file("en.json", &text)]);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].key, "home.title");
    assert_eq!(results[0].occurrences, [Position { line: 3, column: 4 }, Position { line: 4, column: 4 }]);
    assert!(detect::duplicate_keys(&[file("en.json", "{\n  \"home\": {\n    \"title\": \"Home\"\n  }\n}\n")]).is_empty());
}

#[test]
fn reports_duplicate_keys_by_path_through_objects_and_arrays() {
    let text = "{\"\u{1f600}\": 1, \"a\": {\"b\": 1}, \"a\": {\"b\": 2}, \"l\": [{\"x\": 1, \"x\": 2}]}";
    let results = detect::duplicate_keys(&[file("en.json", text)]);
    let keys: Vec<(&str, Vec<Position>)> = results.iter().map(|result| (result.key.as_str(), result.occurrences.clone())).collect();
    assert_eq!(
        keys,
        [
            ("a", vec![Position { line: 1, column: 10 }, Position { line: 1, column: 25 }]),
            ("a.b", vec![Position { line: 1, column: 16 }, Position { line: 1, column: 31 }]),
            ("l.0.x", vec![Position { line: 1, column: 47 }, Position { line: 1, column: 55 }]),
        ]
    );
}

fn locale_files() -> [CatalogFile; 2] {
    [
        file("messages/en.json", r#"{"home": {"title": "Home", "subtitle": "Welcome"}, "about": {"title": "About"}}"#),
        file("messages/fr.json", r#"{"home": {"title": "Home (fr)"}, "about": {"title": "About (fr)"}, "extra": "x"}"#),
    ]
}

#[test]
fn finds_locale_inconsistencies() {
    let results = detect::locale_inconsistencies(&locale_files(), "en");
    assert_eq!(results.len(), 1, "keys missing from the default language are left out: {results:?}");
    assert_eq!(results[0].key, "home.subtitle");
    assert_eq!(results[0].missing_in, ["fr"]);
    assert_eq!(results[0].present_in, ["en"]);
    assert!(detect::locale_inconsistencies(&locale_files()[..1], "en").is_empty());
    // Without the default language among them, every gap counts.
    assert_eq!(detect::locale_inconsistencies(&locale_files(), "de").len(), 2);
}

#[test]
fn compares_merged_split_files_per_language() {
    let files = [
        file("messages/en/auth.json", r#"{"auth": {"login": "Log in"}}"#),
        file("messages/en/tools.json", r#"{"tools": {"title": "Tools"}}"#),
        file("messages/fr/auth.json", r#"{"auth": {"login": "Log in (fr)"}}"#),
        file("messages/fr/tools.json", r#"{"tools": {"title": "Tools (fr)"}}"#),
    ];
    assert!(detect::locale_inconsistencies(&files, "en").is_empty());
}

#[test]
fn sorts_inconsistencies_like_locale_compare() {
    let files = [file("en.json", r#"{"b": "1", "B_x": "1", "a.z": "1", "A": "1"}"#), file("fr.json", "{}")];
    let keys: Vec<String> = detect::locale_inconsistencies(&files, "en").into_iter().map(|result| result.key).collect();
    assert_eq!(keys, ["A", "a.z", "b", "B_x"]);
}

#[test]
fn audits_with_translify_1_report_fields() {
    let mut used = entries();
    let mut hardcoded = call("Click here", "src/page.tsx", 9);
    hardcoded.kind = EntryKind::HardcodedText;
    hardcoded.call_expression = None;
    used.push(hardcoded);
    let audit = detect::audit(&[en_file()], &used, "en", "2026-01-01T00:00:00.000Z");
    assert_eq!(audit.total_keys, 4);
    assert_eq!(audit.issue_count(), 3 + 1 + 1 + 1);
    let report = portable(serde_json::to_value(&audit).unwrap());
    let fields: Vec<&str> = report.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        fields,
        [
            "timestamp",
            "totalFiles",
            "totalKeys",
            "unusedKeys",
            "missingKeys",
            "duplicateValues",
            "duplicateKeys",
            "localeInconsistencies",
            "hardcodedText"
        ]
    );
    assert_eq!(
        report["missingKeys"][0],
        json!({"key": "missing.key", "language": "en", "file": "/project/messages/en.json", "sourceFile": "src/other.tsx", "sourceLine": 10})
    );
    assert_eq!(report["hardcodedText"][0]["type"], "hardcoded-text");
    assert_eq!(
        report["unusedKeys"][0],
        json!({"key": "unused.key", "language": "en", "file": "/project/messages/en.json", "value": "Unused value"})
    );
}

// ─── add-missing (ported from sync.test.ts, and more) ────────────────────────

#[test]
fn preserves_four_space_indentation_and_untouched_members() {
    let original = [
        "{",
        "    \"home\": {",
        "        \"title\": \"Home\"",
        "    },",
        "    \"about\": {",
        "        \"title\": \"About us\",",
        "        \"mission\": \"Our mission\"",
        "    }",
        "}",
        "",
    ]
    .join("\n");
    let files = [file("messages/en.json", &original)];
    let used = ["home.title", "home.subtitle", "about.title", "about.mission"].map(|key| call(key, "src/page.tsx", 1));
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    let updated = written(&outcome.plan, "messages/en.json");
    assert!(updated.contains("    \"about\": {\n        \"title\": \"About us\",\n        \"mission\": \"Our mission\"\n    }"));
    assert!(updated.contains("        \"subtitle\": \""));
    assert_eq!(
        json_of(updated),
        json!({"home": {"title": "Home", "subtitle": ""}, "about": {"title": "About us", "mission": "Our mission"}})
    );
    assert_eq!(outcome.results.len(), 1);
    assert_eq!(outcome.results[0].added, ["home.subtitle"]);
    assert_eq!(outcome.results[0].unchanged, 3);
}

#[test]
fn preserves_tab_indentation() {
    let files = [file("messages/en.json", "{\n\t\"greeting\": \"Hello\"\n}\n")];
    let used = [call("greeting", "a.ts", 1), call("farewell", "a.ts", 2)];
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    assert_eq!(written(&outcome.plan, "messages/en.json"), "{\n\t\"greeting\": \"Hello\",\n\t\"farewell\": \"\"\n}\n");
}

#[test]
fn preserves_crlf_line_endings_and_a_missing_final_newline() {
    let files = [file("messages/en.json", "{\r\n  \"a\": {\r\n    \"x\": \"1\"\r\n  }\r\n}")];
    let used = [call("a.y", "a.ts", 1), call("b.c", "a.ts", 2)];
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    assert_eq!(
        written(&outcome.plan, "messages/en.json"),
        "{\r\n  \"a\": {\r\n    \"x\": \"1\",\r\n    \"y\": \"\"\r\n  },\r\n  \"b\": {\r\n    \"c\": \"\"\r\n  }\r\n}"
    );
}

#[test]
fn leaves_complete_catalogs_untouched_and_escapes_like_json_stringify() {
    let files = [
        file("messages/en.json", "{\"quote\": \"Say \\\"hi\\\" \\u00e9\", \"url\": \"a/b\"}"),
        file("messages/fr.json", "{\"url\": \"a/b\"}"),
    ];
    let used = [call("quote", "a.ts", 1), call("url", "a.ts", 2)];
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    // The English file is complete; the French one gets the English value, non-ASCII unescaped.
    assert_eq!(outcome.plan.writes.len(), 1);
    assert_eq!(written(&outcome.plan, "messages/fr.json"), "{\"url\": \"a/b\", \"quote\": \"Say \\\"hi\\\" \u{e9}\"}");
}

#[test]
fn copies_default_values_or_leaves_them_empty() {
    let files = [file("messages/en.json", "{\n  \"a\": \"A\"\n}\n"), file("messages/fr.json", "{\n  \"b\": \"B\"\n}\n")];
    let used = [call("a", "x.ts", 1), call("b", "x.ts", 1)];
    let copied = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    assert_eq!(json_of(written(&copied.plan, "messages/fr.json")), json!({"b": "B", "a": "A"}));
    // The default language never gets copies: `b` exists only in French.
    assert_eq!(json_of(written(&copied.plan, "messages/en.json")), json!({"a": "A", "b": ""}));
    let empty = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), true).unwrap();
    assert_eq!(json_of(written(&empty.plan, "messages/fr.json")), json!({"b": "B", "a": ""}));
    assert_eq!(empty.total_added(), 2);
    let report = portable(serde_json::to_value(&empty.results[1]).unwrap());
    assert_eq!(report, json!({"language": "fr", "file": "/project/messages/fr.json", "added": ["a"], "removed": [], "unchanged": 1}));
}

#[test]
fn reports_keys_that_would_overwrite_something() {
    let files = [file("messages/en.json", r#"{"home": {"title": "Home"}, "label": "Label"}"#)];
    let used = [call("home", "x.ts", 1), call("label.short", "x.ts", 2)];
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    assert!(outcome.plan.is_empty());
    let conflicts: Vec<&str> = outcome.conflicts.iter().map(|conflict| conflict.key.as_str()).collect();
    assert_eq!(conflicts, ["home", "label.short"]);
}

fn split_files() -> Vec<CatalogFile> {
    vec![
        file("messages/en/auth.json", "{\n  \"auth\": {\n    \"login\": \"Log in\"\n  }\n}\n"),
        file(
            "messages/en/home.json",
            "{\n  \"home\": {\n    \"title\": \"Home\",\n    \"toolbar\": {\n      \"save\": \"Save\"\n    }\n  }\n}\n",
        ),
        file("messages/en/tools.json", "{\n  \"home\": {\n    \"toolbar\": {\n      \"undo\": \"Undo\"\n    }\n  }\n}\n"),
        file("messages/fr/auth.json", "{\n    \"auth\": {\n        \"login\": \"Log in (fr)\"\n    }\n}\n"),
    ]
}

#[test]
fn routes_new_keys_to_split_files() {
    let files = split_files();
    let used = ["auth.logout", "home.subtitle", "pricing.title", "auth.login"].map(|key| call(key, "x.ts", 1));
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &translations(), false).unwrap();
    // A file holding the key's parent gets it.
    assert_eq!(json_of(written(&outcome.plan, "messages/en/auth.json")), json!({"auth": {"login": "Log in", "logout": ""}}));
    assert_eq!(
        written(&outcome.plan, "messages/fr/auth.json"),
        "{\n    \"auth\": {\n        \"login\": \"Log in (fr)\",\n        \"logout\": \"\"\n    }\n}\n"
    );
    assert_eq!(
        json_of(written(&outcome.plan, "messages/en/home.json")),
        json!({"home": {"title": "Home", "toolbar": {"save": "Save"}, "subtitle": ""}})
    );
    // A language lacking the parent gets the default language's file for it, created in its own style.
    let french_home = outcome.plan.writes.iter().find(|write| write.path.ends_with("messages/fr/home.json")).unwrap();
    assert!(french_home.created);
    assert_eq!(french_home.text, "{\n    \"home\": {\n        \"subtitle\": \"\"\n    }\n}\n");
    // No file has the key's parent: its group file by `translations.split.depth`.
    assert_eq!(json_of(written(&outcome.plan, "messages/en/pricing.json")), json!({"pricing": {"title": ""}}));
    assert!(written(&outcome.plan, "messages/fr/pricing.json").contains("\"title\": \"\""));

    let new_files: Vec<String> =
        outcome.results.iter().filter(|result| !result.added.is_empty()).map(|result| slashes(&result.file)).collect();
    assert_eq!(
        new_files,
        [
            "/project/messages/en/auth.json",
            "/project/messages/en/home.json",
            "/project/messages/en/pricing.json",
            "/project/messages/fr/auth.json",
            "/project/messages/fr/home.json",
            "/project/messages/fr/pricing.json",
        ]
    );
}

#[test]
fn routes_new_keys_to_the_deepest_parent_and_custom_groups() {
    let files = split_files();
    let mut config = translations();
    let used = [call("home.toolbar.redo", "x.ts", 1)];
    // `home.toolbar` is in both files; the first file holding the deepest parent wins.
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &config, false).unwrap();
    assert!(written(&outcome.plan, "messages/en/home.json").contains("\"redo\""));

    config.split.groups = vec![SplitGroup::Group { name: "tools".into(), matches: vec!["toolbar".into()] }];
    let outcome = sync::add_missing(Path::new(ROOT), &files, &used, &config, false).unwrap();
    assert_eq!(json_of(written(&outcome.plan, "messages/en/tools.json")), json!({"home": {"toolbar": {"undo": "Undo", "redo": ""}}}));
    assert_eq!(
        sync::target_file(Path::new(ROOT), &files, &config, "home.toolbar.redo", "fr"),
        Path::new(ROOT).join("messages/fr/tools.json")
    );

    config.split.output_pattern = Some("locales/{language}/{group}.json".into());
    config.split.groups.clear();
    assert_eq!(sync::target_file(Path::new(ROOT), &files, &config, "blog.title", "fr"), Path::new(ROOT).join("locales/fr/blog.json"));
}

// ─── audit-fix ────────────────────────────────────────────────────────────────

#[test]
fn composes_every_fix_without_reformatting() {
    let en = "{\n    \"home\": {\n        \"title\": \"Home\",\n        \"title\": \"Home page\",\n        \"old\": \"Old\"\n    },\n    \"legacy\": {\n        \"gone\": \"Gone\"\n    }\n}\n";
    let fr = "{\n  \"home\": {\n    \"title\": \"Home (fr)\"\n  }\n}";
    let files = [file("messages/en.json", en), file("messages/fr.json", fr)];
    let used = [call("home.title", "x.ts", 1), call("home.subtitle", "x.ts", 2)];
    let fixes = sync::select_fixes(None, None).unwrap();
    let outcome = sync::audit_fix(Path::new(ROOT), &files, &used, &translations(), &fixes, false).unwrap();

    // Translify 1 rewrote files with duplicate keys from the data read before any fix, losing
    // the keys the other fixes had just added.
    assert_eq!(
        written(&outcome.plan, "messages/en.json"),
        "{\n    \"home\": {\n        \"title\": \"Home page\",\n        \"subtitle\": \"\"\n    }\n}\n"
    );
    assert_eq!(
        written(&outcome.plan, "messages/fr.json"),
        "{\n  \"home\": {\n    \"title\": \"Home (fr)\",\n    \"subtitle\": \"\"\n  }\n}"
    );
    assert_eq!(outcome.fixed, [(Fix::Missing, 2), (Fix::LocaleConsistency, 0), (Fix::Unused, 2), (Fix::DuplicateKeys, 1)]);
    assert_eq!(outcome.found, 2 + 2 + 2);
}

#[test]
fn applies_only_the_selected_fixes() {
    let files =
        [file("messages/en.json", "{\n  \"a\": \"A\",\n  \"b\": \"B\"\n}\n"), file("messages/fr.json", "{\n  \"a\": \"A (fr)\"\n}\n")];
    let fixes = sync::select_fixes(Some("locale-consistency"), None).unwrap();
    let outcome = sync::audit_fix(Path::new(ROOT), &files, &[call("a", "x.ts", 1)], &translations(), &fixes, false).unwrap();
    assert_eq!(outcome.plan.writes.len(), 1);
    assert_eq!(written(&outcome.plan, "messages/fr.json"), "{\n  \"a\": \"A (fr)\",\n  \"b\": \"B\"\n}\n");
    assert_eq!(outcome.fixed, [(Fix::LocaleConsistency, 1)]);
}

// ─── add-languages ────────────────────────────────────────────────────────────

#[test]
fn adds_languages_by_copying_or_blanking_the_default_language() {
    let files = split_files();
    let languages = ["de".to_owned(), "fr".to_owned()];
    let outcome = sync::add_languages(Path::new(ROOT), &files, "en", &languages, false).unwrap();
    let created: Vec<String> = outcome.created.iter().map(|path| slashes(path)).collect();
    assert_eq!(
        created,
        [
            "/project/messages/de/auth.json",
            "/project/messages/de/home.json",
            "/project/messages/de/tools.json",
            "/project/messages/fr/home.json",
            "/project/messages/fr/tools.json"
        ]
    );
    assert_eq!(outcome.skipped, [PathBuf::from("/project/messages/fr/auth.json")]);
    assert_eq!(written(&outcome.plan, "messages/de/home.json"), files[1].text);

    let blank = sync::add_languages(Path::new(ROOT), &files, "en", &languages[..1], true).unwrap();
    assert_eq!(
        written(&blank.plan, "messages/de/home.json"),
        "{\n  \"home\": {\n    \"title\": \"\",\n    \"toolbar\": {\n      \"save\": \"\"\n    }\n  }\n}\n"
    );
    assert!(
        matches!(sync::add_languages(Path::new(ROOT), &files, "it", &languages, false), Err(Error::NoDefaultFiles(language)) if language == "it")
    );
}

// ─── optimize ─────────────────────────────────────────────────────────────────

#[test]
fn sorts_keys_in_the_file_style_and_counts_empty_values() {
    let files = [
        file("messages/en.json", "{\n\t\"z\": \"\",\n\t\"a\": {\n\t\t\"y\": \" \",\n\t\t\"b\": \"B\"\n\t}\n}"),
        file("messages/fr.json", "{\n  \"a\": \"A\"\n}\n"),
    ];
    let outcome = optimize(&files, true).unwrap();
    assert_eq!(outcome.plan.writes.len(), 1, "sorted files are not written");
    assert_eq!(written(&outcome.plan, "messages/en.json"), "{\n\t\"a\": {\n\t\t\"b\": \"B\",\n\t\t\"y\": \" \"\n\t},\n\t\"z\": \"\"\n}");
    assert_eq!(
        portable(serde_json::to_value(&outcome.results[0]).unwrap()),
        json!({"file": "/project/messages/en.json", "language": "en", "sortedKeys": 3, "emptyKeysFound": 2})
    );
    assert_eq!(outcome.results[0].empty_keys, ["z", "a.y"]);
    assert!(optimize(&files, false).unwrap().plan.is_empty());
}

// ─── split-translations ───────────────────────────────────────────────────────

fn split_options() -> SplitOptions {
    SplitOptions::from_config(&translations().split)
}

#[test]
fn splits_single_file_catalogs_by_depth() {
    let files = [
        file(
            "messages/en.json",
            "{\n    \"auth\": {\n        \"login\": \"Log in\"\n    },\n    \"homePage\": {\n        \"title\": \"Home\"\n    }\n}\n",
        ),
        file("messages/fr.json", "{\n  \"auth\": {\n    \"login\": \"Log in (fr)\"\n  }\n}\n"),
    ];
    let outcome = split::split(Path::new(ROOT), &files, "en", &split_options()).unwrap();
    let written_paths: Vec<String> = outcome.written.iter().map(|path| slashes(path)).collect();
    assert_eq!(written_paths, ["/project/messages/en/auth.json", "/project/messages/en/home-page.json", "/project/messages/fr/auth.json"]);
    assert_eq!(written(&outcome.plan, "messages/en/auth.json"), "{\n    \"auth\": {\n        \"login\": \"Log in\"\n    }\n}\n");
    assert_eq!(outcome.removed, [PathBuf::from("/project/messages/en.json"), PathBuf::from("/project/messages/fr.json")]);
    assert_eq!(outcome.plan.removals, outcome.removed);

    let kept = split::split(Path::new(ROOT), &files, "en", &SplitOptions { keep_source: true, ..split_options() }).unwrap();
    assert!(kept.removed.is_empty() && kept.plan.removals.is_empty());
}

#[test]
fn splits_again_without_losing_or_rewriting_anything() {
    let files = split_files();
    let mut options = split_options();
    options.groups = vec![Group { name: "tools".into(), matchers: vec!["toolbar".into()] }];
    let outcome = split::split(Path::new(ROOT), &files, "en", &options).unwrap();
    // `home.toolbar.save` moves to `tools.json`, next to the keys already there.
    assert_eq!(json_of(written(&outcome.plan, "messages/en/tools.json")), json!({"home": {"toolbar": {"undo": "Undo", "save": "Save"}}}));
    assert_eq!(json_of(written(&outcome.plan, "messages/en/home.json")), json!({"home": {"title": "Home"}}));
    assert_eq!(outcome.unchanged, [PathBuf::from("/project/messages/en/auth.json"), PathBuf::from("/project/messages/fr/auth.json")]);
    assert!(outcome.removed.is_empty());
}

#[test]
fn matches_values_of_the_default_language_and_uses_output_patterns() {
    let files = [
        file("messages/en.json", r#"{"footer": {"terms": "Terms of use", "contact": "Contact"}}"#),
        file("messages/fr.json", r#"{"footer": {"terms": "Conditions", "contact": "Contact (fr)"}}"#),
    ];
    let options = SplitOptions {
        groups: split::parse_groups("legal=terms|privacy"),
        group_match: GroupMatch::Values,
        output_pattern: Some("i18n/{group}.{language}.json".into()),
        ..split_options()
    };
    let outcome = split::split(Path::new(ROOT), &files, "en", &options).unwrap();
    let written_paths: Vec<String> = outcome.written.iter().map(|path| slashes(path)).collect();
    assert_eq!(
        written_paths,
        ["/project/i18n/legal.en.json", "/project/i18n/footer.en.json", "/project/i18n/legal.fr.json", "/project/i18n/footer.fr.json"]
    );
    assert_eq!(written(&outcome.plan, "i18n/legal.fr.json"), "{\n  \"footer\": {\n    \"terms\": \"Conditions\"\n  }\n}");
    assert!(matches!(split::split(Path::new(ROOT), &files, "en", &SplitOptions { depth: 0, ..split_options() }), Err(Error::InvalidDepth)));
}

#[test]
fn infers_output_patterns_like_translify_1() {
    assert_eq!(split::infer_output_pattern(&file("messages/en.json", "{}")), "messages/en/{group}.json");
    assert_eq!(split::infer_output_pattern(&file("src/i18n/fr/auth/login.json", "{}")), "src/i18n/{language}/{group}.json");
    assert_eq!(split::infer_output_pattern(&file("fr.json", "{}")), "fr/{group}.json");
}

// ─── Plans on disk ────────────────────────────────────────────────────────────

#[test]
fn applies_plans_to_disk() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join("messages")).unwrap();
    fs::write(
        root.join("messages/en.json"),
        "{\n  \"auth\": {\n    \"login\": \"Log in\"\n  },\n  \"home\": {\n    \"title\": \"Home\"\n  }\n}\n",
    )
    .unwrap();
    fs::write(root.join("messages/fr.json"), "{\n  \"auth\": {\n    \"login\": \"Log in (fr)\"\n  }\n}\n").unwrap();

    let files = catalog::load(root, &translations()).unwrap();
    let languages = sync::add_languages(root, &files, "en", &["de".to_owned()], true).unwrap();
    languages.plan.apply().unwrap();
    assert_eq!(
        fs::read_to_string(root.join("messages/de.json")).unwrap(),
        "{\n  \"auth\": {\n    \"login\": \"\"\n  },\n  \"home\": {\n    \"title\": \"\"\n  }\n}\n"
    );

    let files = catalog::load(root, &translations()).unwrap();
    let outcome = split::split(root, &files, "en", &split_options()).unwrap();
    outcome.plan.apply().unwrap();
    let mut on_disk: Vec<String> = catalog::discover(root, &translations().files)
        .unwrap()
        .iter()
        .map(|path| path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    on_disk.sort();
    assert_eq!(
        on_disk,
        ["messages/de/auth.json", "messages/de/home.json", "messages/en/auth.json", "messages/en/home.json", "messages/fr/auth.json"]
    );
    assert_eq!(
        fs::read_to_string(root.join("messages/fr/auth.json")).unwrap(),
        "{\n  \"auth\": {\n    \"login\": \"Log in (fr)\"\n  }\n}\n"
    );

    // Split catalogs load with their groups, and a new key goes to a new group file.
    let files = catalog::load(root, &translations()).unwrap();
    assert!(files.iter().all(|file| file.group.is_some()));
    let outcome = sync::add_missing(root, &files, &[call("blog.title", "x.ts", 1)], &translations(), true).unwrap();
    outcome.plan.apply().unwrap();
    assert_eq!(fs::read_to_string(root.join("messages/fr/blog.json")).unwrap(), "{\n  \"blog\": {\n    \"title\": \"\"\n  }\n}\n");
}

#[test]
fn renders_new_catalogs_in_a_style() {
    let data = json!({"a": {"b": "c"}});
    let style = Style { indent: "    ".into(), eol: "\n".into(), final_newline: true };
    assert_eq!(catalog::render(data.as_object().unwrap(), &style), "{\n    \"a\": {\n        \"b\": \"c\"\n    }\n}\n");
}
