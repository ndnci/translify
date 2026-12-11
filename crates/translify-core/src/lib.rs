//! Translify's engine: finding source files and catalogs, extracting the keys used in the code
//! and the text left hardcoded, checking catalogs against the code and against each other, and
//! the fixes that write catalogs.

use std::path::PathBuf;

use serde::Serialize;

pub mod catalog;
pub mod detect;
pub mod extract;
pub mod optimize;
pub mod rewrite;
pub mod scan;
pub mod split;
pub mod sync;

/// Something found in a source file: a translation key, or text left hardcoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// The key (`home.title`), or the hardcoded text itself.
    pub key: String,
    /// The source file.
    pub file: PathBuf,
    /// 1-based line.
    pub line: u32,
    /// 0-based column, in UTF-16 code units as in Translify 1 reports.
    pub column: u32,
    /// What was found.
    #[serde(rename = "type")]
    pub kind: EntryKind,
    /// The translation function called, such as `t` or `i18n.t`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_expression: Option<String>,
    /// 0-based byte offset where the node starts in the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<u32>,
    /// 0-based byte offset where the node ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<u32>,
    /// For hardcoded text: what kind of node holds it, for `hardcoded-fix`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hardcoded_kind: Option<HardcodedKind>,
}

/// What an [`Entry`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntryKind {
    /// A key passed to a translation function.
    TranslationCall,
    /// Text shown to users and not translated.
    HardcodedText,
}

/// The node that holds hardcoded text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HardcodedKind {
    /// Text between JSX tags.
    JsxText,
    /// A JSX attribute's string value.
    JsxAttribute,
    /// A string literal elsewhere.
    StringLiteral,
}
