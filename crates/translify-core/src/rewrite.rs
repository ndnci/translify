// cspell:ignore Créer Creer

//! `hardcoded-fix`: replacing hardcoded text with translation calls, as a pure function over
//! file texts. The caller reads the files, extracts their hardcoded text (see
//! [`crate::extract`]), runs a [`HardcodedFixer`] over each file in scan order, then writes the
//! new texts and adds the new keys to the catalogs ([`target_file`] chooses the file of each
//! language).
//!
//! Each piece of text gets the key of an existing default-language translation with the same
//! value, or a new key `Context.camelCaseText` (`Context` being the forced context, else the
//! namespace of the file's `useTranslations`/`getTranslations` translator, else one derived from
//! the file's path), made unique with a number. JSX text and JSX attribute strings become
//! `{t("key")}`, other strings `t("key")`; the function is the file's translator variable, else
//! the one given, else the first configured translation function. As in Translify 1, no import or
//! hook is added: a file without a translator gets calls to that function as is.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use translify_config::Config;
use unicode_normalization::UnicodeNormalization;

use crate::{Entry, EntryKind, HardcodedKind};

/// Choices of the `hardcoded-fix` command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixOptions {
    /// The function to call when a file has no translator variable (`--function`).
    pub function: Option<String>,
    /// The context of every new key (`--context`), instead of the file's.
    pub context: Option<String>,
}

/// One piece of hardcoded text replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    /// Byte offset where the replaced node starts in the original text.
    pub start: u32,
    /// Byte offset where it ends.
    pub end: u32,
    /// The code put in its place, such as `{t("Home.welcome")}`.
    pub code: String,
    /// The full key, namespace included.
    pub key: String,
    /// The text that was replaced, which is the key's default-language value.
    pub value: String,
    /// Whether the key already existed with that value.
    pub reused: bool,
}

/// A key to add to the catalogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewKey {
    /// The full key.
    pub key: String,
    /// Its default-language value: the hardcoded text.
    pub value: String,
}

/// The result of fixing one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFix {
    /// The file's new text.
    pub text: String,
    /// The replacements, in the order of the entries.
    pub replacements: Vec<Replacement>,
    /// The keys this file adds, in order.
    pub added: Vec<NewKey>,
}

/// Replaces hardcoded text file after file, keeping track of the keys already used or added so
/// that the same text gets the same key everywhere.
#[derive(Debug)]
pub struct HardcodedFixer<'c> {
    root: PathBuf,
    config: &'c Config,
    options: FixOptions,
    used_keys: HashSet<String>,
    value_to_key: HashMap<String, String>,
}

impl<'c> HardcodedFixer<'c> {
    /// A fixer for the project in `root`. `existing` lists the default language's translations
    /// as flattened `(key, value)` pairs, in catalog order: the first key of a value is the one
    /// reused for that text.
    pub fn new<K, V>(root: &Path, config: &'c Config, options: FixOptions, existing: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        let mut used_keys = HashSet::new();
        let mut value_to_key = HashMap::new();
        for (key, value) in existing {
            let key = key.into();
            value_to_key.entry(value.into()).or_insert_with(|| key.clone());
            used_keys.insert(key);
        }
        Self { root: root.to_path_buf(), config, options, used_keys, value_to_key }
    }

    /// Replaces the hardcoded text of one file. `entries` are the file's extraction entries;
    /// those that are not hardcoded text are ignored.
    pub fn fix_file(&mut self, path: &Path, text: &str, entries: &[Entry]) -> FileFix {
        let translator = Translator::detect(text);
        let mut replacements = Vec::new();
        let mut added = Vec::new();
        for entry in entries {
            let (Some(start), Some(end), Some(kind)) = (entry.start, entry.end, entry.hardcoded_kind) else { continue };
            if entry.kind != EntryKind::HardcodedText {
                continue;
            }
            let value = entry.key.clone();
            let existing = self.value_to_key.get(&value).cloned();
            let reused = existing.is_some();
            let key = existing.unwrap_or_else(|| {
                let context = self
                    .options
                    .context
                    .clone()
                    .or_else(|| translator.namespace.clone())
                    .unwrap_or_else(|| derive_context(path, &self.root));
                unique_key(&context, &value, &self.used_keys)
            });
            let call_key =
                translator.namespace.as_ref().and_then(|namespace| key.strip_prefix(namespace.as_str())?.strip_prefix('.')).unwrap_or(&key);
            let function = [
                Some(translator.variable.as_str()),
                self.options.function.as_deref(),
                self.config.extraction.translation_functions.first().map(String::as_str),
            ]
            .into_iter()
            .flatten()
            .find(|function| !function.is_empty())
            .unwrap_or("t");
            let call = format!("{function}({})", json_string(call_key));
            let code = if kind == HardcodedKind::StringLiteral { call } else { format!("{{{call}}}") };
            if !reused {
                self.used_keys.insert(key.clone());
                self.value_to_key.insert(value.clone(), key.clone());
                added.push(NewKey { key: key.clone(), value: value.clone() });
            }
            replacements.push(Replacement { start, end, code, key, value, reused });
        }
        FileFix { text: apply(text, &replacements), replacements, added }
    }
}

/// The catalog file of `language` that gets a new key: the file that already has the key's first
/// segment, else the only file, else `translations.split.output_pattern` with `{language}` and
/// `{group}` (the first segment in kebab case), else the first file. `files` are the language's
/// catalogs; `has_group(file, group)` tells whether a file has that top-level key.
pub fn target_file<P: AsRef<Path>>(
    key: &str,
    language: &str,
    files: &[P],
    has_group: impl Fn(&Path, &str) -> bool,
    root: &Path,
    config: &Config,
) -> Option<PathBuf> {
    let group = key.split('.').next().unwrap_or(key);
    if let Some(file) = files.iter().find(|file| has_group(file.as_ref(), group)) {
        return Some(file.as_ref().to_path_buf());
    }
    if let [file] = files {
        return Some(file.as_ref().to_path_buf());
    }
    if let Some(pattern) = &config.translations.split.output_pattern {
        let path = PathBuf::from(pattern.replace("{language}", language).replace("{group}", &slugify(group)));
        return Some(if path.is_absolute() { path } else { root.join(path) });
    }
    files.first().map(|file| file.as_ref().to_path_buf())
}

/// The translator a file declares: `const t = useTranslations("Home")` or
/// `const t = await getTranslations({ namespace: "Home" })`, the first one in the text.
#[derive(Debug, Default)]
struct Translator {
    variable: String,
    namespace: Option<String>,
}

static TRANSLATOR: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"const\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*=\s*(?:await\s+)?(?:useTranslations|getTranslations)\s*\(([\s\S]*?)\)").ok()
});
static NAMESPACE_PROPERTY: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"namespace\s*:\s*["'`]([^"'`]+)["'`]"#).ok());
static NAMESPACE_ARGUMENT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"^\s*["'`]([^"'`]+)["'`]"#).ok());

impl Translator {
    fn detect(text: &str) -> Self {
        let Some(captures) = TRANSLATOR.as_ref().and_then(|regex| regex.captures(text)) else { return Self::default() };
        let arguments = captures.get(2).map_or("", |found| found.as_str());
        let namespace = [&NAMESPACE_PROPERTY, &NAMESPACE_ARGUMENT]
            .into_iter()
            .find_map(|regex| regex.as_ref()?.captures(arguments)?.get(1).map(|found| found.as_str().to_owned()));
        Self { variable: captures.get(1).map_or_else(String::new, |found| found.as_str().to_owned()), namespace }
    }
}

/// The context of a file's new keys: its parent directory and its name in Pascal case
/// (`components/Header.tsx` gives `ComponentsHeader`), the directory alone for `page`, `layout`
/// and `index` files, ignoring `[param]` and `(group)` directories.
fn derive_context(path: &Path, root: &Path) -> String {
    let name = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new(""));
    let relative = relative_path(root, dir);
    let parts: Vec<&str> =
        relative.split(['/', '\\']).filter(|part| !part.is_empty() && !part.starts_with('[') && !part.starts_with('(')).collect();
    let stem = if ["page", "layout", "index"].contains(&name.as_str()) { parts.last().copied().unwrap_or(&name) } else { &name };
    let joined = match parts.last() {
        Some(previous) if previous != &stem => format!("{previous}-{stem}"),
        _ => stem.to_owned(),
    };
    let context = pascal_case(&joined);
    if context.is_empty() { "Translations".to_owned() } else { context }
}

/// `to` relative to `from`, as Node.js `path.relative` gives it, with `/` separators.
fn relative_path(from: &Path, to: &Path) -> String {
    let from: Vec<Component> = from.components().filter(|component| *component != Component::CurDir).collect();
    let to: Vec<Component> = to.components().filter(|component| *component != Component::CurDir).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = from[common..].iter().map(|_| "..".to_owned()).collect();
    parts.extend(to[common..].iter().map(|component| component.as_os_str().to_string_lossy().into_owned()));
    parts.join("/")
}

/// A new key, `context.camelCaseText`, with a number when it is taken.
fn unique_key(context: &str, text: &str, used: &HashSet<String>) -> String {
    let camel = camel_case(text);
    let base = format!("{context}.{}", if camel.is_empty() { "text" } else { &camel });
    let mut key = base.clone();
    let mut index = 2;
    while used.contains(&key) {
        key = format!("{base}{index}");
        index += 1;
    }
    key
}

fn camel_case(text: &str) -> String {
    let pascal = pascal_case(text);
    let mut characters = pascal.chars();
    characters.next().map(|first| first.to_ascii_lowercase().to_string() + characters.as_str()).unwrap_or_default()
}

/// The first eight words of `text`, accents removed, in Pascal case: `Créer un compte` gives
/// `CreerUnCompte`.
fn pascal_case(text: &str) -> String {
    let plain: String = text
        .nfkd()
        .filter(|character| !('\u{300}'..='\u{36F}').contains(character))
        .map(|character| if character.is_ascii_alphanumeric() { character } else { ' ' })
        .collect();
    plain
        .split(' ')
        .filter(|word| !word.is_empty())
        .take(8)
        .map(|word| {
            let mut characters = word.chars();
            characters.next().map(|first| first.to_ascii_uppercase().to_string() + characters.as_str()).unwrap_or_default()
        })
        .collect()
}

/// `HomePage` gives `home-page`.
fn slugify(value: &str) -> String {
    let mut spaced = String::with_capacity(value.len() + 4);
    let mut previous: Option<char> = None;
    for character in value.chars() {
        if character.is_ascii_uppercase() && previous.is_some_and(|previous| previous.is_ascii_lowercase() || previous.is_ascii_digit()) {
            spaced.push('-');
        }
        spaced.push(character);
        previous = Some(character);
    }
    let words: Vec<&str> = spaced.split(|character: char| !character.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect();
    words.join("-").to_lowercase()
}

/// A JSON string literal, as `JSON.stringify` writes it.
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(control))),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Applies replacements from the end of the text, skipping any that would overlap one already
/// applied or does not fall on character boundaries.
fn apply(text: &str, replacements: &[Replacement]) -> String {
    let mut ordered: Vec<&Replacement> = replacements.iter().collect();
    ordered.sort_by_key(|replacement| std::cmp::Reverse(replacement.start));
    let mut result = text.to_owned();
    let mut limit = text.len();
    for replacement in ordered {
        let (start, end) = (replacement.start as usize, replacement.end as usize);
        if start > end || end > limit || !result.is_char_boundary(start) || !result.is_char_boundary(end) {
            continue;
        }
        result.replace_range(start..end, &replacement.code);
        limit = start;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pascal_and_camel_case() {
        assert_eq!(pascal_case("Créer un compte"), "CreerUnCompte");
        assert_eq!(pascal_case("  hello, world!  "), "HelloWorld");
        assert_eq!(pascal_case("one two three four five six seven eight nine"), "OneTwoThreeFourFiveSixSevenEight");
        assert_eq!(pascal_case("ﬁne"), "Fine");
        assert_eq!(pascal_case("!!!"), "");
        assert_eq!(camel_case("Welcome home"), "welcomeHome");
        assert_eq!(camel_case("42 items"), "42Items");
    }

    #[test]
    fn unique_keys_get_a_number() {
        let used: HashSet<String> = ["Home.welcome".to_owned(), "Home.welcome2".to_owned()].into();
        assert_eq!(unique_key("Home", "Welcome", &used), "Home.welcome3");
        assert_eq!(unique_key("Home", "Hello", &used), "Home.hello");
        assert_eq!(unique_key("Home", "...", &used), "Home.text");
    }

    #[test]
    fn contexts_come_from_paths() {
        let root = Path::new("/project");
        assert_eq!(derive_context(Path::new("/project/src/components/Header.tsx"), root), "ComponentsHeader");
        assert_eq!(derive_context(Path::new("/project/src/app/[locale]/settings/page.tsx"), root), "Settings");
        assert_eq!(derive_context(Path::new("/project/src/app/(marketing)/about/layout.tsx"), root), "About");
        assert_eq!(derive_context(Path::new("/project/Header.tsx"), root), "Header");
        assert_eq!(derive_context(Path::new("/project/index.ts"), root), "Index");
        assert_eq!(derive_context(Path::new("/project/src/user-menu/user-menu.tsx"), root), "UserMenu");
        assert_eq!(derive_context(Path::new("/project/src/[id]/(x).tsx"), root), "SrcX");
        assert_eq!(derive_context(Path::new("/elsewhere/lib/ü.ts"), root), "LibU");
    }

    #[test]
    fn translators_are_found_in_the_text() {
        let translator = Translator::detect("const t = useTranslations('Home');\nconst u = useTranslations('Other');");
        assert_eq!((translator.variable.as_str(), translator.namespace.as_deref()), ("t", Some("Home")));
        let translator = Translator::detect("const tr = await getTranslations({ locale, namespace: \"Server\" });");
        assert_eq!((translator.variable.as_str(), translator.namespace.as_deref()), ("tr", Some("Server")));
        let translator = Translator::detect("const t = useTranslations();");
        assert_eq!((translator.variable.as_str(), translator.namespace), ("t", None));
        assert_eq!(Translator::detect("let t = useTranslations('Home');").variable, "");
    }

    #[test]
    fn slugs_and_json_strings() {
        assert_eq!(slugify("HomePage"), "home-page");
        assert_eq!(slugify("user2Profile_settings"), "user2-profile-settings");
        assert_eq!(slugify("ABC"), "abc");
        assert_eq!(json_string("a\"b\\c\nd\u{1}é"), "\"a\\\"b\\\\c\\nd\\u0001é\"");
    }

    #[test]
    fn replacements_apply_from_the_end() {
        let replacement = |start, end, code: &str| Replacement {
            start,
            end,
            code: code.to_owned(),
            key: String::new(),
            value: String::new(),
            reused: false,
        };
        let text = "<p>Hi</p><b>Yo</b>";
        let replacements = [replacement(3, 5, "{a}"), replacement(12, 14, "{b}"), replacement(4, 13, "{overlap}")];
        assert_eq!(apply(text, &replacements), "<p>{a}</p><b>{b}</b>");
    }

    #[test]
    fn target_files() {
        let config = Config::default();
        let root = Path::new("/p");
        let files = [PathBuf::from("/p/messages/en/home.json"), PathBuf::from("/p/messages/en/auth.json")];
        let has = |file: &Path, group: &str| file.ends_with(format!("{}.json", group.to_lowercase()));
        assert_eq!(target_file("Auth.title", "en", &files, has, root, &config), Some(files[1].clone()));
        assert_eq!(target_file("Other.title", "en", &files, has, root, &config), Some(files[0].clone()));
        assert_eq!(target_file("Other.title", "en", &files[..1], has, root, &config), Some(files[0].clone()));
        let mut config = Config::default();
        config.translations.split.output_pattern = Some("messages/{language}/{group}.json".into());
        assert_eq!(target_file("UserMenu.title", "fr", &files, has, root, &config), Some(PathBuf::from("/p/messages/fr/user-menu.json")));
        assert_eq!(target_file::<PathBuf>("Home.title", "en", &[], has, root, &Config::default()), None);
    }
}
