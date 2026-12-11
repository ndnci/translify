//! Finding a project's source files, and the files left out of hardcoded-text detection.
//!
//! Source files are those matching one of `source.include` and none of `source.exclude`, both
//! glob patterns relative to the project root, matched against `/`-separated paths. As in
//! Translify 1 (fast-glob with `dot: false`), a file or directory whose name starts with `.` is
//! only found when a pattern names such a segment explicitly, such as `.storybook/**/*.ts`.
//! Nothing else, such as `.gitignore` files, is taken into account.

use std::path::{Component, Path, PathBuf};

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use ignore::WalkBuilder;
// Patterns from the configuration are JavaScript regular expressions: lookarounds included.
use fancy_regex::Regex;
use translify_config::{Config, Detection};

/// The source files of the project in `root`, sorted as Translify 1 sorted them (by their path
/// as a string). Each path is `root` joined with the file's relative path.
pub fn source_files(root: &Path, config: &Config) -> Vec<PathBuf> {
    let includes = Patterns::new(&config.source.include);
    let excludes = Patterns::new(&config.source.exclude);
    if includes.patterns.is_empty() {
        return Vec::new();
    }
    // Directories whose whole content is excluded (`**/node_modules/**`) are not walked at all.
    let pruned = glob_set(excludes.patterns.iter().filter_map(|pattern| pattern.strip_suffix("/**")));
    let dot_segments = includes.patterns.iter().any(|pattern| pattern.split('/').any(|segment| segment.starts_with('.')));

    let mut files = Vec::new();
    for base in walk_bases(&includes.patterns) {
        let start = if base.is_empty() { root.to_path_buf() } else { root.join(&base) };
        if !start.is_dir() {
            continue;
        }
        let walker = WalkBuilder::new(&start)
            .standard_filters(false)
            .follow_links(false)
            .filter_entry({
                let root = root.to_path_buf();
                let pruned = pruned.clone();
                move |entry| {
                    if !entry.file_type().is_some_and(|kind| kind.is_dir()) || entry.depth() == 0 {
                        return true;
                    }
                    let hidden = entry.file_name().to_string_lossy().starts_with('.');
                    if hidden && !dot_segments {
                        return false;
                    }
                    relative(&root, entry.path()).is_none_or(|path| !pruned.is_match(&path))
                }
            })
            .build();
        for entry in walker.flatten() {
            if !entry.file_type().is_some_and(|kind| kind.is_file()) {
                continue;
            }
            let Some(path) = relative(root, entry.path()) else { continue };
            if includes.matches(&path) && !excludes.set.is_match(&path) {
                files.push(path);
            }
        }
    }
    // Translify 1 sorted absolute paths as strings: `a-b/` comes before `a/`.
    files.sort();
    files.dedup();
    files.into_iter().map(|path| root.join(path)).collect()
}

/// Which files hardcoded-text detection leaves out (`detection.*` in the configuration).
#[derive(Debug, Clone, Default)]
pub struct DetectionFilter {
    files_containing: Vec<String>,
    paths_containing: Vec<String>,
    filenames_matching: Vec<Regex>,
}

impl DetectionFilter {
    /// The filter of a configuration. Invalid regular expressions never match.
    pub fn new(detection: &Detection) -> Self {
        Self {
            files_containing: detection.ignore_files_containing.iter().filter(|text| !text.is_empty()).cloned().collect(),
            paths_containing: detection.ignore_paths_containing.iter().filter(|text| !text.is_empty()).cloned().collect(),
            filenames_matching: detection.ignore_filenames_matching.iter().filter_map(|pattern| Regex::new(pattern).ok()).collect(),
        }
    }

    /// Whether hardcoded text in this file is not reported. `path` is the file's path relative to
    /// the project (or as given), and `content` its text.
    pub fn ignores(&self, path: &Path, content: &str) -> bool {
        let text = slash_path(path);
        let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
        self.paths_containing.iter().any(|part| text.contains(part.as_str()))
            || self.filenames_matching.iter().any(|pattern| pattern.is_match(name.as_ref()).unwrap_or(false))
            || self.files_containing.iter().any(|part| content.contains(part.as_str()))
    }

    /// Whether the filter leaves no file out.
    pub fn is_empty(&self) -> bool {
        self.files_containing.is_empty() && self.paths_containing.is_empty() && self.filenames_matching.is_empty()
    }
}

/// `path` with `/` separators.
pub(crate) fn slash_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' { text.into_owned() } else { text.replace(std::path::MAIN_SEPARATOR, "/") }
}

/// Glob patterns, compiled.
struct Patterns {
    /// The patterns, without a leading `./`.
    patterns: Vec<String>,
    /// All of them.
    set: GlobSet,
    /// Each one, for the check of `.` segments.
    each: Vec<GlobSet>,
}

impl Patterns {
    fn new(patterns: &[String]) -> Self {
        let patterns: Vec<String> = patterns
            .iter()
            .map(|pattern| pattern.trim_start_matches("./").to_owned())
            .filter(|pattern| !pattern.is_empty() && glob(pattern).is_some())
            .collect();
        let set = glob_set(patterns.iter().map(String::as_str));
        let each = patterns.iter().map(|pattern| glob_set(std::iter::once(pattern.as_str()))).collect();
        Self { patterns, set, each }
    }

    /// Whether an include pattern finds `path`, `.` segments included.
    fn matches(&self, path: &str) -> bool {
        if !self.set.is_match(path) {
            return false;
        }
        let hidden: Vec<&str> = path.split('/').filter(|segment| segment.starts_with('.')).collect();
        if hidden.is_empty() {
            return true;
        }
        self.patterns
            .iter()
            .zip(&self.each)
            .any(|(pattern, set)| set.is_match(path) && hidden.iter().all(|segment| names_dot_segment(pattern, segment)))
    }
}

/// Whether `pattern` names the `.` segment `segment` explicitly, as `**` and `*` do not.
fn names_dot_segment(pattern: &str, segment: &str) -> bool {
    pattern
        .split('/')
        .filter(|part| part.starts_with('.'))
        .any(|part| glob(part).is_some_and(|glob| glob.compile_matcher().is_match(segment)))
}

fn glob(pattern: &str) -> Option<Glob> {
    GlobBuilder::new(pattern).literal_separator(true).build().ok()
}

fn glob_set<'p>(patterns: impl Iterator<Item = &'p str>) -> GlobSet {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        if let Some(glob) = glob(pattern) {
            builder.add(glob);
        }
    }
    builder.build().unwrap_or_else(|_| GlobSet::empty())
}

/// The directories to walk: the literal leading segments of each pattern, without those inside
/// another one.
fn walk_bases(patterns: &[String]) -> Vec<String> {
    let mut bases: Vec<String> = patterns
        .iter()
        .map(|pattern| {
            let segments: Vec<&str> = pattern.split('/').collect();
            // The last segment is the file name, never a directory to walk.
            let literal = segments[..segments.len().saturating_sub(1)]
                .iter()
                .take_while(|segment| !segment.contains(['*', '?', '[', '{', '!']) && **segment != "..")
                .copied()
                .collect::<Vec<_>>();
            literal.join("/")
        })
        .collect();
    bases.sort();
    bases.dedup();
    let mut kept: Vec<String> = Vec::new();
    for base in bases {
        if !kept.iter().any(|parent| parent.is_empty() || base == *parent || base.starts_with(&format!("{parent}/"))) {
            kept.push(base);
        }
    }
    kept
}

/// `path` relative to `root`, with `/` separators, or `None` when it is not inside.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rest
        .components()
        .map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_bases_keep_the_outermost_literal_directories() {
        let patterns = ["src/**/*.ts", "src/app/*.tsx", "app/**/*.{ts,tsx}", "*.ts"].map(String::from);
        assert_eq!(walk_bases(&patterns[..3]), vec!["app".to_owned(), "src".to_owned()]);
        assert_eq!(walk_bases(&patterns), vec![String::new()]);
    }

    #[test]
    fn dot_segments_must_be_named() {
        let patterns = Patterns::new(&["**/*.ts".to_owned(), ".storybook/*.ts".to_owned()]);
        assert!(patterns.matches("src/a.ts"));
        assert!(patterns.matches(".storybook/main.ts"));
        assert!(!patterns.matches(".next/types/a.ts"));
        assert!(!patterns.matches("src/.hidden.ts"));
    }

    #[test]
    fn detection_filter() {
        let filter = DetectionFilter::new(&Detection {
            ignore_files_containing: vec!["@generated".into()],
            ignore_paths_containing: vec!["__mocks__".into()],
            ignore_filenames_matching: vec![r"\.stories\.".into(), "(".into()],
        });
        assert!(filter.ignores(Path::new("src/__mocks__/a.ts"), ""));
        assert!(filter.ignores(Path::new("src/Button.stories.tsx"), ""));
        assert!(filter.ignores(Path::new("src/api.ts"), "// @generated by a tool"));
        assert!(!filter.ignores(Path::new("src/api.ts"), "export {}"));
        assert!(DetectionFilter::new(&Detection::default()).is_empty());
    }
}
