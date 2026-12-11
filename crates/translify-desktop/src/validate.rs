//! Checking `.translify/config.yml` as it is typed: its problems, each on its line.

use std::path::Path;

use translify_config::Error;

/// A problem of the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The line, from 0, when known.
    pub line: Option<usize>,
    /// What is wrong.
    pub message: String,
}

/// The problems of a configuration's text: none when Translify accepts it.
pub fn check(text: &str) -> Vec<Problem> {
    match translify_config::parse(text, Path::new(translify_config::FILE)) {
        Ok(_) => Vec::new(),
        Err(Error::Syntax { location, message, .. }) => {
            vec![Problem { line: location.0.map(|(line, _)| line.saturating_sub(1)), message }]
        }
        Err(Error::Invalid { problems, .. }) => {
            problems.iter().map(|problem| Problem { line: locate(text, &problem.path), message: problem.to_string() }).collect()
        }
        Err(error @ Error::Read { .. }) => vec![Problem { line: None, message: error.to_string() }],
    }
}

/// The line (from 0) of a setting given by its dotted path, such as `ai.batch_size` or
/// `translations.split.groups[1].match`: the deepest part of the path found in the YAML
/// blocks, or `None` when even its first part is not written (the default is used).
pub fn locate(text: &str, path: &str) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let indent_of = |line: &str| line.len() - line.trim_start().len();
    let mut found: Option<usize> = None;
    // The block searched: the lines after `start` indented more than `parent`.
    let mut parent: Option<usize> = None;
    let mut start = 0;
    // The first line of a list item, which may hold the item's first key after its `- `.
    let mut item: Option<usize> = None;
    for part in path.split('.') {
        let (name, index) = match part.split_once('[') {
            Some((name, rest)) => (name, rest.trim_end_matches(']').parse::<usize>().ok()),
            None => (part, None),
        };
        let names = |line: &str| {
            let content = line.trim_start();
            let content = content.strip_prefix("- ").unwrap_or(content);
            content.strip_prefix(name).is_some_and(|rest| rest.trim_start().starts_with(':'))
        };
        let mut matched = item.filter(|line| names(lines[*line])).map(|line| (line, indent_of(lines[line]) + 2));
        if matched.is_none() {
            for (number, line) in lines.iter().enumerate().skip(start) {
                let content = line.trim_start();
                if content.is_empty() || content.starts_with('#') {
                    continue;
                }
                if parent.is_some_and(|parent| indent_of(line) <= parent) {
                    break;
                }
                if names(line) {
                    matched = Some((number, indent_of(line)));
                    break;
                }
            }
        }
        let Some((number, indent)) = matched else { break };
        found = Some(number);
        parent = Some(indent);
        start = number + 1;
        item = None;
        if let Some(index) = index {
            let dash = lines
                .iter()
                .enumerate()
                .skip(start)
                .take_while(|(_, line)| {
                    let content = line.trim_start();
                    content.is_empty() || content.starts_with('#') || indent_of(line) > indent
                })
                .filter(|(_, line)| line.trim_start().starts_with("- "))
                .nth(index);
            let Some((number, line)) = dash else { break };
            found = Some(number);
            parent = Some(indent_of(line));
            start = number + 1;
            item = Some(number);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_settings_by_path() {
        let text = "# Translify\ntranslations:\n  default_language: en\n  split:\n    groups:\n      - name: a\n      - name: b\n        match: ['(']\nai:\n  model: m\n  batch_size: 0\n";
        assert_eq!(locate(text, "ai.batch_size"), Some(10));
        assert_eq!(locate(text, "translations.default_language"), Some(2));
        assert_eq!(locate(text, "translations.split.groups[1]"), Some(6));
        assert_eq!(locate(text, "translations.split.groups[1].match"), Some(7));
        assert_eq!(locate(text, "translations.split.groups[0].name"), Some(5));
        assert_eq!(locate(text, "ai.temperature"), Some(8));
        assert_eq!(locate(text, "routing.locales"), None);
    }

    #[test]
    fn reports_problems_on_their_lines() {
        assert!(check("translations:\n  default_language: en\n").is_empty());
        assert!(check("").is_empty());
        let syntax = check("translations:\n  default_lang: fr\n");
        assert_eq!(syntax.len(), 1);
        assert_eq!(syntax[0].line, Some(1));
        let invalid = check("ai:\n  temperature: 3\n  batch_size: 0\n");
        assert_eq!(invalid.iter().map(|problem| problem.line).collect::<Vec<_>>(), [Some(1), Some(2)]);
        assert!(invalid[1].message.starts_with("ai.batch_size: must be between 1 and 500"));
    }
}
