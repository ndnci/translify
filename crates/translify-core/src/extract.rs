//! Extraction: the translation keys used in source files, and the user-facing text left
//! hardcoded in them.
//!
//! A port of Translify 1's Babel-based extractor, with the same results on the same files:
//!
//! - A call to a configured translation function (`t`, or a member form such as `i18n.t`) whose
//!   first argument is a string, or a template literal without expressions, uses that key.
//! - A variable bound to a namespace function call with a static namespace
//!   (`const t = useTranslations("Home")`, `await getTranslations({ namespace: "Home" })`)
//!   prefixes the keys of the calls made through that variable, following scopes. Destructuring
//!   the result of a project's own wrapper hook (`const { t, tc } = useFeatureI18n("Panel")`)
//!   resolves the hook's definition, possibly in another file, to find each property's namespace.
//! - Hardcoded text is JSX text, a visible JSX attribute's string (`alt`, `aria-label`, `label`,
//!   `placeholder`, `title`, `value`) and any other string literal that is not technical (module
//!   sources, type literals, object keys, computed member names, other JSX attributes) nor a
//!   translation or namespace function argument, once its whitespace is collapsed, unless it is an
//!   ignored word, matches an ignored pattern, has no Latin letter, or looks like an identifier,
//!   a path or a URL.
//!
//! Lines are 1-based and columns 0-based in UTF-16 code units, as Babel counts them; `start` and
//! `end` are byte offsets in the file's text.

mod entities;
mod resolve;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use indexmap::IndexSet;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, Expression, ImportDeclaration, ImportDeclarationSpecifier, JSXAttribute, JSXAttributeName,
    JSXText, ModuleExportName, ObjectPropertyKind, PropertyKey, StringLiteral, VariableDeclarator,
};
use oxc_parser::{ParseOptions, Parser, ParserReturn};
use oxc_semantic::{AstNodes, NodeId, Scoping, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};
use rayon::prelude::*;
// Patterns from the configuration are JavaScript regular expressions: lookarounds included.
use fancy_regex::Regex;
use serde::Serialize;
use translify_config::Config;

use crate::scan::{self, DetectionFilter};
use crate::{Entry, EntryKind, HardcodedKind};

/// What was found in the source files of a project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Extraction {
    /// Each source file, in scan order.
    pub files: Vec<FileExtraction>,
}

impl Extraction {
    /// Every entry, file by file.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.files.iter().flat_map(|file| &file.entries)
    }

    /// The translation calls.
    pub fn translation_calls(&self) -> impl Iterator<Item = &Entry> {
        self.entries().filter(|entry| entry.kind == EntryKind::TranslationCall)
    }

    /// The hardcoded text.
    pub fn hardcoded(&self) -> impl Iterator<Item = &Entry> {
        self.entries().filter(|entry| entry.kind == EntryKind::HardcodedText)
    }

    /// The keys used in the code, each once, in the order they are first found.
    pub fn keys(&self) -> IndexSet<&str> {
        self.translation_calls().map(|entry| entry.key.as_str()).collect()
    }

    /// The files that could not be read or parsed, with their problems.
    pub fn errors(&self) -> impl Iterator<Item = (&Path, &str)> {
        self.files.iter().flat_map(|file| file.errors.iter().map(|error| (file.path.as_path(), error.as_str())))
    }
}

/// What was found in one source file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FileExtraction {
    /// The file.
    pub path: PathBuf,
    /// Its translation calls and hardcoded text, in the order of the code.
    pub entries: Vec<Entry>,
    /// Why the file could not be read, or its syntax errors (`line:column: message`). After a
    /// recoverable syntax error the rest of the file is still analyzed.
    pub errors: Vec<String>,
}

impl FileExtraction {
    /// The hardcoded text of this file.
    pub fn hardcoded(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|entry| entry.kind == EntryKind::HardcodedText)
    }
}

/// Extracts the keys and the hardcoded text of every source file of the project in `root`,
/// parsing the files in parallel.
pub fn extract(root: &Path, config: &Config) -> Extraction {
    let extractor = Extractor::new(root, config);
    extractor.extract_files(&scan::source_files(root, config))
}

/// Extracts the keys and the hardcoded text of one file's `text`. `path` chooses the syntax
/// (TypeScript for `.ts`, `.mts`, `.cts`, TSX for `.tsx`, JavaScript with JSX otherwise) and
/// locates the wrapper hooks it imports; `detection.*` filters apply to `path` as given.
pub fn extract_source(text: &str, path: &Path, config: &Config) -> FileExtraction {
    Extractor::new(Path::new(""), config).extract_source(text, path)
}

/// The extraction settings of a project, compiled once, with the wrapper hooks already resolved.
/// It can be shared between threads.
#[derive(Debug)]
pub struct Extractor {
    root: PathBuf,
    rules: Rules,
    detection: DetectionFilter,
    resolver: resolve::Resolver,
}

impl Extractor {
    /// The extractor of the project in `root` with this configuration.
    pub fn new(root: &Path, config: &Config) -> Self {
        let extraction = &config.extraction;
        Self {
            root: root.to_path_buf(),
            rules: Rules {
                translation: extraction.translation_functions.iter().map(|spec| FunctionSpec::parse(spec)).collect(),
                namespace: extraction.namespace_functions.iter().map(|spec| FunctionSpec::parse(spec)).collect(),
                ignored_words: extraction.ignored_words.iter().cloned().collect(),
                // Invalid patterns never match, as in Translify 1.
                ignored_patterns: extraction
                    .ignored_patterns
                    .iter()
                    .chain(&extraction.custom_regex_patterns)
                    .filter_map(|pattern| Regex::new(pattern).ok())
                    .collect(),
            },
            detection: DetectionFilter::new(&config.detection),
            resolver: resolve::Resolver::default(),
        }
    }

    /// Extracts each file, in parallel; the result keeps the order of `files`.
    pub fn extract_files(&self, files: &[PathBuf]) -> Extraction {
        Extraction { files: files.par_iter().map(|path| self.extract_file(path)).collect() }
    }

    /// Reads and extracts one file. Invalid UTF-8 is replaced, as Node.js does.
    pub fn extract_file(&self, path: &Path) -> FileExtraction {
        match std::fs::read(path) {
            Ok(bytes) => self.extract_source(&String::from_utf8_lossy(&bytes), path),
            Err(error) => {
                FileExtraction { path: path.to_path_buf(), entries: Vec::new(), errors: vec![format!("cannot read the file: {error}")] }
            }
        }
    }

    /// Extracts one file's `text`; see [`extract_source`].
    pub fn extract_source(&self, text: &str, path: &Path) -> FileExtraction {
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
        let detect_hardcoded = !self.detection.ignores(relative, text);
        let lines = LineIndex::new(text);
        let allocator = Allocator::default();
        let parsed = parse(&allocator, text, path);
        let errors = parsed
            .diagnostics
            .errors()
            .map(|error| match error.labels.first() {
                Some(label) => {
                    let (line, column) = lines.position(label.offset());
                    format!("{line}:{}: {error}", column + 1)
                }
                None => error.to_string(),
            })
            .collect();
        let mut extraction = FileExtraction { path: path.to_path_buf(), entries: Vec::new(), errors };
        if parsed.fatal_error {
            return extraction;
        }
        let program = parsed.program;
        let semantic = SemanticBuilder::new().with_build_nodes(true).build(&program).semantic;
        let mut walker = Walker {
            extractor: self,
            path,
            text,
            lines,
            nodes: semantic.nodes(),
            scoping: semantic.scoping(),
            detect_hardcoded,
            namespaces: HashMap::new(),
            imports: HashMap::new(),
            entries: Vec::new(),
        };
        walker.walk();
        extraction.entries = walker.entries;
        extraction
    }
}

/// Parses a file as Translify 1 parsed it: an ES module, parentheses dropped, `return` allowed
/// at the top level.
fn parse<'a>(allocator: &'a Allocator, text: &'a str, path: &Path) -> ParserReturn<'a> {
    let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let source_type = if name.ends_with(".tsx") {
        SourceType::tsx()
    } else if name.ends_with(".ts") || name.ends_with(".mts") || name.ends_with(".cts") {
        SourceType::ts()
    } else {
        SourceType::jsx()
    };
    let options = ParseOptions { preserve_parens: false, allow_return_outside_function: true, ..ParseOptions::default() };
    Parser::new(allocator, text, source_type.with_module(true)).with_options(options).parse()
}

/// The compiled `extraction` settings.
#[derive(Debug)]
struct Rules {
    translation: Vec<FunctionSpec>,
    namespace: Vec<FunctionSpec>,
    ignored_words: HashSet<String>,
    ignored_patterns: Vec<Regex>,
}

impl Rules {
    fn ignores_key(&self, key: &str) -> bool {
        key.trim_matches(is_js_whitespace).is_empty()
            || self.ignored_words.contains(key)
            || self.ignored_patterns.iter().any(|pattern| pattern.is_match(key).unwrap_or(false))
    }

    /// Whether normalized hardcoded text is not reported.
    fn ignores_text(&self, text: &str) -> bool {
        self.ignores_key(text) || !text.chars().any(is_latin_letter) || looks_like_identifier(text) || looks_like_path(text)
    }
}

/// `[A-Za-zÀ-ÖØ-öø-ÿ]`
fn is_latin_letter(character: char) -> bool {
    character.is_ascii_alphabetic() || matches!(character, '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{FF}')
}

/// `^[\w.-]+$` with one of `._-`: `user_id`, `home.title`.
fn looks_like_identifier(text: &str) -> bool {
    text.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-'))
        && text.contains(['.', '_', '-'])
}

/// `^[#./?&=:~@%+\w-]+$` with one of `#./?&=:~@%+`: `./Button`, `/api/users?id=1`.
const PATH_PUNCTUATION: [char; 11] = ['#', '.', '/', '?', '&', '=', ':', '~', '@', '%', '+'];

fn looks_like_path(text: &str) -> bool {
    text.chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-' || PATH_PUNCTUATION.contains(&character))
        && text.contains(PATH_PUNCTUATION)
}

/// JavaScript's `\s`, the characters `trim()` removes.
fn is_js_whitespace(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{B}' | '\u{C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
    )
}

/// Collapses runs of whitespace into one space and trims.
fn normalize_text(text: &str) -> String {
    text.split(is_js_whitespace).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A configured function: `t`, or `i18n.t`.
#[derive(Debug, Clone)]
struct FunctionSpec {
    raw: String,
    object: Option<String>,
    name: String,
}

impl FunctionSpec {
    fn parse(spec: &str) -> Self {
        match spec.split_once('.') {
            Some((object, property)) => Self { raw: spec.to_owned(), object: Some(object.to_owned()), name: property.to_owned() },
            None => Self { raw: spec.to_owned(), object: None, name: spec.to_owned() },
        }
    }

    /// Whether `callee` calls this function: the identifier itself, or a non-computed member of
    /// the identifier object.
    fn matches(&self, callee: &Expression) -> bool {
        match (&self.object, callee) {
            (None, Expression::Identifier(identifier)) => identifier.name == self.name.as_str(),
            (Some(object), Expression::StaticMemberExpression(member)) => {
                !member.optional
                    && matches!(&member.object, Expression::Identifier(identifier) if identifier.name == object.as_str())
                    && member.property.name == self.name.as_str()
            }
            _ => false,
        }
    }
}

fn matches_any(specs: &[FunctionSpec], callee: &Expression) -> bool {
    specs.iter().any(|spec| spec.matches(callee))
}

/// Whether a member or call expression is part of an optional chain after its first `?.`, where
/// Babel makes it an `OptionalMemberExpression` or `OptionalCallExpression`.
fn in_optional_chain(expression: &Expression) -> bool {
    match expression {
        Expression::StaticMemberExpression(member) => member.optional || in_optional_chain(&member.object),
        Expression::ComputedMemberExpression(member) => member.optional || in_optional_chain(&member.object),
        Expression::PrivateFieldExpression(member) => member.optional || in_optional_chain(&member.object),
        Expression::CallExpression(call) => call.optional || in_optional_chain(&call.callee),
        Expression::TSNonNullExpression(expression) => in_optional_chain(&expression.expression),
        _ => false,
    }
}

/// Whether Babel sees this call as a plain `CallExpression`.
fn is_plain_call(call: &CallExpression) -> bool {
    !call.optional && !in_optional_chain(&call.callee)
}

/// The static namespace of a namespace function's first argument: `"Home"` or
/// `{ namespace: "Home" }`.
fn static_namespace(argument: Option<&Argument>) -> Option<String> {
    match argument? {
        Argument::StringLiteral(literal) => literal.value.as_str().map(str::to_owned),
        Argument::ObjectExpression(object) => object.properties.iter().find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property) => match (&property.key, &property.value) {
                (PropertyKey::StaticIdentifier(key), Expression::StringLiteral(value)) if key.name == "namespace" => {
                    value.value.as_str().map(str::to_owned)
                }
                _ => None,
            },
            _ => None,
        }),
        _ => None,
    }
}

/// The variable passed as a namespace function's first argument: `namespace` or
/// `{ namespace: namespace }`.
fn namespace_variable<'a>(argument: Option<&Argument<'a>>) -> Option<&'a str> {
    match argument? {
        Argument::Identifier(identifier) => Some(identifier.name.as_str()),
        Argument::ObjectExpression(object) => object.properties.iter().find_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property) => match (&property.key, &property.value) {
                (PropertyKey::StaticIdentifier(key), Expression::Identifier(value)) if key.name == "namespace" => Some(value.name.as_str()),
                _ => None,
            },
            _ => None,
        }),
        _ => None,
    }
}

/// The name of a property key that is an identifier, computed or not, as Babel's
/// `key.type === 'Identifier'`.
fn identifier_key<'a>(key: &PropertyKey<'a>) -> Option<&'a str> {
    match key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.as_str()),
        PropertyKey::Identifier(identifier) => Some(identifier.name.as_str()),
        _ => None,
    }
}

/// `await call(...)` or `call(...)`, when Babel sees a plain call.
fn awaited_call<'b, 'a>(init: &'b Expression<'a>) -> Option<&'b CallExpression<'a>> {
    let expression = match init {
        Expression::AwaitExpression(awaited) => &awaited.argument,
        other => other,
    };
    match expression {
        Expression::CallExpression(call) if is_plain_call(call) => Some(call),
        _ => None,
    }
}

/// JSX attributes whose value users see.
const VISIBLE_ATTRIBUTES: [&str; 6] = ["alt", "aria-label", "label", "placeholder", "title", "value"];

fn attribute_name(attribute: &JSXAttribute) -> String {
    match &attribute.name {
        JSXAttributeName::Identifier(identifier) => identifier.name.to_string(),
        JSXAttributeName::NamespacedName(name) => format!("{}:{}", name.namespace.name, name.name.name),
    }
}

/// Line starts, to turn byte offsets into Babel's lines and UTF-16 columns.
#[derive(Debug)]
struct LineIndex<'t> {
    text: &'t str,
    starts: Vec<usize>,
}

impl<'t> LineIndex<'t> {
    /// Lines end at `\n`, `\r\n`, `\r`, U+2028 and U+2029, as in JavaScript.
    fn new(text: &'t str) -> Self {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b'\n' => starts.push(index + 1),
                b'\r' if bytes.get(index + 1) != Some(&b'\n') => starts.push(index + 1),
                0xE2 if bytes.get(index + 1) == Some(&0x80) && matches!(bytes.get(index + 2), Some(0xA8 | 0xA9)) => {
                    starts.push(index + 3);
                    index += 2;
                }
                _ => {}
            }
            index += 1;
        }
        Self { text, starts }
    }

    /// The 1-based line and 0-based UTF-16 column of a byte offset.
    fn position(&self, offset: u32) -> (u32, u32) {
        let offset = (offset as usize).min(self.text.len());
        let line = self.starts.partition_point(|start| *start <= offset).max(1);
        let start = self.starts[line - 1];
        let column = self.text.get(start..offset).map_or(0, |prefix| prefix.encode_utf16().count());
        (u32::try_from(line).unwrap_or(u32::MAX), u32::try_from(column).unwrap_or(u32::MAX))
    }
}

/// Walks one parsed file, in the order Babel visits its nodes.
struct Walker<'x, 'a> {
    extractor: &'x Extractor,
    path: &'x Path,
    text: &'a str,
    lines: LineIndex<'a>,
    nodes: &'x AstNodes<'a>,
    scoping: &'x Scoping,
    detect_hardcoded: bool,
    /// The namespace of each variable bound to a namespace function call.
    namespaces: HashMap<SymbolId, String>,
    /// `import { imported as local } from "source"`: local name to source and imported name.
    imports: HashMap<&'a str, (&'a str, &'a str)>,
    entries: Vec<Entry>,
}

impl<'a> Walker<'_, 'a> {
    fn walk(&mut self) {
        let nodes = self.nodes;
        for node in nodes.iter() {
            match node.kind() {
                AstKind::ImportDeclaration(declaration) => self.import(declaration),
                AstKind::VariableDeclarator(declarator) => self.declarator(declarator),
                AstKind::CallExpression(call) => self.call(call),
                AstKind::JSXText(text) if self.detect_hardcoded => self.jsx_text(text),
                AstKind::StringLiteral(literal) if self.detect_hardcoded => self.string_literal(node.id(), literal),
                _ => {}
            }
        }
    }

    fn import(&mut self, declaration: &ImportDeclaration<'a>) {
        for specifier in declaration.specifiers.iter().flatten() {
            if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier
                && let ModuleExportName::IdentifierName(imported) = &specifier.imported
            {
                self.imports
                    .insert(specifier.local.name.as_str(), (declaration.source.value.as_str().unwrap_or_default(), imported.name.as_str()));
            }
        }
    }

    /// `const t = useTranslations("Home")`, `const { t, tc } = useFeatureI18n("Panel")`.
    fn declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let rules = &self.extractor.rules;
        let Some(call) = declarator.init.as_ref().and_then(awaited_call) else { return };
        if !matches_any(&rules.namespace, &call.callee) {
            return;
        }
        let namespace = static_namespace(call.arguments.first());
        match &declarator.id {
            BindingPattern::BindingIdentifier(identifier) => {
                if let (Some(namespace), Some(symbol)) = (namespace, identifier.symbol_id.get()) {
                    self.namespaces.insert(symbol, namespace);
                }
            }
            BindingPattern::ObjectPattern(pattern) => {
                let wrapper = match &call.callee {
                    Expression::Identifier(callee) => self
                        .imports
                        .get(callee.name.as_str())
                        .and_then(|(source, imported)| self.extractor.resolver.wrapper(self.path, source, imported, &rules.namespace)),
                    _ => None,
                };
                for property in &pattern.properties {
                    let BindingPattern::BindingIdentifier(binding) = &property.value else { continue };
                    let Some(symbol) = binding.symbol_id.get() else { continue };
                    let mapping = identifier_key(&property.key).and_then(|key| wrapper.as_ref()?.properties.get(key));
                    let resolved = match mapping {
                        Some(resolve::PropertyNamespace::Fixed(fixed)) => Some(fixed.clone()),
                        Some(resolve::PropertyNamespace::Param(index)) => {
                            static_namespace(call.arguments.get(*index)).or_else(|| namespace.clone())
                        }
                        None => namespace.clone(),
                    };
                    if let Some(resolved) = resolved {
                        self.namespaces.insert(symbol, resolved);
                    }
                }
            }
            _ => {}
        }
    }

    /// `t("key")`, `i18n.t("key")`, `` t(`key`) ``.
    fn call(&mut self, call: &CallExpression<'a>) {
        if !is_plain_call(call) {
            return;
        }
        let rules = &self.extractor.rules;
        let Some(spec) = rules.translation.iter().find(|spec| spec.matches(&call.callee)) else { return };
        let key = match call.arguments.first() {
            Some(Argument::StringLiteral(literal)) => literal.value.as_str(),
            Some(Argument::TemplateLiteral(template)) if template.expressions.is_empty() => template
                .quasis
                .first()
                .map(|quasi| quasi.value.cooked.and_then(|cooked| cooked.as_str()).unwrap_or(quasi.value.raw.as_str())),
            _ => None,
        };
        let Some(key) = key else { return };
        let namespace = match &call.callee {
            Expression::Identifier(identifier) => identifier
                .reference_id
                .get()
                .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
                .and_then(|symbol| self.namespaces.get(&symbol)),
            _ => None,
        };
        let key = match namespace {
            Some(namespace) => format!("{namespace}.{key}"),
            None => key.to_owned(),
        };
        if rules.ignores_key(&key) {
            return;
        }
        let (line, column) = self.lines.position(call.span.start);
        self.entries.push(Entry {
            key,
            file: self.path.to_path_buf(),
            line,
            column,
            kind: EntryKind::TranslationCall,
            call_expression: Some(spec.raw.clone()),
            start: None,
            end: None,
            hardcoded_kind: None,
        });
    }

    fn jsx_text(&mut self, text: &JSXText<'a>) {
        let value = entities::decode(text.value.as_str());
        self.hardcoded(&value, text.span, HardcodedKind::JsxText);
    }

    fn string_literal(&mut self, id: NodeId, literal: &StringLiteral<'a>) {
        let parent = self.nodes.parent_kind(id);
        if matches!(parent, AstKind::Directive(_)) || self.is_translation_argument(id, parent, literal) || is_technical(parent, literal) {
            return;
        }
        if let AstKind::JSXAttribute(_) = parent {
            // JSX attribute strings have no escapes, but character references, which Babel decodes.
            let start = literal.span.start as usize + 1;
            let end = (literal.span.end as usize).saturating_sub(1);
            let raw = self.text.get(start..end).unwrap_or_default();
            self.hardcoded(&entities::decode(raw), literal.span, HardcodedKind::JsxAttribute);
        } else if let Some(value) = literal.value.as_str() {
            self.hardcoded(value, literal.span, HardcodedKind::StringLiteral);
        }
    }

    /// The first argument of a translation or namespace function, or the `namespace` property
    /// of an object passed to a namespace function.
    fn is_translation_argument(&self, id: NodeId, parent: AstKind<'a>, literal: &StringLiteral) -> bool {
        let rules = &self.extractor.rules;
        match parent {
            AstKind::CallExpression(call) => {
                call.arguments.first().is_some_and(|argument| argument.span() == literal.span)
                    && is_plain_call(call)
                    && (matches_any(&rules.translation, &call.callee) || matches_any(&rules.namespace, &call.callee))
            }
            AstKind::ObjectProperty(property) => {
                let key = match &property.key {
                    PropertyKey::StaticStringLiteral(key) | PropertyKey::StringLiteral(key) => key.value.as_str(),
                    key => identifier_key(key),
                };
                if property.value.span() != literal.span || key != Some("namespace") {
                    return false;
                }
                // Babel looks at the closest enclosing call, however far.
                for kind in self.nodes.ancestor_kinds(id) {
                    match kind {
                        AstKind::CallExpression(call) if is_plain_call(call) => return matches_any(&rules.namespace, &call.callee),
                        AstKind::ImportExpression(_) => return false,
                        _ => {}
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn hardcoded(&mut self, text: &str, span: Span, kind: HardcodedKind) {
        let text = normalize_text(text);
        if text.is_empty() || self.extractor.rules.ignores_text(&text) {
            return;
        }
        let (line, column) = self.lines.position(span.start);
        self.entries.push(Entry {
            key: text,
            file: self.path.to_path_buf(),
            line,
            column,
            kind: EntryKind::HardcodedText,
            call_expression: None,
            start: Some(span.start),
            end: Some(span.end),
            hardcoded_kind: Some(kind),
        });
    }
}

/// Strings that are code rather than text: module sources, type literals, object keys,
/// computed member names, and the values of JSX attributes users do not see.
fn is_technical(parent: AstKind, literal: &StringLiteral) -> bool {
    let span = literal.span;
    match parent {
        AstKind::ImportDeclaration(declaration) => declaration.source.span == span,
        AstKind::ExportAllDeclaration(declaration) => declaration.source.span == span,
        AstKind::ExportFromDeclaration(declaration) => declaration.source.span == span,
        AstKind::TSLiteralType(_) => true,
        AstKind::ObjectProperty(property) => property.key.span() == span,
        AstKind::BindingProperty(property) => property.key.span() == span,
        AstKind::AssignmentTargetPropertyProperty(property) => property.name.span() == span,
        AstKind::ComputedMemberExpression(member) => {
            member.expression.span() == span && !member.optional && !in_optional_chain(&member.object)
        }
        AstKind::JSXAttribute(attribute) => !VISIBLE_ATTRIBUTES.contains(&attribute_name(attribute).as_str()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_whitespace_like_javascript() {
        assert_eq!(normalize_text("\n   Welcome\u{A0}\t home  \n"), "Welcome home");
        assert_eq!(normalize_text(" \u{FEFF} "), "");
    }

    #[test]
    fn technical_looking_text() {
        assert!(looks_like_identifier("home.title"));
        assert!(looks_like_identifier("user_id"));
        assert!(!looks_like_identifier("Hello"));
        assert!(looks_like_path("./Button"));
        assert!(looks_like_path("/api/users?id=1"));
        assert!(!looks_like_path("Hello world"));
        assert!(!looks_like_path("Hello!"));
        assert!(is_latin_letter('é'));
        assert!(!is_latin_letter('ж'));
    }

    #[test]
    fn line_index_counts_utf16_columns_and_javascript_line_breaks() {
        let text = "a\r\nb\rc\u{2028}dé😀x\ny";
        let lines = LineIndex::new(text);
        assert_eq!(lines.position(0), (1, 0));
        assert_eq!(lines.position(3), (2, 0));
        assert_eq!(lines.position(5), (3, 0));
        let x = u32::try_from(text.find('x').unwrap()).unwrap();
        assert_eq!(lines.position(x), (4, 4));
        let y = u32::try_from(text.find('y').unwrap()).unwrap();
        assert_eq!(lines.position(y), (5, 0));
    }

    #[test]
    fn function_specs() {
        let member = FunctionSpec::parse("i18n.t");
        assert_eq!((member.object.as_deref(), member.name.as_str()), (Some("i18n"), "t"));
        let plain = FunctionSpec::parse("$t");
        assert_eq!((plain.object, plain.name.as_str()), (None, "$t"));
    }
}
