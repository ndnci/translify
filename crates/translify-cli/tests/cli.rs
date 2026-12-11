// cspell:ignore Accueil Bienvenue
//! The `translify` binary on temporary projects: exit codes, `--output` reports, and the files
//! the writing commands change.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

const CONFIG: &str = "source:\n  include: [\"src/**/*.tsx\"]\ntranslations:\n  default_language: en\n  files: [\"messages/**/*.json\"]\n";

/// A project with `.translify/config.yml` and the given files.
fn project(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
    write(dir.path(), ".translify/config.yml", CONFIG);
    for (path, text) in files {
        write(dir.path(), path, text);
    }
    dir
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap_or(root)).unwrap_or_else(|error| panic!("{error}"));
    fs::write(path, text).unwrap_or_else(|error| panic!("{error}"));
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{error}"))
}

/// Runs the binary in `dir`, not in a terminal, without API keys.
fn translify(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_translify"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .env("NO_COLOR", "1")
        .env_remove("OPENAI_API_KEY")
        .env_remove("OPENROUTER_API_KEY")
        .output()
        .unwrap_or_else(|error| panic!("{error}"))
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap_or_else(|| panic!("killed by a signal"))
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn report(dir: &Path, name: &str) -> Value {
    serde_json::from_str(&read(dir, name)).unwrap_or_else(|error| panic!("{error}"))
}

const PAGE: &str = "export function Page({ t }) {\n  return <h1>{t(\"home.title\")}</h1>;\n}\n";
const EN: &str = "{\n  \"home\": {\n    \"title\": \"Welcome\"\n  }\n}\n";

/// A project where every check passes.
fn clean() -> TempDir {
    project(&[
        ("src/page.tsx", PAGE),
        ("messages/en.json", EN),
        ("messages/fr.json", "{\n  \"home\": {\n    \"title\": \"Bienvenue\"\n  }\n}\n"),
    ])
}

#[test]
fn every_check_passes_on_a_clean_project() {
    let dir = clean();
    for check in ["check-missing", "check-unused", "check-duplicates", "check-consistency", "check-hardcoded", "audit"] {
        let output = translify(dir.path(), &[check]);
        assert_eq!(code(&output), 0, "{check}: {}{}", stdout(&output), stderr(&output));
    }
}

#[test]
fn check_missing_reports_keys_used_and_not_defined() {
    let dir = project(&[
        ("src/page.tsx", "export function Page({ t }) {\n  return <p>{t(\"home.title\")} {t(\"home.missing\")}</p>;\n}\n"),
        ("messages/en.json", EN),
    ]);
    let output = translify(dir.path(), &["check-missing", "--output", "report.json"]);
    assert_eq!(code(&output), 1);
    assert!(stdout(&output).contains("home.missing  src/page.tsx:2"), "{}", stdout(&output));
    let report = report(dir.path(), "report.json");
    let missing = &report["missingKeys"][0];
    assert_eq!(missing["key"], "home.missing");
    assert_eq!(missing["language"], "en");
    assert!(missing["file"].as_str().unwrap().ends_with("messages/en.json"));
    assert!(missing["sourceFile"].as_str().unwrap().ends_with("src/page.tsx"));
    assert_eq!(missing["sourceLine"], 2);
}

#[test]
fn check_unused_reports_keys_used_nowhere() {
    let dir = project(&[("src/page.tsx", PAGE), ("messages/en.json", "{\"home\": {\"title\": \"Welcome\", \"old\": \"Old text\"}}")]);
    let output = translify(dir.path(), &["check-unused", "--output", "report.json"]);
    assert_eq!(code(&output), 1);
    let report = report(dir.path(), "report.json");
    assert_eq!(report["unusedKeys"].as_array().unwrap().len(), 1);
    assert_eq!(report["unusedKeys"][0]["key"], "home.old");
    assert_eq!(report["unusedKeys"][0]["value"], "Old text");
}

#[test]
fn check_duplicates_reports_values_and_keys() {
    let dir = project(&[("messages/en.json", "{\n  \"a\": \"Same\",\n  \"b\": \"Same\",\n  \"c\": \"1\",\n  \"c\": \"2\"\n}\n")]);
    let output = translify(dir.path(), &["check-duplicates", "--output", "report.json"]);
    assert_eq!(code(&output), 1);
    let report = report(dir.path(), "report.json");
    assert_eq!(report["duplicateValues"][0]["keys"], serde_json::json!(["a", "b"]));
    assert_eq!(report["duplicateKeys"][0]["key"], "c");
    assert_eq!(report["duplicateKeys"][0]["occurrences"], serde_json::json!([{"line": 4, "column": 2}, {"line": 5, "column": 2}]));
}

#[test]
fn check_consistency_reports_keys_missing_from_a_language() {
    let dir = project(&[("messages/en.json", "{\"a\": \"A\", \"b\": \"B\"}"), ("messages/fr.json", "{\"a\": \"A\"}")]);
    let output = translify(dir.path(), &["check-consistency", "--output", "report.json"]);
    assert_eq!(code(&output), 1);
    assert_eq!(
        report(dir.path(), "report.json")["localeInconsistencies"],
        serde_json::json!([{"key": "b", "missingIn": ["fr"], "presentIn": ["en"]}])
    );
}

#[test]
fn check_hardcoded_reports_text_and_warns_about_syntax_errors() {
    let dir = project(&[
        ("src/page.tsx", "export function Page() {\n  return <p>Hello world</p>;\n}\n"),
        ("src/broken.tsx", "export const x = (;\n"),
        ("messages/en.json", "{}"),
    ]);
    let output = translify(dir.path(), &["check-hardcoded", "--output", "report.txt"]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("warning: src/broken.tsx:1:"), "{}", stderr(&output));
    let text = read(dir.path(), "report.txt");
    assert!(text.starts_with("hardcodedText: 1 item\n  - {"), "{text}");
    assert!(text.contains("\"key\":\"Hello world\""));
}

#[test]
fn audit_writes_the_full_report() {
    let dir = project(&[
        ("src/page.tsx", "export function Page({ t }) {\n  return <p title=\"Hi there\">{t(\"home.title\")} {t(\"nav.home\")}</p>;\n}\n"),
        ("messages/en.json", EN),
    ]);
    let output = translify(dir.path(), &["audit", "--output", "out/report.json"]);
    assert_eq!(code(&output), 1);
    let report = report(dir.path(), "out/report.json");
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
    assert_eq!(report["totalKeys"], 2);
    assert_eq!(report["missingKeys"][0]["key"], "nav.home");
    assert_eq!(report["hardcodedText"][0]["key"], "Hi there");
    assert!(stdout(&output).contains("Missing keys            1"), "{}", stdout(&output));
}

#[test]
fn add_missing_writes_keeping_the_formatting_and_dry_run_writes_nothing() {
    let fr = "{\n    \"home\": {\n        \"title\": \"Bienvenue\"\n    }\n}\n";
    let dir = project(&[
        ("src/page.tsx", "export function Page({ t }) {\n  return <p>{t(\"home.title\")} {t(\"home.cta\")}</p>;\n}\n"),
        ("messages/en.json", EN),
        ("messages/fr.json", fr),
    ]);
    let output = translify(dir.path(), &["add-missing", "--dry-run"]);
    assert_eq!(code(&output), 0);
    assert!(stderr(&output).contains("[dry-run] Would add 2 keys across 2 files"), "{}", stderr(&output));
    assert_eq!(read(dir.path(), "messages/fr.json"), fr);

    let output = translify(dir.path(), &["add-missing"]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        read(dir.path(), "messages/fr.json"),
        "{\n    \"home\": {\n        \"title\": \"Bienvenue\",\n        \"cta\": \"\"\n    }\n}\n"
    );
    assert_eq!(read(dir.path(), "messages/en.json"), "{\n  \"home\": {\n    \"title\": \"Welcome\",\n    \"cta\": \"\"\n  }\n}\n");
    assert_eq!(code(&translify(dir.path(), &["check-missing"])), 0);
}

#[test]
fn audit_fix_applies_the_selected_fixes() {
    let dir = project(&[
        ("src/page.tsx", PAGE),
        ("messages/en.json", "{\n  \"home\": {\n    \"title\": \"Welcome\",\n    \"old\": \"Old\"\n  },\n  \"extra\": \"E\"\n}\n"),
        ("messages/fr.json", "{\n  \"extra\": \"E\"\n}\n"),
    ]);
    assert_eq!(code(&translify(dir.path(), &["audit-fix", "--include", "typo"])), 2);
    let output = translify(dir.path(), &["audit-fix", "--exclude", "unused"]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert!(read(dir.path(), "messages/fr.json").contains("\"title\": \"Welcome\""));
    assert!(read(dir.path(), "messages/fr.json").contains("\"old\": \"Old\""), "locale gaps are filled");
    let output = translify(dir.path(), &["audit-fix"]);
    assert_eq!(code(&output), 0);
    assert_eq!(read(dir.path(), "messages/en.json"), EN);
    assert_eq!(code(&translify(dir.path(), &["audit"])), 0, "{}", stdout(&translify(dir.path(), &["audit"])));
}

#[test]
fn split_translations_uses_the_configured_depth_unless_given() {
    let catalog = "{\n  \"auth\": {\n    \"login\": {\n      \"title\": \"Log in\"\n    },\n    \"logout\": \"Log out\"\n  },\n  \"home\": {\n    \"title\": \"Home\"\n  }\n}\n";
    let dir = project(&[("messages/en.json", catalog)]);
    write(dir.path(), ".translify/config.yml", &format!("{CONFIG}  split:\n    depth: 2\n"));
    let output = translify(dir.path(), &["split-translations", "--dry-run"]);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("+ messages/en/auth-login.json"), "{}", stdout(&output));
    assert!(dir.path().join("messages/en.json").exists());

    let output = translify(dir.path(), &["split-translations", "--depth", "1"]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert!(!dir.path().join("messages/en.json").exists());
    assert_eq!(
        read(dir.path(), "messages/en/auth.json"),
        "{\n  \"auth\": {\n    \"login\": {\n      \"title\": \"Log in\"\n    },\n    \"logout\": \"Log out\"\n  }\n}\n"
    );
    assert_eq!(read(dir.path(), "messages/en/home.json"), "{\n  \"home\": {\n    \"title\": \"Home\"\n  }\n}\n");
}

#[test]
fn hardcoded_fix_replaces_text_and_adds_keys() {
    let dir = project(&[
        ("src/components/Header.tsx", "export function Header({ t }) {\n  return <h1>Hello world</h1>;\n}\n"),
        ("messages/en.json", "{}\n"),
        ("messages/fr.json", "{}\n"),
    ]);
    let output = translify(dir.path(), &["hardcoded-fix", "--dry-run"]);
    assert_eq!(code(&output), 0);
    assert!(read(dir.path(), "src/components/Header.tsx").contains("Hello world"));

    let output = translify(dir.path(), &["hardcoded-fix", "--empty"]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert_eq!(
        read(dir.path(), "src/components/Header.tsx"),
        "export function Header({ t }) {\n  return <h1>{t(\"ComponentsHeader.helloWorld\")}</h1>;\n}\n"
    );
    assert_eq!(read(dir.path(), "messages/en.json"), "{\n  \"ComponentsHeader\": {\n    \"helloWorld\": \"Hello world\"\n  }\n}\n");
    assert_eq!(read(dir.path(), "messages/fr.json"), "{\n  \"ComponentsHeader\": {\n    \"helloWorld\": \"\"\n  }\n}\n");
}

#[test]
fn optimize_sorts_keys_and_add_languages_creates_catalogs() {
    let dir = project(&[("messages/en.json", "{\n  \"b\": \"B\",\n  \"a\": \"\"\n}\n")]);
    let output = translify(dir.path(), &["optimize", "--no-sort"]);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("1 empty"), "{}", stdout(&output));
    assert_eq!(read(dir.path(), "messages/en.json"), "{\n  \"b\": \"B\",\n  \"a\": \"\"\n}\n");
    assert_eq!(code(&translify(dir.path(), &["optimize"])), 0);
    assert_eq!(read(dir.path(), "messages/en.json"), "{\n  \"a\": \"\",\n  \"b\": \"B\"\n}\n");

    assert_eq!(code(&translify(dir.path(), &["add-languages", "fr", "de", "--dry-run"])), 0);
    assert!(!dir.path().join("messages/fr.json").exists());
    let output = translify(dir.path(), &["add-languages", "fr", "--empty"]);
    assert_eq!(code(&output), 0);
    assert_eq!(read(dir.path(), "messages/fr.json"), "{\n  \"a\": \"\",\n  \"b\": \"\"\n}\n");
    assert!(stdout(&translify(dir.path(), &["add-languages", "fr"])).contains("= messages/fr.json exists"));
}

#[test]
fn a_translify_1_project_is_not_migrated_outside_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "translify.config.json", "{\"translations\": {\"default_language\": \"en\"}}");
    write(dir.path(), "messages/en.json", "{}");
    let output = translify(dir.path(), &["audit"]);
    assert_eq!(code(&output), 2);
    assert!(stderr(&output).contains("run `translify migrate`"), "{}", stderr(&output));
    assert!(!dir.path().join(".translify").exists());
}

#[test]
fn translate_and_review_need_an_api_key() {
    let dir = project(&[("messages/en.json", EN), ("messages/fr.json", "{}\n")]);
    for command in ["translate", "review"] {
        let output = translify(dir.path(), &[command]);
        assert_eq!(code(&output), 2, "{command}");
        assert!(stderr(&output).contains("OPENAI_API_KEY"), "{command}: {}", stderr(&output));
    }
    let output = translify(dir.path(), &["translate", "--dry-run"]);
    assert_eq!(code(&output), 0, "a dry run sends nothing: {}", stderr(&output));
    assert!(stderr(&output).contains("[dry-run] Would translate 1 key in 1 file"), "{}", stderr(&output));
    assert!(stdout(&output).contains("messages/fr.json  1 key"));
    assert_eq!(read(dir.path(), "messages/fr.json"), "{}\n");
}
