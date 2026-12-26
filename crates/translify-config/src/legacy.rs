//! Translify 1 configurations (`translify.config.{ts,js,mjs,cjs,json}`): reading them without
//! running them, and converting them to `.translify/config.yml`.
//!
//! The file is parsed, not executed: literals, `as const`, `satisfies`, `defineConfig(...)`,
//! constants declared in the file, spreads of them and `process.env.X` are understood. What
//! cannot be read this way is left out and listed in the notes.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentTarget, Expression, LogicalOperator, ObjectPropertyKind, Program, Statement, UnaryOperator,
};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use serde_json::{Map, Value};

use crate::load::{self, FILE};

/// The names of a Translify 1 configuration, in the order they were looked for.
pub const NAMES: [&str; 5] =
    ["translify.config.ts", "translify.config.js", "translify.config.mjs", "translify.config.cjs", "translify.config.json"];
/// The directories, relative to the project, where Translify 1 looked for it.
const DIRS: [&str; 3] = [".", "config", ".config"];

/// A converted Translify 1 configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    /// The old file.
    pub path: PathBuf,
    /// The new configuration: only the values the old file set, in the new layout.
    pub config: Value,
    /// What was changed or left out, for the user.
    pub notes: Vec<String>,
}

/// A finished migration.
#[derive(Debug, Clone, PartialEq)]
pub struct Migrated {
    /// The old file, now removed.
    pub old: PathBuf,
    /// The new file.
    pub new: PathBuf,
    /// What was changed or left out.
    pub notes: Vec<String>,
}

/// The Translify 1 configuration of the project in `dir`, if it has one.
pub fn find(dir: &Path) -> Option<PathBuf> {
    DIRS.iter()
        .flat_map(|sub| NAMES.iter().map(move |name| if *sub == "." { dir.join(name) } else { dir.join(sub).join(name) }))
        .find(|path| path.is_file())
}

/// The nearest directory, from `start` upwards, with a Translify 1 configuration and no
/// `.translify/config.yml`.
pub fn find_root(start: &Path) -> Option<PathBuf> {
    // A `config/` or `.config/` directory holding the file belongs to the project above it.
    let inside_config_dir = |dir: &Path| {
        dir.file_name().is_some_and(|name| name == "config" || name == ".config") && NAMES.iter().any(|name| dir.join(name).is_file())
    };
    start.ancestors().find(|dir| !dir.join(FILE).is_file() && !inside_config_dir(dir) && find(dir).is_some()).map(Path::to_path_buf)
}

/// Why a Translify 1 configuration could not be converted.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file could not be read or written.
    #[error("{0}")]
    Io(String),
    /// The file has no configuration this module can read.
    #[error("{path}: {message}")]
    Unreadable {
        /// The file.
        path: PathBuf,
        /// Why.
        message: String,
    },
    /// The converted configuration is not valid.
    #[error("{0}")]
    Invalid(String),
}

/// Reads and converts the Translify 1 configuration at `path`.
pub fn convert(path: &Path) -> Result<Converted, Error> {
    let text = fs::read_to_string(path).map_err(|error| Error::Io(format!("cannot read {}: {error}", path.display())))?;
    let unreadable = |message: String| Error::Unreadable { path: path.to_path_buf(), message };
    let raw = if path.extension().is_some_and(|extension| extension == "json") {
        serde_json::from_str(&text).map_err(|error| unreadable(format!("not valid JSON ({error})")))?
    } else {
        evaluate_module(&text, path).map_err(unreadable)?
    };
    let mut notes = Vec::new();
    let config = upgrade(raw, &mut notes);
    // The result must be a valid configuration.
    let yaml = load::render(&config);
    load::parse(&yaml, Path::new(FILE)).map_err(|error| Error::Invalid(format!("the converted configuration is not valid: {error}")))?;
    Ok(Converted { path: path.to_path_buf(), config, notes })
}

/// Converts the Translify 1 configuration of the project in `dir` into `.translify/config.yml`,
/// then removes the old file. Does nothing when the project has no old configuration, or
/// already has a new one.
pub fn migrate(dir: &Path) -> Result<Option<Migrated>, Error> {
    let new = dir.join(FILE);
    let Some(old) = find(dir) else { return Ok(None) };
    if new.is_file() {
        return Ok(None);
    }
    let converted = convert(&old)?;
    let io = |error: std::io::Error| Error::Io(format!("cannot write {}: {error}", new.display()));
    fs::create_dir_all(dir.join(load::DIR)).map_err(io)?;
    fs::write(&new, load::render(&converted.config)).map_err(io)?;
    fs::remove_file(&old).map_err(|error| Error::Io(format!("cannot remove {}: {error}", old.display())))?;
    // A `config/` or `.config/` directory left empty goes too.
    if let Some(parent) = old.parent().filter(|parent| *parent != dir) {
        let _ = fs::remove_dir(parent);
    }
    Ok(Some(Migrated { old, new, notes: converted.notes }))
}

/// A value the static reading could not turn into JSON.
const ENV: &str = "$env";
const UNSUPPORTED: &str = "$unsupported";

fn evaluate_module(text: &str, path: &Path) -> Result<Value, String> {
    let allocator = Allocator::default();
    let source_type = SourceType::from_path(path).unwrap_or_else(|_| SourceType::ts());
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if let Some(error) = parsed.diagnostics.errors().next() {
        return Err(format!("cannot be parsed ({error})"));
    }
    let program = &parsed.program;
    let reader = Reader { text, bindings: bindings(program) };
    for statement in &program.body {
        match statement {
            Statement::ExportDefaultDeclaration(export) => {
                if let Some(expression) = export.declaration.as_expression() {
                    return Ok(reader.value(expression, 0));
                }
            }
            Statement::ExpressionStatement(statement) => {
                if let Expression::AssignmentExpression(assignment) = &statement.expression
                    && let AssignmentTarget::StaticMemberExpression(target) = &assignment.left
                    && reader.source(target.span()) == "module.exports"
                {
                    return Ok(reader.value(&assignment.right, 0));
                }
            }
            _ => {}
        }
    }
    Err("no `export default` or `module.exports` found".into())
}

/// The constants declared at the top of the module, by name.
fn bindings<'a>(program: &'a Program<'a>) -> HashMap<String, &'a Expression<'a>> {
    let mut bindings = HashMap::new();
    for statement in &program.body {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => Some(&**declaration),
            Statement::ExportDeclaration(export) => match &export.declaration {
                oxc_ast::ast::Declaration::VariableDeclaration(declaration) => Some(&**declaration),
                _ => None,
            },
            _ => None,
        };
        for declarator in declaration.into_iter().flat_map(|declaration| declaration.declarations.iter()) {
            if let (Some(name), Some(init)) = (declarator.id.get_identifier_name(), &declarator.init) {
                bindings.insert(name.to_string(), init);
            }
        }
    }
    bindings
}

struct Reader<'s, 'a> {
    text: &'s str,
    bindings: HashMap<String, &'a Expression<'a>>,
}

impl Reader<'_, '_> {
    fn source(&self, span: oxc_span::Span) -> &str {
        self.text.get(span.start as usize..span.end as usize).unwrap_or_default()
    }

    fn unsupported(&self, expression: &Expression<'_>) -> Value {
        let source: String = self.source(expression.span()).split_whitespace().collect::<Vec<_>>().join(" ");
        let short: String = source.chars().take(60).collect();
        Value::Object(Map::from_iter([(UNSUPPORTED.to_owned(), Value::String(short))]))
    }

    fn value(&self, expression: &Expression<'_>, depth: usize) -> Value {
        if depth > 32 {
            return self.unsupported(expression);
        }
        match expression {
            Expression::StringLiteral(literal) => {
                literal.value.as_str().map_or_else(|| self.unsupported(expression), |value| Value::String(value.to_owned()))
            }
            Expression::NumericLiteral(literal) => number(literal.value),
            Expression::BooleanLiteral(literal) => Value::Bool(literal.value),
            Expression::NullLiteral(_) => Value::Null,
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => template
                .quasis
                .first()
                .and_then(|quasi| quasi.value.cooked.and_then(|cooked| cooked.as_str()))
                .map_or_else(|| self.unsupported(expression), |cooked| Value::String(cooked.to_owned())),
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::UnaryNegation => {
                match self.value(&unary.argument, depth + 1) {
                    Value::Number(value) => value.as_f64().map_or_else(|| self.unsupported(expression), |value| number(-value)),
                    _ => self.unsupported(expression),
                }
            }
            Expression::ParenthesizedExpression(inner) => self.value(&inner.expression, depth + 1),
            Expression::TSAsExpression(inner) => self.value(&inner.expression, depth + 1),
            Expression::TSSatisfiesExpression(inner) => self.value(&inner.expression, depth + 1),
            Expression::TSNonNullExpression(inner) => self.value(&inner.expression, depth + 1),
            Expression::TSTypeAssertion(inner) => self.value(&inner.expression, depth + 1),
            Expression::Identifier(identifier) => match self.bindings.get(identifier.name.as_str()) {
                Some(bound) => self.value(bound, depth + 1),
                None if identifier.name == "undefined" => Value::Null,
                None => self.unsupported(expression),
            },
            // `defineConfig({...})` and any other call with one object argument.
            Expression::CallExpression(call) if call.arguments.len() == 1 => match call.arguments[0].as_expression() {
                Some(argument) => self.value(argument, depth + 1),
                None => self.unsupported(expression),
            },
            Expression::StaticMemberExpression(member) => {
                if self.source(member.object.span()) == "process.env" {
                    Value::Object(Map::from_iter([(ENV.to_owned(), Value::String(member.property.name.to_string()))]))
                } else {
                    self.unsupported(expression)
                }
            }
            // `process.env.X ?? 'fallback'`: the variable.
            Expression::LogicalExpression(logical) if matches!(logical.operator, LogicalOperator::Coalesce | LogicalOperator::Or) => {
                let left = self.value(&logical.left, depth + 1);
                if left.get(ENV).is_some() { left } else { self.unsupported(expression) }
            }
            Expression::ArrayExpression(array) => Value::Array(
                array
                    .elements
                    .iter()
                    .flat_map(|element| match element {
                        ArrayExpressionElement::SpreadElement(spread) => match self.value(&spread.argument, depth + 1) {
                            Value::Array(items) => items,
                            other => vec![other],
                        },
                        ArrayExpressionElement::Elision(_) => vec![Value::Null],
                        element => element.as_expression().map(|item| self.value(item, depth + 1)).into_iter().collect(),
                    })
                    .collect(),
            ),
            Expression::ObjectExpression(object) => {
                let mut map = Map::new();
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(property) => {
                            let Some(key) = property.key.static_name().and_then(|name| name.as_str().map(str::to_owned)) else {
                                map.insert(format!("{UNSUPPORTED}{}", map.len()), self.unsupported(&property.value));
                                continue;
                            };
                            map.insert(key, self.value(&property.value, depth + 1));
                        }
                        // A method (`fn() {}`) is code, not configuration.
                        ObjectPropertyKind::MethodProperty(method) => {
                            let name = method.key.static_name().and_then(|name| name.as_str().map(str::to_owned)).unwrap_or_default();
                            let source: String = self.source(method.span()).chars().take(60).collect();
                            map.insert(name, Value::Object(Map::from_iter([(UNSUPPORTED.to_owned(), Value::String(source))])));
                        }
                        ObjectPropertyKind::SpreadProperty(spread) => match self.value(&spread.argument, depth + 1) {
                            Value::Object(spread) => map.extend(spread),
                            other => {
                                map.insert(format!("{UNSUPPORTED}{}", map.len()), other);
                            }
                        },
                    }
                }
                Value::Object(map)
            }
            _ => self.unsupported(expression),
        }
    }
}

fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9e15 {
        #[allow(clippy::cast_possible_truncation)]
        Value::from(value as i64)
    } else {
        serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
    }
}

/// Moves a Translify 1 configuration to the new layout. Only the values the old file set are
/// kept.
fn upgrade(raw: Value, notes: &mut Vec<String>) -> Value {
    let Value::Object(mut root) = raw else {
        notes.push("the configuration is not an object: the defaults are used".into());
        return Value::Object(Map::new());
    };
    if let Some(ai) = root.remove("ai_translation") {
        root.insert("ai".into(), upgrade_ai(ai, notes));
    }
    if let Some(Value::Object(runtime)) = root.get_mut("runtime")
        && runtime.remove("messages").is_some()
    {
        notes.push("runtime.messages was left out: pass the catalogs to createI18n in the code instead".into());
    }
    let mut config = Value::Object(root);
    clean(&mut config, "", notes);
    config
}

fn upgrade_ai(ai: Value, notes: &mut Vec<String>) -> Value {
    let Value::Object(mut ai) = ai else { return ai };
    if let Some(enabled) = ai.remove("enabled")
        && enabled == Value::Bool(false)
    {
        notes.push("ai_translation.enabled is gone: `translate` and `review` run when an API key is set".into());
    }
    let provider = ai.get("provider").and_then(Value::as_str).unwrap_or("openai").to_owned();
    for (field, owner, default) in
        [("openai_api_key", "openai", "OPENAI_API_KEY"), ("openrouter_api_key", "openrouter", "OPENROUTER_API_KEY")]
    {
        let Some(key) = ai.remove(field) else { continue };
        match key.get(ENV).and_then(Value::as_str) {
            Some(variable) if owner == provider && variable != default => {
                ai.insert("api_key_env".into(), Value::String(variable.to_owned()));
            }
            Some(_) => {}
            None if key.is_string() => notes.push(format!(
                "ai_translation.{field} was written in the file and was not copied: set it in the {default} environment variable or a .env file"
            )),
            None => {}
        }
    }
    Value::Object(ai)
}

/// Removes the values that could not be read, and says so.
fn clean(value: &mut Value, path: &str, notes: &mut Vec<String>) {
    let Value::Object(map) = value else {
        if let Value::Array(items) = value {
            for (index, item) in items.iter_mut().enumerate() {
                clean(item, &format!("{path}[{index}]"), notes);
            }
        }
        return;
    };
    let mut removed = Vec::new();
    for (key, item) in map.iter_mut() {
        let item_path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
        if let Some(source) = item.get(UNSUPPORTED).and_then(Value::as_str) {
            notes.push(format!("{item_path} was left out: `{source}` cannot be read without running the file"));
            removed.push(key.clone());
        } else if let Some(variable) = item.get(ENV).and_then(Value::as_str) {
            notes.push(format!("{item_path} was left out: it came from the environment variable {variable}"));
            removed.push(key.clone());
        } else {
            clean(item, &item_path, notes);
        }
    }
    for key in removed {
        map.remove(&key);
    }
}

/// Reads a converted configuration back, as the new file would be.
#[cfg(test)]
fn read(config: &Value) -> crate::model::Config {
    load::parse(&load::render(config), Path::new(FILE)).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert_text(name: &str, text: &str) -> Converted {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        convert(&path).unwrap()
    }

    #[test]
    fn reads_a_typescript_configuration_without_running_it() {
        let converted = convert_text(
            "translify.config.ts",
            r#"import { defineConfig } from '@ndnci/translify/config';

const languages = ['fr', 'en'] as const;
const shared = { base_path: '/shop' };

export default defineConfig({
  source: { include: ['src/**/*.tsx'] },
  translations: { default_language: 'fr', files: [`messages/*.json`] },
  routing: { ...shared, locales: [...languages, 'de'], locale_cookie: false },
  ai_translation: {
    enabled: true,
    provider: 'openrouter',
    openrouter_api_key: process.env.OPENROUTER_KEY,
    model: 'deepseek/deepseek-v4-flash',
    batch_size: 40,
  },
} satisfies object);
"#,
        );
        assert_eq!(
            converted.config,
            serde_json::json!({
                "source": {"include": ["src/**/*.tsx"]},
                "translations": {"default_language": "fr", "files": ["messages/*.json"]},
                "routing": {"base_path": "/shop", "locales": ["fr", "en", "de"], "locale_cookie": false},
                "ai": {"provider": "openrouter", "model": "deepseek/deepseek-v4-flash", "batch_size": 40, "api_key_env": "OPENROUTER_KEY"},
            })
        );
        assert!(converted.notes.is_empty(), "{:?}", converted.notes);
        let config = read(&converted.config);
        assert_eq!(config.ai.key_variable(), Some("OPENROUTER_KEY"));
        assert_eq!(config.extraction, crate::model::Extraction::default());
    }

    #[test]
    fn reads_json_and_commonjs() {
        let json = convert_text("translify.config.json", r#"{"translations": {"default_language": "de"}}"#);
        assert_eq!(json.config, serde_json::json!({"translations": {"default_language": "de"}}));
        let cjs = convert_text("translify.config.cjs", "module.exports = { extraction: { translation_functions: ['t', '$t'] } };");
        assert_eq!(cjs.config, serde_json::json!({"extraction": {"translation_functions": ["t", "$t"]}}));
    }

    #[test]
    fn leaves_out_what_it_cannot_read_and_says_so() {
        let converted = convert_text(
            "translify.config.js",
            "export default {\n  translations: { default_language: process.env.LANG, files: globby() },\n  \
             ai_translation: { openai_api_key: 'sk-secret', enabled: false },\n  runtime: { messages: {} },\n};\n",
        );
        assert_eq!(converted.config, serde_json::json!({"translations": {}, "ai": {}, "runtime": {}}));
        assert_eq!(converted.notes.len(), 5, "{:?}", converted.notes);
        assert!(converted.notes.iter().any(|note| note.contains("OPENAI_API_KEY")));
        assert!(!converted.notes.iter().any(|note| note.contains("sk-secret")));
    }

    #[test]
    fn migrates_a_project_and_removes_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("config")).unwrap();
        let old = dir.path().join("config/translify.config.mjs");
        fs::write(&old, "export default { translations: { default_language: 'es' } };\n").unwrap();
        assert_eq!(find_root(&dir.path().join("config")).as_deref(), Some(dir.path()));
        let migrated = migrate(dir.path()).unwrap().unwrap();
        assert_eq!(migrated.old, old);
        assert!(!old.exists() && !dir.path().join("config").exists());
        assert_eq!(load::load(&migrated.new).unwrap().translations.default_language, "es");
        assert_eq!(migrate(dir.path()).unwrap(), None);
        assert_eq!(find_root(dir.path()), None);
    }

    #[test]
    fn refuses_files_without_a_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("translify.config.ts");
        fs::write(&path, "const x = 1;\n").unwrap();
        assert!(matches!(convert(&path), Err(Error::Unreadable { .. })));
    }
}
