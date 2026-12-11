//! `split-translations`: distributing each language's keys between group files
//! (`messages/en/auth.json`, `messages/en/tools.json`), and the grouping rules that also route
//! new keys to their file.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use regex::RegexBuilder;
use translify_config::{GroupMatch, Split};

use crate::catalog::{self, CatalogFile, Error, FileWrite, Plan, Style};

/// A custom group: the keys it takes go to `{name}.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The group's name.
    pub name: String,
    /// Case-insensitive regular expressions, or substrings when they are not valid ones.
    pub matchers: Vec<String>,
}

/// How to split catalogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitOptions {
    /// Dot-key depth of the default grouping: 1 puts `auth.login.title` in `auth.json`.
    pub depth: u32,
    /// Custom groups, tried in order before the default grouping.
    pub groups: Vec<Group>,
    /// What the matchers of the custom groups look at.
    pub group_match: GroupMatch,
    /// Path of a group's file relative to the project root, with `{language}` and `{group}`;
    /// by default next to each catalog, in a directory named after its language.
    pub output_pattern: Option<String>,
    /// Keep the catalogs that were split instead of removing them.
    pub keep_source: bool,
}

impl SplitOptions {
    /// The options of `translations.split`.
    pub fn from_config(split: &Split) -> Self {
        Self {
            depth: split.depth,
            groups: split.groups.iter().map(|group| Group { name: group.name().to_owned(), matchers: group.matchers() }).collect(),
            group_match: split.group_match,
            output_pattern: split.output_pattern.clone(),
            keep_source: false,
        }
    }
}

/// Parses the `--groups` option: `tools=tool|foo,auth=auth`; a name alone matches itself.
pub fn parse_groups(input: &str) -> Vec<Group> {
    input
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut halves = part.split('=');
            let name = halves.next().unwrap_or_default().to_owned();
            let matchers: Vec<String> = match halves.next() {
                Some(raw) if !raw.is_empty() => raw.split('|').filter(|matcher| !matcher.is_empty()).map(str::to_owned).collect(),
                _ => vec![name.clone()],
            };
            Group { name, matchers }
        })
        .collect()
}

/// The custom group a key belongs to, if any. `value` is what value matchers look at.
pub fn custom_group<'a>(key: &str, value: &str, groups: &'a [Group], group_match: GroupMatch) -> Option<&'a Group> {
    let haystacks: &[&str] = match group_match {
        GroupMatch::Keys => &[key],
        GroupMatch::Values => &[value],
        GroupMatch::Both => &[key, value],
    };
    groups.iter().find(|group| group.matchers.iter().any(|matcher| haystacks.iter().any(|haystack| matches(haystack, matcher))))
}

/// The group a key belongs to: its custom group, or its first `depth` segments.
pub fn group_of(key: &str, value: &str, options: &SplitOptions) -> String {
    match custom_group(key, value, &options.groups, options.group_match) {
        Some(group) => group.name.clone(),
        None => key.split('.').take(usize::try_from(options.depth).unwrap_or(usize::MAX)).collect::<Vec<_>>().join("."),
    }
}

fn matches(haystack: &str, matcher: &str) -> bool {
    match RegexBuilder::new(matcher).case_insensitive(true).build() {
        Ok(regex) => regex.is_match(haystack),
        Err(_) => haystack.to_lowercase().contains(&matcher.to_lowercase()),
    }
}

/// A group name as a file name: `authLogin.page` gives `auth-login-page`.
pub fn slugify(value: &str) -> String {
    let characters: Vec<char> = value.chars().collect();
    let mut spaced = String::with_capacity(value.len());
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        spaced.push(character);
        if (character.is_ascii_lowercase() || character.is_ascii_digit()) && characters.get(index + 1).is_some_and(char::is_ascii_uppercase)
        {
            spaced.push('-');
            spaced.push(characters[index + 1]);
            index += 1;
        }
        index += 1;
    }
    let mut slug = String::with_capacity(spaced.len());
    for character in spaced.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_owned()
}

/// The output pattern Translify 1 infers for a catalog, relative to the project root: a
/// directory named after the language next to a single-file catalog (`messages/en.json` gives
/// `messages/en/{group}.json`), the language directory's parent for a split one.
pub fn infer_output_pattern(file: &CatalogFile) -> String {
    let (directory, name) = match file.relative.rsplit_once('/') {
        Some((directory, name)) => (directory, name),
        None => ("", file.relative.as_str()),
    };
    let join = |parts: &[&str]| parts.iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join("/");
    if name.strip_suffix(".json").unwrap_or(name) == file.language {
        return join(&[directory, &file.language, "{group}.json"]);
    }
    let segments: Vec<&str> = directory.split('/').collect();
    match segments.iter().position(|segment| *segment == file.language) {
        Some(position) => join(&[&segments[..position].join("/"), "{language}", "{group}.json"]),
        None => join(&[directory, "{language}", "{group}.json"]),
    }
}

/// The file of a group in a language, from an output pattern relative to the project root.
pub fn group_path(root: &Path, pattern: &str, language: &str, group: &str) -> PathBuf {
    catalog::resolve(root, &pattern.replace("{language}", language).replace("{group}", &slugify(group)))
}

/// What `split-translations` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitOutcome {
    /// The files to write and remove.
    pub plan: Plan,
    /// The group files written, in order.
    pub written: Vec<PathBuf>,
    /// The group files that already hold exactly their keys.
    pub unchanged: Vec<PathBuf>,
    /// The catalogs removed because their keys moved to group files.
    pub removed: Vec<PathBuf>,
}

/// Splits every catalog by group. Value matchers look at the default language's value of a
/// key, so that every language splits alike. Group files gather the keys of all the catalogs of
/// their language that map to them, and are written in the style of the first such catalog.
pub fn split(root: &Path, files: &[CatalogFile], default_language: &str, options: &SplitOptions) -> Result<SplitOutcome, Error> {
    if options.depth < 1 {
        return Err(Error::InvalidDepth);
    }
    let default_flat = catalog::language_flat(files, default_language);

    let mut targets: IndexMap<PathBuf, (Style, IndexMap<String, String>)> = IndexMap::new();
    for file in files {
        let pattern = options.output_pattern.clone().unwrap_or_else(|| infer_output_pattern(file));
        for (key, value) in file.flat() {
            let match_value = default_flat.get(&key).unwrap_or(&value);
            let group = group_of(&key, match_value, options);
            let path = group_path(root, &pattern, &file.language, &group);
            targets.entry(path).or_insert_with(|| (file.style(), IndexMap::new())).1.insert(key, value);
        }
    }

    let mut outcome = SplitOutcome { plan: Plan::default(), written: Vec::new(), unchanged: Vec::new(), removed: Vec::new() };
    for (path, (style, entries)) in &targets {
        let existing = files.iter().find(|file| catalog::normalize(&file.path) == *path);
        if existing.is_some_and(|file| {
            file.flat().iter().eq(entries.iter()) && catalog::duplicate_declarations(&file.text).is_ok_and(|found| found.is_empty())
        }) {
            outcome.unchanged.push(path.clone());
            continue;
        }
        let text = catalog::render(&catalog::unflatten(entries), style);
        outcome.plan.writes.push(FileWrite { path: path.clone(), text, created: existing.is_none() && !path.exists() });
        outcome.written.push(path.clone());
    }
    if !options.keep_source {
        for file in files {
            let path = catalog::normalize(&file.path);
            if !targets.contains_key(&path) {
                outcome.removed.push(path.clone());
                outcome.plan.removals.push(path);
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_slugs_like_translify_1() {
        assert_eq!(slugify("authLogin.page"), "auth-login-page");
        assert_eq!(slugify("aBC"), "a-bc");
        assert_eq!(slugify("--Tools & More--"), "tools-more");
        assert_eq!(slugify("v2Api"), "v2-api");
    }

    #[test]
    fn parses_cli_groups() {
        assert_eq!(
            parse_groups("tools=tool|foo, auth ,legal="),
            [
                Group { name: "tools".into(), matchers: vec!["tool".into(), "foo".into()] },
                Group { name: "auth".into(), matchers: vec!["auth".into()] },
                Group { name: "legal".into(), matchers: vec!["legal".into()] },
            ]
        );
    }

    #[test]
    fn groups_keys() {
        let options = SplitOptions {
            depth: 2,
            groups: vec![Group { name: "legal".into(), matchers: vec!["privacy|terms".into(), "[".into()] }],
            group_match: GroupMatch::Both,
            output_pattern: None,
            keep_source: false,
        };
        assert_eq!(group_of("auth.login.title", "Log in", &options), "auth.login");
        assert_eq!(group_of("footer.link", "Terms of use", &options), "legal");
        assert_eq!(group_of("a.[x]", "", &options), "legal");
        assert_eq!(group_of("home", "", &options), "home");
    }
}
