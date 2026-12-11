//! Edits of a catalog's text that keep its formatting: untouched members stay byte for byte,
//! new members follow the indentation and line endings already in use.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value};

use super::raw::{self, Kind, Member, Node, SyntaxError};

/// How a catalog file is formatted: what new members and new files look like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    /// One level of indentation: spaces or a tab.
    pub indent: String,
    /// The line ending: `\n` or `\r\n`.
    pub eol: String,
    /// Whether the file ends with a line ending.
    pub final_newline: bool,
}

impl Default for Style {
    /// Two spaces, `\n` and a final newline: what Translify 1 writes.
    fn default() -> Self {
        Self { indent: "  ".into(), eol: "\n".into(), final_newline: true }
    }
}

impl Style {
    /// The style of an existing file. The indentation is that of the first indented line, as
    /// Translify 1 detects it; a file without one gets two spaces.
    pub fn detect(text: &str) -> Self {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut indent = String::from("  ");
        for (index, _) in text.match_indices('\n') {
            let rest = &text[index + 1..];
            let run = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            let next = rest[run..].chars().next();
            if run > 0 && next.is_some_and(|character| !character.is_whitespace()) {
                indent = if rest.starts_with('\t') { "\t".into() } else { rest[..run].to_owned() };
                break;
            }
        }
        Self { indent, eol: eol.into(), final_newline: text.is_empty() || text.ends_with('\n') }
    }
}

/// The outcome of [`add_keys`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// The new text.
    pub text: String,
    /// The keys added, in order.
    pub added: Vec<String>,
    /// Keys that could not be added without overwriting something: the key holds an object,
    /// or one of its parents holds a value that is not an object.
    pub conflicts: Vec<String>,
}

/// Adds dot keys to a catalog's text. Each new key goes at the end of its deepest existing
/// parent object, as Translify 1 puts it; missing parents are created there too. Keys already
/// present are left as they are.
pub fn add_keys(text: &str, style: &Style, additions: &[(String, String)]) -> Result<Added, SyntaxError> {
    let root = raw::parse(text)?;
    let Kind::Object(members) = &root.kind else { return Err(not_an_object(&root)) };
    let mut edit = ObjectEdit::default();
    let mut added = Vec::new();
    let mut conflicts = Vec::new();
    for (key, value) in additions {
        match locate(members, key) {
            Located::Exists => {}
            Located::Conflict => conflicts.push(key.clone()),
            Located::Missing { path, rest } => {
                let segments: Vec<&str> = rest.split('.').collect();
                match insert_new(&mut edit.at(&path).append, &segments, value) {
                    Inserted::Yes => added.push(key.clone()),
                    Inserted::AlreadyThere => {}
                    Inserted::Conflict => conflicts.push(key.clone()),
                }
            }
        }
    }
    let text = if added.is_empty() { text.to_owned() } else { render_root(text, &root, &edit, style, false) };
    Ok(Added { text, added, conflicts })
}

/// Sets dot keys to string values. A key that holds a value other than an object gets the new
/// value in place, at every declaration; the other keys are added as [`add_keys`] adds them.
/// In the outcome, `added` lists every key set, replaced or new, in order.
pub fn set_values(text: &str, style: &Style, values: &[(String, String)]) -> Result<Added, SyntaxError> {
    let root = raw::parse(text)?;
    let Kind::Object(members) = &root.kind else { return Err(not_an_object(&root)) };
    // Value spans by start offset: a key set twice keeps its last value.
    let mut spans: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    let mut set = Vec::new();
    let mut missing = Vec::new();
    for (key, value) in values {
        let mut paths = Vec::new();
        resolve_all(members, key, &mut Vec::new(), &mut paths);
        let nodes: Vec<&Node> = paths.iter().filter_map(|path| node_at(members, path)).collect();
        if nodes.is_empty() {
            missing.push((key.clone(), value.clone()));
            continue;
        }
        for node in nodes {
            spans.insert(node.start, (node.end, quote(value)));
        }
        set.push(key.clone());
    }
    let mut out = text.to_owned();
    for (start, (end, value)) in spans.into_iter().rev() {
        out.replace_range(start..end, &value);
    }
    let added = add_keys(&out, style, &missing)?;
    set.extend(added.added);
    Ok(Added { text: added.text, added: set, conflicts: added.conflicts })
}

/// The value of the member at a path of member indices.
fn node_at<'a>(members: &'a [Member], path: &[usize]) -> Option<&'a Node> {
    let (first, rest) = path.split_first()?;
    let node = &members.get(*first)?.value;
    match (&node.kind, rest.is_empty()) {
        (_, true) => Some(node),
        (Kind::Object(children), false) => node_at(children, rest),
        _ => None,
    }
}

/// Removes dot keys from a catalog's text, every declaration of each, and the parent objects
/// that become empty. Keys that are not there are ignored.
pub fn remove_keys(text: &str, keys: &[String]) -> Result<String, SyntaxError> {
    let root = raw::parse(text)?;
    let Kind::Object(members) = &root.kind else { return Err(not_an_object(&root)) };
    let mut edit = ObjectEdit::default();
    let mut changed = false;
    for key in keys {
        let mut paths = Vec::new();
        resolve_all(members, key, &mut Vec::new(), &mut paths);
        for path in paths {
            if let Some((last, parents)) = path.split_last() {
                edit.at(parents).remove.insert(*last);
                changed = true;
            }
        }
    }
    Ok(if changed { render_root(text, &root, &edit, &Style::detect(text), true) } else { text.to_owned() })
}

/// Removes every declaration of a key but the last one in each object: the one a JSON parser
/// keeps.
pub fn remove_duplicate_keys(text: &str) -> Result<String, SyntaxError> {
    let root = raw::parse(text)?;
    let Kind::Object(members) = &root.kind else { return Err(not_an_object(&root)) };
    match duplicates_edit(members) {
        Some(edit) => Ok(render_root(text, &root, &edit, &Style::detect(text), false)),
        None => Ok(text.to_owned()),
    }
}

/// Sorts the keys of every object, at every level, in the order of JavaScript's default sort
/// (UTF-16 code units). Each member keeps its own text; the separators keep their places.
/// Duplicate keys keep only their last declaration.
pub fn sort_keys(text: &str) -> Result<String, SyntaxError> {
    let root = raw::parse(text)?;
    if !matches!(root.kind, Kind::Object(_)) {
        return Err(not_an_object(&root));
    }
    let sorted = render_sorted(text, &root);
    Ok(format!("{}{sorted}{}", &text[..root.start], &text[root.end..]))
}

/// Replaces every value that is not an object with `""`, keeping the structure and formatting.
pub fn blank_values(text: &str) -> Result<String, SyntaxError> {
    let root = raw::parse(text)?;
    if !matches!(root.kind, Kind::Object(_)) {
        return Err(not_an_object(&root));
    }
    let mut spans = Vec::new();
    leaf_spans(&root, &mut spans);
    let mut out = text.to_owned();
    for (start, end) in spans.into_iter().rev() {
        out.replace_range(start..end, "\"\"");
    }
    Ok(out)
}

/// Serializes a whole catalog in a style, as a new file.
pub fn render(data: &Map<String, Value>, style: &Style) -> String {
    let mut out = String::new();
    write_object(&mut out, data, "", true, style);
    if style.final_newline {
        out.push_str(&style.eol);
    }
    out
}

/// Quotes a string as `JSON.stringify` does: no escaping of non-ASCII characters or `/`.
pub fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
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

/// Orders strings as JavaScript's default sort does: by UTF-16 code units.
pub fn utf16_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// A key declared more than once in one object, with the byte offsets of its declarations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Declarations {
    /// The dot path of the key; array indices are path segments.
    pub path: String,
    /// Byte offsets of the opening quote of each declaration.
    pub offsets: Vec<usize>,
}

/// Finds keys declared more than once, grouped by dot path as Translify 1 groups them: two
/// objects declared under the same key also repeat each of their common children.
pub(crate) fn duplicate_declarations(text: &str) -> Result<Vec<Declarations>, SyntaxError> {
    let root = raw::parse(text)?;
    let mut by_path: indexmap::IndexMap<String, Vec<usize>> = indexmap::IndexMap::new();
    collect_declarations(&root, &mut Vec::new(), &mut by_path);
    Ok(by_path.into_iter().filter(|(_, offsets)| offsets.len() > 1).map(|(path, offsets)| Declarations { path, offsets }).collect())
}

fn collect_declarations(node: &Node, path: &mut Vec<String>, by_path: &mut indexmap::IndexMap<String, Vec<usize>>) {
    match &node.kind {
        Kind::Object(members) => {
            for member in members {
                path.push(member.key.clone());
                by_path.entry(path.join(".")).or_default().push(member.key_start);
                collect_declarations(&member.value, path, by_path);
                path.pop();
            }
        }
        Kind::Array(elements) => {
            for (index, element) in elements.iter().enumerate() {
                path.push(index.to_string());
                collect_declarations(element, path, by_path);
                path.pop();
            }
        }
        Kind::Scalar => {}
    }
}

fn not_an_object(root: &Node) -> SyntaxError {
    SyntaxError { offset: root.start, message: "the root value is not an object".into() }
}

/// Edits of one object, by member index.
#[derive(Debug, Default)]
struct ObjectEdit {
    remove: BTreeSet<usize>,
    nested: BTreeMap<usize, ObjectEdit>,
    append: Map<String, Value>,
}

impl ObjectEdit {
    fn at(&mut self, path: &[usize]) -> &mut Self {
        let mut current = self;
        for index in path {
            current = current.nested.entry(*index).or_default();
        }
        current
    }
}

enum Located {
    Exists,
    Conflict,
    Missing { path: Vec<usize>, rest: String },
}

/// Where a dot key is, or would go. A member whose key is a dotted prefix of the key (`"a.b"`
/// for `a.b.c`) counts as a parent, as flattening reads it; the last declaration wins.
fn locate(members: &[Member], key: &str) -> Located {
    for (index, member) in members.iter().enumerate().rev() {
        if member.key == key {
            return if matches!(member.value.kind, Kind::Object(_)) { Located::Conflict } else { Located::Exists };
        }
        if let Some(rest) = key.strip_prefix(member.key.as_str()).and_then(|rest| rest.strip_prefix('.')) {
            let Kind::Object(children) = &member.value.kind else { return Located::Conflict };
            return match locate(children, rest) {
                Located::Missing { mut path, rest } => {
                    path.insert(0, index);
                    Located::Missing { path, rest }
                }
                other => other,
            };
        }
    }
    Located::Missing { path: Vec::new(), rest: key.to_owned() }
}

/// Every member path declaring a leaf at a dot key.
fn resolve_all(members: &[Member], key: &str, prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    for (index, member) in members.iter().enumerate() {
        let is_object = matches!(member.value.kind, Kind::Object(_));
        if member.key == key && !is_object {
            let mut path = prefix.clone();
            path.push(index);
            out.push(path);
        } else if let (Some(rest), Kind::Object(children)) =
            (key.strip_prefix(member.key.as_str()).and_then(|rest| rest.strip_prefix('.')), &member.value.kind)
        {
            prefix.push(index);
            resolve_all(children, rest, prefix, out);
            prefix.pop();
        }
    }
}

enum Inserted {
    Yes,
    AlreadyThere,
    Conflict,
}

fn insert_new(map: &mut Map<String, Value>, segments: &[&str], value: &str) -> Inserted {
    let Some((last, parents)) = segments.split_last() else { return Inserted::Conflict };
    let mut current = map;
    for segment in parents {
        current = match current.entry((*segment).to_owned()).or_insert_with(|| Value::Object(Map::new())) {
            Value::Object(child) => child,
            _ => return Inserted::Conflict,
        };
    }
    match current.get(*last) {
        Some(Value::Object(_)) => Inserted::Conflict,
        Some(_) => Inserted::AlreadyThere,
        None => {
            current.insert((*last).to_owned(), Value::String(value.to_owned()));
            Inserted::Yes
        }
    }
}

fn duplicates_edit(members: &[Member]) -> Option<ObjectEdit> {
    let mut last: HashMap<&str, usize> = HashMap::new();
    for (index, member) in members.iter().enumerate() {
        last.insert(member.key.as_str(), index);
    }
    let mut edit = ObjectEdit::default();
    for (index, member) in members.iter().enumerate() {
        if last.get(member.key.as_str()) != Some(&index) {
            edit.remove.insert(index);
        } else if let Kind::Object(children) = &member.value.kind
            && let Some(child) = duplicates_edit(children)
        {
            edit.nested.insert(index, child);
        }
    }
    (!edit.remove.is_empty() || !edit.nested.is_empty()).then_some(edit)
}

struct Context<'a> {
    text: &'a str,
    style: &'a Style,
    prune: bool,
}

/// A rendered object, or nothing when pruning removed its last member.
enum Rendered {
    Text(String),
    Pruned,
}

fn render_root(text: &str, root: &Node, edit: &ObjectEdit, style: &Style, prune: bool) -> String {
    let Kind::Object(members) = &root.kind else { return text.to_owned() };
    let context = Context { text, style, prune };
    let body = match render_object(&context, root, members, edit) {
        Rendered::Text(body) => body,
        Rendered::Pruned => "{}".to_owned(),
    };
    format!("{}{body}{}", &text[..root.start], &text[root.end..])
}

fn render_object(context: &Context<'_>, node: &Node, members: &[Member], edit: &ObjectEdit) -> Rendered {
    let text = context.text;
    let mut parts: Vec<(Option<usize>, String)> = Vec::new();
    for (index, member) in members.iter().enumerate() {
        if edit.remove.contains(&index) {
            continue;
        }
        if let (Some(child_edit), Kind::Object(children)) = (edit.nested.get(&index), &member.value.kind) {
            match render_object(context, &member.value, children, child_edit) {
                Rendered::Text(value) => parts.push((Some(index), format!("{}{value}", &text[member.key_start..member.value.start]))),
                Rendered::Pruned => {}
            }
            continue;
        }
        parts.push((Some(index), text[member.key_start..member.value.end].to_owned()));
    }

    if parts.is_empty() && edit.append.is_empty() {
        return if members.is_empty() {
            Rendered::Text(text[node.start..node.end].to_owned())
        } else if context.prune {
            Rendered::Pruned
        } else {
            Rendered::Text("{}".to_owned())
        };
    }

    let eol = context.style.eol.as_str();
    let (leader, trailer, child_indent, multiline) = match (members.first(), members.last()) {
        (Some(first), Some(last)) => {
            let leader = text[node.start + 1..first.key_start].to_owned();
            let trailer = text[last.value.end..node.end - 1].to_owned();
            let multiline = leader.contains('\n');
            let child_indent = if multiline { leader.rsplit('\n').next().unwrap_or_default().to_owned() } else { String::new() };
            (leader, trailer, child_indent, multiline)
        }
        _ => {
            let indent = line_indent(text, node.start);
            let child_indent = format!("{indent}{}", context.style.indent);
            (format!("{eol}{child_indent}"), format!("{eol}{indent}"), child_indent, true)
        }
    };
    let colon = members.first().map_or(": ", |first| &text[first.key_end..first.value.start]);
    let default_separator = if members.len() >= 2 {
        text[members[0].value.end..members[1].key_start].to_owned()
    } else if multiline {
        format!(",{eol}{child_indent}")
    } else if colon.contains(' ') {
        ", ".to_owned()
    } else {
        ",".to_owned()
    };

    for (key, value) in &edit.append {
        let mut part = format!("{}{colon}", quote(key));
        write_value(&mut part, value, &child_indent, multiline, context.style);
        parts.push((None, part));
    }

    let mut out = String::from("{");
    out.push_str(&leader);
    for (position, (_, part)) in parts.iter().enumerate() {
        if position > 0 {
            let separator = match parts[position - 1].0 {
                Some(index) if index + 1 < members.len() => &text[members[index].value.end..members[index + 1].key_start],
                _ => default_separator.as_str(),
            };
            out.push_str(separator);
        }
        out.push_str(part);
    }
    out.push_str(&trailer);
    out.push('}');
    Rendered::Text(out)
}

/// The spaces and tabs that start the line holding `offset`.
fn line_indent(text: &str, offset: usize) -> &str {
    let line_start = text[..offset].rfind(['\n', '\r']).map_or(0, |index| index + 1);
    let line = &text[line_start..];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

fn write_value(out: &mut String, value: &Value, indent: &str, multiline: bool, style: &Style) {
    match value {
        Value::Object(map) => write_object(out, map, indent, multiline, style),
        Value::Array(elements) if elements.is_empty() => out.push_str("[]"),
        Value::Array(elements) => {
            let inner = format!("{indent}{}", style.indent);
            out.push('[');
            for (position, element) in elements.iter().enumerate() {
                out.push_str(if position > 0 { "," } else { "" });
                if multiline {
                    out.push_str(&style.eol);
                    out.push_str(&inner);
                } else if position > 0 {
                    out.push(' ');
                }
                write_value(out, element, &inner, multiline, style);
            }
            if multiline {
                out.push_str(&style.eol);
                out.push_str(indent);
            }
            out.push(']');
        }
        Value::String(string) => out.push_str(&quote(string)),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Null => out.push_str("null"),
    }
}

fn write_object(out: &mut String, map: &Map<String, Value>, indent: &str, multiline: bool, style: &Style) {
    if map.is_empty() {
        out.push_str("{}");
        return;
    }
    let inner = format!("{indent}{}", style.indent);
    out.push('{');
    for (position, (key, value)) in map.iter().enumerate() {
        out.push_str(if position > 0 { "," } else { "" });
        if multiline {
            out.push_str(&style.eol);
            out.push_str(&inner);
        } else if position > 0 {
            out.push(' ');
        }
        out.push_str(&quote(key));
        out.push_str(": ");
        write_value(out, value, &inner, multiline, style);
    }
    if multiline {
        out.push_str(&style.eol);
        out.push_str(indent);
    }
    out.push('}');
}

fn render_sorted(text: &str, node: &Node) -> String {
    let Kind::Object(members) = &node.kind else { return text[node.start..node.end].to_owned() };
    let (Some(first), Some(last)) = (members.first(), members.last()) else { return text[node.start..node.end].to_owned() };
    let mut last_index: HashMap<&str, usize> = HashMap::new();
    for (index, member) in members.iter().enumerate() {
        last_index.insert(member.key.as_str(), index);
    }
    let mut kept: Vec<usize> = (0..members.len()).filter(|index| last_index.get(members[*index].key.as_str()) == Some(index)).collect();
    kept.sort_by(|a, b| utf16_cmp(&members[*a].key, &members[*b].key));
    let separators: Vec<&str> = members.windows(2).map(|pair| &text[pair[0].value.end..pair[1].key_start]).collect();

    let mut out = String::from("{");
    out.push_str(&text[node.start + 1..first.key_start]);
    for (position, index) in kept.iter().enumerate() {
        if position > 0 {
            out.push_str(separators.get(position - 1).copied().unwrap_or(","));
        }
        let member = &members[*index];
        out.push_str(&text[member.key_start..member.value.start]);
        out.push_str(&render_sorted(text, &member.value));
    }
    out.push_str(&text[last.value.end..node.end - 1]);
    out.push('}');
    out
}

fn leaf_spans(node: &Node, spans: &mut Vec<(usize, usize)>) {
    match &node.kind {
        Kind::Object(members) => {
            for member in members {
                leaf_spans(&member.value, spans);
            }
        }
        _ => spans.push((node.start, node.end)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn additions(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn detects_styles() {
        assert_eq!(Style::detect("{\n    \"a\": 1\n}\n").indent, "    ");
        assert_eq!(Style::detect("{\n\t\"a\": 1\n}").indent, "\t");
        assert!(!Style::detect("{\n\t\"a\": 1\n}").final_newline);
        assert_eq!(Style::detect("{\r\n  \"a\": 1\r\n}\r\n").eol, "\r\n");
        assert_eq!(Style::detect("{\"a\": 1}"), Style { final_newline: false, ..Style::default() });
    }

    #[test]
    fn quotes_like_json_stringify() {
        assert_eq!(quote("a\"b\\c/d\u{e9}\u{2028}\n\u{1}"), "\"a\\\"b\\\\c/d\u{e9}\u{2028}\\n\\u0001\"");
    }

    #[test]
    fn appends_after_the_last_member_with_the_same_indentation() {
        let text = "{\n  \"a\": {\n    \"x\": \"1\"\n  },\n  \"b\": \"2\"\n}\n";
        let added = add_keys(text, &Style::detect(text), &additions(&[("a.y", "3"), ("c.d.e", "4")])).unwrap();
        assert_eq!(
            added.text,
            "{\n  \"a\": {\n    \"x\": \"1\",\n    \"y\": \"3\"\n  },\n  \"b\": \"2\",\n  \"c\": {\n    \"d\": {\n      \"e\": \"4\"\n    }\n  }\n}\n"
        );
        assert_eq!(added.added, ["a.y", "c.d.e"]);
    }

    #[test]
    fn fills_empty_objects_and_inline_objects() {
        let text = "{\n  \"a\": {},\n  \"b\": {\"x\": \"1\"}\n}";
        let added = add_keys(text, &Style::detect(text), &additions(&[("a.k", "v"), ("b.y", "2")])).unwrap();
        assert_eq!(added.text, "{\n  \"a\": {\n    \"k\": \"v\"\n  },\n  \"b\": {\"x\": \"1\", \"y\": \"2\"}\n}");
    }

    #[test]
    fn reports_conflicts_and_skips_existing_keys() {
        let text = "{\"a\": {\"b\": \"x\"}, \"s\": \"y\"}";
        let added = add_keys(text, &Style::default(), &additions(&[("a", ""), ("s.t", ""), ("a.b", "z"), ("n", ""), ("n.m", "")])).unwrap();
        assert_eq!(added.conflicts, ["a", "s.t", "n.m"]);
        assert_eq!(added.added, ["n"]);
        assert_eq!(added.text, "{\"a\": {\"b\": \"x\"}, \"s\": \"y\", \"n\": \"\"}");
    }

    #[test]
    fn treats_dotted_member_names_as_parents() {
        let text = "{\n  \"a.b\": {\n    \"c\": \"1\"\n  }\n}\n";
        let added = add_keys(text, &Style::detect(text), &additions(&[("a.b.d", "2")])).unwrap();
        assert_eq!(added.text, "{\n  \"a.b\": {\n    \"c\": \"1\",\n    \"d\": \"2\"\n  }\n}\n");
        assert_eq!(remove_keys(&added.text, &["a.b.c".into()]).unwrap(), "{\n  \"a.b\": {\n    \"d\": \"2\"\n  }\n}\n");
    }

    #[test]
    fn removes_keys_and_prunes_emptied_parents() {
        let text = "{\n  \"a\": \"1\",\n  \"b\": {\n    \"c\": \"2\"\n  },\n  \"d\": \"3\",\n  \"e\": {}\n}\n";
        assert_eq!(remove_keys(text, &["a".into()]).unwrap(), "{\n  \"b\": {\n    \"c\": \"2\"\n  },\n  \"d\": \"3\",\n  \"e\": {}\n}\n");
        assert_eq!(remove_keys(text, &["b.c".into(), "d".into()]).unwrap(), "{\n  \"a\": \"1\",\n  \"e\": {}\n}\n");
        assert_eq!(remove_keys(text, &["a".into(), "b.c".into(), "d".into()]).unwrap(), "{\n  \"e\": {}\n}\n");
        assert_eq!(remove_keys("{\"a\": {\"b\": \"1\"}}", &["a.b".into()]).unwrap(), "{}");
        assert_eq!(remove_keys(text, &["nope".into(), "b".into()]).unwrap(), text);
    }

    #[test]
    fn sets_values_in_place_and_adds_the_others() {
        let text = "{\n    \"a\": {\"b\": \"x\", \"n\": 1},\n    \"c\": \"\",\n    \"c\": \"old\"\n}\n";
        let set =
            set_values(text, &Style::detect(text), &additions(&[("a.b", "y \"q\""), ("c", "z"), ("a.n", "2"), ("d.e", "new")])).unwrap();
        assert_eq!(
            set.text,
            "{\n    \"a\": {\"b\": \"y \\\"q\\\"\", \"n\": \"2\"},\n    \"c\": \"z\",\n    \"c\": \"z\",\n    \"d\": {\n        \"e\": \"new\"\n    }\n}\n"
        );
        assert_eq!(set.added, ["a.b", "c", "a.n", "d.e"]);
        let conflicts = set_values("{\"a\": {\"b\": \"x\"}}", &Style::default(), &additions(&[("a", "v"), ("a.b.c", "v")])).unwrap();
        assert_eq!(conflicts.conflicts, ["a", "a.b.c"]);
        assert_eq!(conflicts.text, "{\"a\": {\"b\": \"x\"}}");
        assert!(conflicts.added.is_empty());
    }

    #[test]
    fn removes_every_declaration_of_a_key() {
        let text = "{\n  \"a\": \"1\",\n  \"a\": \"2\",\n  \"b\": \"3\"\n}";
        assert_eq!(remove_keys(text, &["a".into()]).unwrap(), "{\n  \"b\": \"3\"\n}");
    }

    #[test]
    fn keeps_the_last_declaration_of_duplicate_keys() {
        let text = "{\n  \"h\": {\n    \"t\": \"1\",\n    \"t\": \"2\"\n  },\n  \"x\": \"y\",\n  \"x\": \"z\"\n}\n";
        assert_eq!(remove_duplicate_keys(text).unwrap(), "{\n  \"h\": {\n    \"t\": \"2\"\n  },\n  \"x\": \"z\"\n}\n");
        assert_eq!(remove_duplicate_keys("{\"a\": 1}").unwrap(), "{\"a\": 1}");
    }

    #[test]
    fn sorts_keeping_member_text() {
        let text = "{\n\t\"b\": {\"z\": 1, \"a\": [3, 1]},\n\n\t\"a\": \"x\",\n\t\"B\": 1.50\n}";
        assert_eq!(sort_keys(text).unwrap(), "{\n\t\"B\": 1.50,\n\n\t\"a\": \"x\",\n\t\"b\": {\"a\": [3, 1], \"z\": 1}\n}");
    }

    #[test]
    fn blanks_values() {
        assert_eq!(
            blank_values("{\n  \"a\": \"x\",\n  \"b\": {\"c\": 1, \"d\": [1]}\n}").unwrap(),
            "{\n  \"a\": \"\",\n  \"b\": {\"c\": \"\", \"d\": \"\"}\n}"
        );
    }

    #[test]
    fn renders_new_files() {
        let data = serde_json::json!({"a": {"b": "x"}, "c": "y"});
        let Value::Object(map) = data else { panic!("not an object") };
        assert_eq!(render(&map, &Style::default()), "{\n  \"a\": {\n    \"b\": \"x\"\n  },\n  \"c\": \"y\"\n}\n");
        let style = Style { indent: "\t".into(), eol: "\r\n".into(), final_newline: false };
        assert_eq!(render(&map, &style), "{\r\n\t\"a\": {\r\n\t\t\"b\": \"x\"\r\n\t},\r\n\t\"c\": \"y\"\r\n}");
        assert_eq!(render(&Map::new(), &Style::default()), "{}\n");
    }
}
