//! Wrapper hooks: a project's own function that calls namespace functions and returns the
//! translators, such as
//!
//! ```ts
//! export function useFeatureI18n(featureNamespace: string) {
//!   const t = useTranslations(featureNamespace);
//!   const tc = useTranslations("Shared");
//!   return { t, tc };
//! }
//! ```
//!
//! Destructuring `const { t, tc } = useFeatureI18n("Panel")` gives `t` the namespace `Panel` and
//! `tc` the namespace `Shared`. The hook is found through its import: a relative path, or a
//! `compilerOptions.paths` alias of the nearest `tsconfig.json` (without `extends`), with the
//! `.ts`, `.tsx`, `.js` and `.jsx` extensions and `index` files tried in that order. Anything that
//! cannot be resolved this way falls back to the call's own namespace.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{
    ArrowFunctionBody, BindingPattern, CallExpression, Expression, FormalParameters, FunctionBody, FunctionType, ObjectExpression,
    ObjectPropertyKind, Statement,
};
use oxc_semantic::SemanticBuilder;
use oxc_span::Span;

use super::{FunctionSpec, awaited_call, identifier_key, is_plain_call, matches_any, namespace_variable, parse, static_namespace};

/// Where a returned property's namespace comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PropertyNamespace {
    /// A namespace written in the hook.
    Fixed(String),
    /// The hook's parameter at this index.
    Param(usize),
}

/// What a wrapper hook returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WrapperInfo {
    /// Returned property name to the source of its namespace.
    pub(super) properties: HashMap<String, PropertyNamespace>,
}

/// Analyzed hooks: file and export name to what the hook returns, if it is a wrapper hook.
type WrapperCache = HashMap<(PathBuf, String), Option<Arc<WrapperInfo>>>;

/// Resolves wrapper hooks, caching the `tsconfig.json` files and the hooks already analyzed.
#[derive(Debug, Default)]
pub(super) struct Resolver {
    tsconfigs: Mutex<HashMap<PathBuf, Option<Arc<TsconfigPaths>>>>,
    wrappers: Mutex<WrapperCache>,
}

impl Resolver {
    /// The hook exported as `export` by the module `specifier` imported from `from_file`.
    pub(super) fn wrapper(&self, from_file: &Path, specifier: &str, export: &str, specs: &[FunctionSpec]) -> Option<Arc<WrapperInfo>> {
        let file = self.resolve_module(from_file, specifier)?;
        let key = (file, export.to_owned());
        if let Some(cached) = self.wrappers.lock().ok()?.get(&key) {
            return cached.clone();
        }
        let info = analyze_wrapper(&key.0, export, specs).map(Arc::new);
        self.wrappers.lock().ok()?.insert(key, info.clone());
        info
    }

    /// The file of an import specifier: relative, or a `tsconfig.json` path alias.
    fn resolve_module(&self, from_file: &Path, specifier: &str) -> Option<PathBuf> {
        let from_dir = from_file.parent().unwrap_or(Path::new(""));
        if specifier.starts_with('.') {
            return with_extensions(&normalize(&from_dir.join(specifier)));
        }
        let tsconfig = self.tsconfig(from_dir)?;
        for (pattern, target) in &tsconfig.paths {
            if let Some(prefix) = pattern.strip_suffix('*')
                && pattern.ends_with("/*")
                && let Some(rest) = specifier.strip_prefix(prefix)
            {
                let mut target = target.clone();
                target.pop();
                return with_extensions(&normalize(&tsconfig.base_url.join(target + rest)));
            }
            if pattern == specifier {
                return with_extensions(&normalize(&tsconfig.base_url.join(target)));
            }
        }
        None
    }

    /// The paths of the nearest `tsconfig.json`, from `dir` upwards.
    fn tsconfig(&self, dir: &Path) -> Option<Arc<TsconfigPaths>> {
        let path = dir.ancestors().map(|dir| dir.join("tsconfig.json")).find(|path| path.exists())?;
        if let Some(cached) = self.tsconfigs.lock().ok()?.get(&path) {
            return cached.clone();
        }
        let paths = read_tsconfig(&path).map(Arc::new);
        self.tsconfigs.lock().ok()?.insert(path, paths.clone());
        paths
    }
}

/// `compilerOptions.baseUrl` and the first target of each `compilerOptions.paths` pattern.
#[derive(Debug)]
struct TsconfigPaths {
    base_url: PathBuf,
    paths: Vec<(String, String)>,
}

fn read_tsconfig(path: &Path) -> Option<TsconfigPaths> {
    let text = std::fs::read_to_string(path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&strip_jsonc(&text)).ok()?;
    let options = json.get("compilerOptions");
    let dir = path.parent().unwrap_or(Path::new(""));
    let base_url = normalize(&dir.join(options.and_then(|options| options.get("baseUrl")).and_then(|url| url.as_str()).unwrap_or(".")));
    let paths = options
        .and_then(|options| options.get("paths"))
        .and_then(|paths| paths.as_object())
        .map(|paths| {
            paths
                .iter()
                .filter_map(|(pattern, targets)| Some((pattern.clone(), targets.as_array()?.first()?.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Some(TsconfigPaths { base_url, paths })
}

/// JSON with comments and trailing commas, as `tsconfig.json` allows, turned into JSON.
fn strip_jsonc(text: &str) -> String {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut without_comments = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    let mut in_string = false;
    while let Some(character) = characters.next() {
        if in_string {
            without_comments.push(character);
            match character {
                '\\' => without_comments.extend(characters.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (character, characters.peek()) {
            ('"', _) => {
                in_string = true;
                without_comments.push(character);
            }
            ('/', Some('/')) => {
                for next in characters.by_ref() {
                    if next == '\n' {
                        without_comments.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                characters.next();
                let mut previous = ' ';
                for next in characters.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
                without_comments.push(' ');
            }
            _ => without_comments.push(character),
        }
    }
    // Trailing commas: a `,` followed only by whitespace before `}` or `]`.
    let mut out = String::with_capacity(without_comments.len());
    let mut in_string = false;
    let mut escaped = false;
    for (index, character) in without_comments.char_indices() {
        if in_string {
            match (escaped, character) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
        } else if character == '"' {
            in_string = true;
        } else if character == ',' && without_comments[index + 1..].trim_start().starts_with(['}', ']']) {
            continue;
        }
        out.push(character);
    }
    out
}

/// `base` itself when it is a file, else with an extension, else its `index` file.
fn with_extensions(base: &Path) -> Option<PathBuf> {
    const EXTENSIONS: [&str; 4] = ["ts", "tsx", "js", "jsx"];
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    let mut name = base.as_os_str().to_owned();
    for extension in EXTENSIONS {
        name.push(".");
        name.push(extension);
        let candidate = PathBuf::from(&name);
        if candidate.exists() {
            return Some(candidate);
        }
        name = base.as_os_str().to_owned();
    }
    EXTENSIONS.iter().map(|extension| base.join(format!("index.{extension}"))).find(|candidate| candidate.exists())
}

/// Removes `.` and `..` from a path without touching the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), None | Some(Component::ParentDir)) {
                    out.push("..");
                } else {
                    out.pop();
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Finds the function named `export` in `file` (a function declaration, or a function assigned
/// to a variable) that returns an object of translators, and maps each returned property to its
/// namespace. The first such function, in the order of the code, wins.
fn analyze_wrapper(file: &Path, export: &str, specs: &[FunctionSpec]) -> Option<WrapperInfo> {
    let bytes = std::fs::read(file).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let allocator = Allocator::default();
    let parsed = parse(&allocator, &text, file);
    if parsed.fatal_error {
        return None;
    }
    let program = parsed.program;
    let semantic = SemanticBuilder::new().with_build_nodes(true).build(&program).semantic;
    let nodes = semantic.nodes();

    for node in nodes.iter() {
        let declarator_name = || match nodes.parent_kind(node.id()) {
            AstKind::VariableDeclarator(declarator) => match &declarator.id {
                BindingPattern::BindingIdentifier(identifier) => Some(identifier.name.as_str()),
                _ => None,
            },
            _ => None,
        };
        let (name, span, params, body) = match node.kind() {
            AstKind::Function(function) => {
                let name = match function.r#type {
                    FunctionType::FunctionDeclaration => function.id.as_ref().map(|id| id.name.as_str()),
                    FunctionType::FunctionExpression => declarator_name(),
                    FunctionType::TSDeclareFunction | FunctionType::TSEmptyBodyFunctionExpression => continue,
                };
                let Some(body) = &function.body else { continue };
                (name, function.span, param_names(&function.params, function.this_param.is_some()), ReturnSite::Block(body))
            }
            AstKind::ArrowFunctionExpression(arrow) => {
                let body = match &arrow.body {
                    ArrowFunctionBody::FunctionBody(body) => ReturnSite::Block(body),
                    ArrowFunctionBody::ObjectExpression(object) => ReturnSite::Object(object),
                    _ => ReturnSite::None,
                };
                (declarator_name(), arrow.span, param_names(&arrow.params, false), body)
            }
            _ => continue,
        };
        if name != Some(export) {
            continue;
        }

        // `const t = useTranslations(featureNamespace)` anywhere inside the function.
        let mut locals: HashMap<&str, PropertyNamespace> = HashMap::new();
        for inner in nodes.iter() {
            if let AstKind::VariableDeclarator(declarator) = inner.kind()
                && contains(span, declarator.span)
                && let BindingPattern::BindingIdentifier(identifier) = &declarator.id
                && let Some(call) = declarator.init.as_ref().and_then(awaited_call)
                && matches_any(specs, &call.callee)
                && let Some(mapping) = argument_namespace(call, &params)
            {
                locals.insert(identifier.name.as_str(), mapping);
            }
        }

        let Some(object) = body.returned_object() else { continue };
        let mut properties = HashMap::new();
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else { continue };
            let Some(key) = identifier_key(&property.key) else { continue };
            let mapping = match &property.value {
                Expression::Identifier(identifier) => locals.get(identifier.name.as_str()).cloned(),
                Expression::CallExpression(call) if is_plain_call(call) && matches_any(specs, &call.callee) => {
                    argument_namespace(call, &params)
                }
                _ => None,
            };
            if let Some(mapping) = mapping {
                properties.insert(key.to_owned(), mapping);
            }
        }
        if !properties.is_empty() {
            return Some(WrapperInfo { properties });
        }
    }
    None
}

/// Where a function returns its object from.
enum ReturnSite<'b, 'a> {
    /// A block: its first top-level `return { ... }`.
    Block(&'b FunctionBody<'a>),
    /// `() => ({ ... })`.
    Object(&'b ObjectExpression<'a>),
    None,
}

impl<'b, 'a> ReturnSite<'b, 'a> {
    fn returned_object(&self) -> Option<&'b ObjectExpression<'a>> {
        match self {
            Self::Block(body) => body.statements.iter().find_map(|statement| match statement {
                Statement::ReturnStatement(statement) => match &statement.argument {
                    Some(Expression::ObjectExpression(object)) => Some(&**object),
                    _ => None,
                },
                _ => None,
            }),
            Self::Object(object) => Some(object),
            Self::None => None,
        }
    }
}

/// The name of each parameter that is a plain identifier, as Babel lists them (`this` first in
/// TypeScript, a rest parameter last).
fn param_names<'a>(params: &FormalParameters<'a>, this_param: bool) -> Vec<Option<&'a str>> {
    let mut names = Vec::with_capacity(params.items.len() + 2);
    if this_param {
        names.push(Some("this"));
    }
    for param in &params.items {
        let plain = param.initializer.is_none() && param.accessibility.is_none() && !param.readonly && !param.r#override;
        names.push(match &param.pattern {
            BindingPattern::BindingIdentifier(identifier) if plain => Some(identifier.name.as_str()),
            _ => None,
        });
    }
    if params.rest.is_some() {
        names.push(None);
    }
    names
}

/// The namespace of a namespace function call inside the hook: static, or one of its parameters.
fn argument_namespace(call: &CallExpression, params: &[Option<&str>]) -> Option<PropertyNamespace> {
    if let Some(fixed) = static_namespace(call.arguments.first()) {
        return Some(PropertyNamespace::Fixed(fixed));
    }
    let variable = namespace_variable(call.arguments.first())?;
    params.iter().position(|name| *name == Some(variable)).map(PropertyNamespace::Param)
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_comments_and_trailing_commas() {
        let text = "{\n  // comment\n  \"a\": \"x // not a comment\", /* block */\n  \"b\": [1, 2,],\n}";
        let value: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(value, serde_json::json!({ "a": "x // not a comment", "b": [1, 2] }));
    }

    #[test]
    fn normalizes_paths_lexically() {
        assert_eq!(normalize(Path::new("a/b/../c/./d")), PathBuf::from("a/c/d"));
        assert_eq!(normalize(Path::new("../../a")), PathBuf::from("../../a"));
        assert_eq!(normalize(Path::new("/a/../../b")), PathBuf::from("/b"));
    }
}
