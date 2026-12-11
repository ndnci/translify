// cspell:ignore Créer compte Привет

//! Extraction of keys and hardcoded text, scanning, and `hardcoded-fix` rewrites.

use std::path::{Path, PathBuf};

use translify_config::Config;
use translify_core::extract::{self, Extractor, FileExtraction};
use translify_core::rewrite::{FixOptions, HardcodedFixer};
use translify_core::scan;
use translify_core::{EntryKind, HardcodedKind};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/extract").join(name)
}

fn config(translation: &[&str], namespace: &[&str]) -> Config {
    let mut config = Config::default();
    config.extraction.translation_functions = translation.iter().map(|name| (*name).to_owned()).collect();
    config.extraction.namespace_functions = namespace.iter().map(|name| (*name).to_owned()).collect();
    config.extraction.ignored_words.clear();
    config.extraction.ignored_patterns.clear();
    config
}

fn keys(extraction: &FileExtraction) -> Vec<&str> {
    extraction.entries.iter().filter(|entry| entry.kind == EntryKind::TranslationCall).map(|entry| entry.key.as_str()).collect()
}

fn texts(extraction: &FileExtraction) -> Vec<&str> {
    extraction.hardcoded().map(|entry| entry.key.as_str()).collect()
}

#[test]
fn parses_typescript_tsx_and_modern_syntax() {
    let config = Config::default();
    for (source, file) in [
        ("const x: string = 'hello';", "file.ts"),
        ("export const Comp = () => <div>Hello</div>;", "comp.tsx"),
        ("const x = obj?.foo?.bar ?? (a ||= b);", "file.ts"),
        ("const n = <T,>(value: T) => value as unknown as T;", "generic.tsx"),
        ("export const Legacy = () => <span>Text</span>;", "legacy.js"),
        ("return 1;", "script.mjs"),
    ] {
        let extraction = extract::extract_source(source, Path::new(file), &config);
        assert!(extraction.errors.is_empty(), "{file}: {:?}", extraction.errors);
    }
}

#[test]
fn reports_syntax_errors() {
    let extraction = extract::extract_source("const = ;\nt('a');", Path::new("broken.ts"), &Config::default());
    assert!(!extraction.errors.is_empty());
    assert!(extraction.errors[0].starts_with("1:"), "{:?}", extraction.errors);
    // JSX is not TypeScript.
    let extraction = extract::extract_source("const a = <div>Hi</div>;", Path::new("file.ts"), &Config::default());
    assert!(!extraction.errors.is_empty());
}

const PAGE: &str = "
import { useTranslation } from 'next-intl';

export function Page() {
  const t = useTranslation();
  const title = t('home.title');
  const desc = t('home.description');
  const ok = i18n.t('buttons.ok');
  return <div>{t('page.body')}</div>;
}
";

#[test]
fn extracts_string_literals_from_translation_calls() {
    let extraction = extract::extract_source(PAGE, Path::new("test.tsx"), &config(&["t", "i18n.t"], &[]));
    assert_eq!(keys(&extraction), ["home.title", "home.description", "buttons.ok", "page.body"]);
    let ok = extraction.entries.iter().find(|entry| entry.key == "buttons.ok").unwrap();
    assert_eq!((ok.line, ok.column, ok.call_expression.as_deref()), (8, 13, Some("i18n.t")));
    assert_eq!((ok.start, ok.end, ok.hardcoded_kind), (None, None, None));

    let only_t = extract::extract_source(PAGE, Path::new("test.tsx"), &config(&["t"], &[]));
    let title = only_t.entries.iter().find(|entry| entry.key == "home.title").unwrap();
    assert_eq!((title.line, title.column), (6, 16));
    assert!(!keys(&only_t).contains(&"buttons.ok"));
}

const NAMESPACED: &str = r#"
import { useTranslations, getTranslations } from 'next-intl';

export function ToolPage() {
  const t = useTranslations("CommonMessage");
  const label = t("pleaseLogin");
  const plain = greet("hello");
  return <div>{label}</div>;
}

export async function serverFn() {
  const t = await getTranslations({ namespace: "ServerCommon" });
  return t("welcome");
}
"#;

#[test]
fn prefixes_keys_with_the_bound_namespace() {
    let extraction =
        extract::extract_source(NAMESPACED, Path::new("namespaced.tsx"), &config(&["t", "greet"], &["useTranslations", "getTranslations"]));
    assert_eq!(keys(&extraction), ["CommonMessage.pleaseLogin", "hello", "ServerCommon.welcome"]);
}

#[test]
fn namespaces_follow_scopes_and_code_order() {
    let source = r#"
function early() { return t("early"); }
const t = useTranslations("Top");
function Component() {
  const inner = t("inner");
  {
    const t = useTranslations();
    t("unbound");
  }
  const shadow = (t) => t("param");
  return t?.("optional") + i18n?.t("member") + $t(`template`) + t(`with ${x}`) + t(name);
}
"#;
    let config = config(&["t", "i18n.t", "$t"], &["useTranslations"]);
    let extraction = extract::extract_source(source, Path::new("scopes.ts"), &config);
    assert_eq!(keys(&extraction), ["early", "Top.inner", "unbound", "param", "template"]);
}

#[test]
fn ignores_keys_by_word_and_pattern() {
    let mut config = config(&["t"], &[]);
    config.extraction.ignored_words = vec!["OK".into()];
    config.extraction.ignored_patterns = vec!["^v[0-9]+$".into(), "(".into()];
    config.extraction.custom_regex_patterns = vec!["^internal\\.".into()];
    let extraction = extract::extract_source("t('OK'); t('v2'); t('internal.x'); t(' '); t('kept');", Path::new("a.ts"), &config);
    assert_eq!(keys(&extraction), ["kept"]);
}

#[test]
fn resolves_wrapper_hooks_across_files() {
    let root = fixture("wrapper");
    let config = config(&["t", "tc", "c"], &["useTranslations", "useFeatureI18n", "usePanelI18n"]);
    let extractor = Extractor::new(&root, &config);
    let extraction = extractor.extract_file(&root.join("src/components/WidgetPanel.tsx"));
    assert!(extraction.errors.is_empty(), "{:?}", extraction.errors);
    // `useFeatureI18n` comes from a relative import, `usePanelI18n` from the `@/*` alias of
    // tsconfig.json, an `index.ts` file, an arrow function and its second parameter.
    assert_eq!(keys(&extraction), ["WidgetPanel.label.titlePlaceholder", "Shared.helperText", "Common.close", "SidePanel.heading"]);
    // Only the first argument of a namespace function is a translation argument.
    assert_eq!(texts(&extraction), ["SidePanel"]);
}

#[test]
fn unresolved_wrapper_hooks_fall_back_to_the_call_namespace() {
    let source = r#"
import { useLocalI18n } from './missing';
const { t, tc } = useLocalI18n("Panel");
t("a"); tc("b");
"#;
    let config = config(&["t", "tc"], &["useLocalI18n"]);
    let extraction = extract::extract_source(source, &fixture("wrapper").join("src/components/Other.tsx"), &config);
    assert_eq!(keys(&extraction), ["Panel.a", "Panel.b"]);
}

const HARDCODED: &str = r#"
import { Button } from './Button';

export function Page() {
  const t = useTranslations("Home");
  const serverT = getTranslations({ namespace: "ServerHome" });
  return (
    <main>
      <h1>Welcome home</h1>
      <button>Login</button>
      <input placeholder="Search tools" className="rounded-md" />
      <Button>{t("actions.save")}</Button>
    </main>
  );
}
"#;

#[test]
fn detects_visible_hardcoded_text() {
    let extraction =
        extract::extract_source(HARDCODED, Path::new("hardcoded.tsx"), &config(&["t"], &["useTranslations", "getTranslations"]));
    assert_eq!(texts(&extraction), ["Welcome home", "Login", "Search tools"]);
    let kinds: Vec<_> = extraction.hardcoded().map(|entry| entry.hardcoded_kind).collect();
    assert_eq!(kinds, [Some(HardcodedKind::JsxText), Some(HardcodedKind::JsxText), Some(HardcodedKind::JsxAttribute)]);
    let welcome = extraction.hardcoded().next().unwrap();
    assert_eq!((welcome.line, welcome.column), (9, 10));
    assert_eq!(&HARDCODED[welcome.start.unwrap() as usize..welcome.end.unwrap() as usize], "Welcome home");
    let search = extraction.hardcoded().nth(2).unwrap();
    assert_eq!(&HARDCODED[search.start.unwrap() as usize..search.end.unwrap() as usize], "\"Search tools\"");
}

#[test]
fn hardcoded_text_rules() {
    let source = r#"'use client';
import type { Kind } from "./types";
export * from "./reexport";
export { x } from "./named";
type Mode = "light mode" | "dark mode";
const labels = { "Object key": "Object value", namespace: "Not a namespace call" };
const value = record["Computed name"] + record?.["Optional name"];
const { "Pattern key": renamed = "Default value" } = labels;
const hook = useTranslations({ namespace: "Hook namespace" });
const nested = getTranslations(wrap({ namespace: "Nested namespace" }));
const technical = ["home.title", "./path/to", "/api/users?id=1", "user_id", "12", "API", "Привет", "Créer un compte"];
export function View() {
  return (
    <section aria-label="Main section" data-testid="Test id" xlink:title="Namespaced title">
      Tom &amp; Jerry&nbsp;forever
      {"Expression string"}
      <img alt="Alt text" src="/logo.png" className="Some classes" title={"Braced title"} />
      {" "}
    </section>
  );
}
"#;
    let mut config = config(&["t"], &["useTranslations", "getTranslations"]);
    config.extraction.ignored_words = vec!["API".into()];
    let extraction = extract::extract_source(source, Path::new("rules.tsx"), &config);
    assert_eq!(
        texts(&extraction),
        [
            "Object value",
            "Not a namespace call",
            "Optional name",
            "Default value",
            "Nested namespace",
            "Créer un compte",
            "Main section",
            "Tom & Jerry forever",
            "Expression string",
            "Alt text",
            "Braced title",
        ]
    );
}

#[test]
fn columns_count_utf16_code_units() {
    let source = "const a = \"😀 é\"; const b = \"Second text\";\nt('key');";
    let extraction = extract::extract_source(source, Path::new("a.ts"), &config(&["t"], &[]));
    let columns: Vec<_> = extraction.entries.iter().map(|entry| (entry.key.as_str(), entry.line, entry.column)).collect();
    // `😀 é` has no Latin letter but `é`, which counts.
    assert_eq!(columns, [("😀 é", 1, 10), ("Second text", 1, 28), ("key", 2, 0)]);
    let second = &extraction.entries[1];
    assert_eq!(&source[second.start.unwrap() as usize..second.end.unwrap() as usize], "\"Second text\"");
}

#[test]
fn detection_filters_leave_keys_alone() {
    let mut config = config(&["t"], &[]);
    config.detection.ignore_files_containing = vec!["@generated".into()];
    config.detection.ignore_paths_containing = vec!["__mocks__".into()];
    config.detection.ignore_filenames_matching = vec![r"\.stories\.".into()];
    let source = "// @generated\nconst a = 'Some text'; t('key');";
    let extraction = extract::extract_source(source, Path::new("src/a.ts"), &config);
    assert_eq!((keys(&extraction), texts(&extraction)), (vec!["key"], vec![]));
    let plain = "const a = 'Some text';";
    for path in ["src/__mocks__/a.ts", "src/A.stories.tsx"] {
        assert!(texts(&extract::extract_source(plain, Path::new(path), &config)).is_empty(), "{path}");
    }
    assert_eq!(texts(&extract::extract_source(plain, Path::new("src/a.ts"), &config)), ["Some text"]);
    // Paths are relative to the project root.
    let extractor = Extractor::new(Path::new("/home/__mocks__/project"), &config);
    assert_eq!(texts(&extractor.extract_source(plain, Path::new("/home/__mocks__/project/src/a.ts"))), ["Some text"]);
}

#[test]
fn source_files_follow_include_and_exclude() {
    let root = fixture("wrapper");
    let mut config = Config::default();
    config.source.include = vec!["src/**/*.{ts,tsx,js}".into(), "./src/hooks/*.ts".into()];
    config.source.exclude = vec!["**/*.test.*".into(), "**/vendor/**".into()];
    let files: Vec<String> =
        scan::source_files(&root, &config).iter().map(|path| path.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(
        files,
        [
            "src/app/[locale]/page.tsx",
            "src/components/WidgetPanel.tsx",
            "src/components/legacy.js",
            "src/hooks/index.ts",
            "src/hooks/useFeatureI18n.ts",
        ]
    );

    config.source.include = vec!["src/.hidden/*.ts".into(), "src/vendor/**".into()];
    config.source.exclude.clear();
    let files: Vec<PathBuf> =
        scan::source_files(&root, &config).into_iter().map(|path| path.strip_prefix(&root).unwrap().to_path_buf()).collect();
    assert_eq!(files, [PathBuf::from("src/.hidden/secret.ts"), PathBuf::from("src/vendor/index.ts")]);

    config.source.include = vec!["missing/**/*.ts".into()];
    assert!(scan::source_files(&root, &config).is_empty());
}

#[test]
fn extracts_a_whole_project() {
    let root = fixture("wrapper");
    let mut config = config(&["t", "tc", "c"], &["useTranslations", "useFeatureI18n", "usePanelI18n"]);
    config.source.include = vec!["src/**/*.{ts,tsx,js}".into()];
    config.source.exclude = vec!["**/*.test.*".into(), "**/vendor/**".into()];
    let extraction = extract::extract(&root, &config);
    assert_eq!(extraction.files.len(), 5);
    assert_eq!(extraction.errors().count(), 0);
    assert_eq!(
        extraction.keys().into_iter().collect::<Vec<_>>(),
        ["WidgetPanel.label.titlePlaceholder", "Shared.helperText", "Common.close", "SidePanel.heading"]
    );
    let hardcoded: Vec<_> = extraction.hardcoded().map(|entry| entry.key.as_str()).collect();
    // The namespaces of `useTranslations("Shared")` are namespace function arguments.
    assert_eq!(hardcoded, ["Welcome home", "SidePanel", "Legacy text"]);
    let unreadable = Extractor::new(&root, &config).extract_file(&root.join("src/missing.ts"));
    assert!(unreadable.errors[0].starts_with("cannot read the file"));
}

#[test]
fn rewrites_hardcoded_text() {
    let root = Path::new("/project");
    let path = root.join("src/components/Header.tsx");
    let source = r#"export function Header() {
  const tr = useTranslations("Header");
  const label = "Open menu";
  return (
    <header title="Site header">
      Welcome home
      <a>Welcome home</a>
      <b>Save</b>
    </header>
  );
}
"#;
    let config = config(&["t"], &["useTranslations"]);
    let extraction = extract::extract_source(source, &path, &config);
    let mut fixer = HardcodedFixer::new(root, &config, FixOptions::default(), [("Common.save", "Save"), ("Header.welcomeHome", "Other")]);
    let fix = fixer.fix_file(&path, source, &extraction.entries);
    assert_eq!(
        fix.text,
        r#"export function Header() {
  const tr = useTranslations("Header");
  const label = tr("openMenu");
  return (
    <header title={tr("siteHeader")}>{tr("welcomeHome2")}<a>{tr("welcomeHome2")}</a>
      <b>{tr("Common.save")}</b>
    </header>
  );
}
"#
    );
    let added: Vec<_> = fix.added.iter().map(|new| (new.key.as_str(), new.value.as_str())).collect();
    assert_eq!(added, [("Header.openMenu", "Open menu"), ("Header.siteHeader", "Site header"), ("Header.welcomeHome2", "Welcome home")]);
    let reused: Vec<_> = fix.replacements.iter().map(|replacement| replacement.reused).collect();
    assert_eq!(reused, [false, false, false, true, true]);

    // Another file without a translator: the context comes from its path, the function from
    // the options, and the keys already added are reused.
    let other = root.join("src/app/[locale]/settings/page.tsx");
    let source = "export default () => <p>Welcome home<i>Créer un compte</i></p>;";
    let extraction = extract::extract_source(source, &other, &config);
    let fix = fixer.fix_file(&other, source, &extraction.entries);
    assert_eq!(fix.text, r#"export default () => <p>{t("Header.welcomeHome2")}<i>{t("Settings.creerUnCompte")}</i></p>;"#);

    let mut forced = HardcodedFixer::new(
        root,
        &config,
        FixOptions { function: Some("translate".into()), context: Some("Forced".into()) },
        std::iter::empty::<(String, String)>(),
    );
    let fix = forced.fix_file(&other, source, &extraction.entries);
    assert_eq!(fix.text, r#"export default () => <p>{translate("Forced.welcomeHome")}<i>{translate("Forced.creerUnCompte")}</i></p>;"#);
}
