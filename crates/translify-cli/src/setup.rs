// Sample French paths. cspell:ignore propos
//! `init`, `migrate`, `check-config` and `schema`: the commands about the configuration itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, bail};
use translify_config::legacy;

use crate::project;
use crate::report;

/// The file written by `translify init`. Every value shown is the default unless said
/// otherwise; lines can be removed to keep the default.
const TEMPLATE: &str = r#"# yaml-language-server: $schema=https://ndnci.github.io/translify/schema/config.json
# Translify's configuration: https://ndnci.github.io/translify/guide/configuration
# Every setting has a default: remove what you do not change.

source:
  include: ["src/**/*.{ts,tsx,js,jsx}", "app/**/*.{ts,tsx,js,jsx}"]
  exclude: ["**/*.test.*", "**/*.spec.*", "**/*.stories.*", "**/node_modules/**", "**/dist/**", "**/build/**", "**/.next/**", "**/.turbo/**"]

translations:
  default_language: en
  files: ["messages/**/*.json"]
  split:
    depth: 1
    groups: []
    # - { name: tools, match: [tool] }
    group_match: keys
    # output_pattern: "messages/{language}/{group}.json"

routing:
  locales: [en]
  locale_prefix: as-needed # always, as-needed or never
  locale_detection: true
  pathnames: {}
  # /about: { en: /about, fr: /a-propos }

extraction:
  translation_functions: [t, i18n.t, translate, $t]
  # Wrappers around these, such as a useFeatureI18n hook, are recognized without settings.
  namespace_functions: [useTranslations, getTranslations]
  ignored_words: [OK, API, ID, URL, HTTP, HTTPS]

# translate and review: the API key comes from OPENAI_API_KEY (or OPENROUTER_API_KEY), in the
# environment or a .env file, never from this file.
ai:
  provider: openai # openai or openrouter
  # base_url: http://localhost:11434/v1 # any other OpenAI-compatible API, with api_key_env
  model: gpt-5.6-luna
  batch_size: 50
"#;

pub fn init(dir: &Path, force: bool) -> anyhow::Result<ExitCode> {
    let path = dir.join(translify_config::FILE);
    if path.exists() && !force {
        bail!("{} already exists: add --force to replace it", translify_config::FILE);
    }
    if !force && let Some(old) = legacy::find(dir) {
        bail!("{} is a Translify 1 configuration: run `translify migrate` to convert it", old.display());
    }
    for file in set_up(dir, "en", "messages", &["en".to_owned()])? {
        report::file_change('+', &file, dir);
    }
    report::success("Translify is set up. Next:");
    println!("  1. adjust {} to the project", translify_config::FILE);
    println!("  2. translify audit          a report of missing, unused, duplicate and inconsistent keys");
    println!("  3. translify add-missing    adds the keys used in the code to the catalogs");
    Ok(ExitCode::SUCCESS)
}

/// The configuration `init` writes, for a project whose default language is `default_language`,
/// with its catalogs in the directory `catalogs` (relative to the project) and served in
/// `locales`.
pub fn template(default_language: &str, catalogs: &str, locales: &[String]) -> String {
    let catalogs = catalogs.trim().trim_matches('/');
    TEMPLATE
        .replace("default_language: en", &format!("default_language: {default_language}"))
        .replace("\"messages/", &format!("\"{catalogs}/"))
        .replace("locales: [en]", &format!("locales: [{}]", locales.join(", ")))
}

/// Writes `.translify/config.yml` (see [`template`]) and, when the `catalogs` directory does
/// not exist yet, the default language's empty catalog in it. Returns the files written.
pub fn set_up(dir: &Path, default_language: &str, catalogs: &str, locales: &[String]) -> anyhow::Result<Vec<PathBuf>> {
    let path = dir.join(translify_config::FILE);
    fs::create_dir_all(dir.join(translify_config::DIR)).with_context(|| format!("cannot create {}", translify_config::DIR))?;
    fs::write(&path, template(default_language, catalogs, locales)).with_context(|| format!("cannot write {}", path.display()))?;
    let mut written = vec![path];
    let directory = dir.join(catalogs.trim().trim_matches('/'));
    if !directory.exists() {
        fs::create_dir_all(&directory).with_context(|| format!("cannot create {}", directory.display()))?;
        let catalog = directory.join(format!("{default_language}.json"));
        fs::write(&catalog, "{}\n").with_context(|| format!("cannot write {}", catalog.display()))?;
        written.push(catalog);
    }
    Ok(written)
}

/// Converts the Translify 1 project in `dir`, or with `all`, every one below it.
pub fn migrate(dir: &Path, all: bool, dry_run: bool) -> anyhow::Result<ExitCode> {
    let projects: Vec<PathBuf> = if all {
        projects_below(dir)
    } else {
        match legacy::find_root(dir) {
            Some(root) => vec![root],
            None if dir.join(translify_config::FILE).is_file() => {
                report::success(format!("{} already uses {}", dir.display(), translify_config::FILE));
                return Ok(ExitCode::SUCCESS);
            }
            None => bail!("no Translify 1 configuration (translify.config.*) in {} or above", dir.display()),
        }
    };
    if projects.is_empty() {
        report::info(format!("no Translify 1 project below {}", dir.display()));
        return Ok(ExitCode::SUCCESS);
    }
    let mut failed = 0;
    for root in &projects {
        let result = if dry_run {
            legacy::find(root).map(|old| legacy::convert(&old)).transpose().map(|converted| {
                if let Some(converted) = converted {
                    report::info(format!("would convert {} to {}", converted.path.display(), translify_config::FILE));
                    print!("{}", translify_config::render(&converted.config));
                    for note in &converted.notes {
                        report::warning(note);
                    }
                }
            })
        } else {
            legacy::migrate(root).map(|migrated| {
                if let Some(migrated) = migrated {
                    report::success(format!("{}", root.display()));
                    project::migration(&migrated, root);
                }
            })
        };
        if let Err(error) = result {
            failed += 1;
            report::error(error);
        }
    }
    Ok(if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// The Translify 1 projects below `dir`, skipping dependencies, build output and VCS folders.
fn projects_below(dir: &Path) -> Vec<PathBuf> {
    const SKIPPED: [&str; 8] = ["node_modules", ".git", "target", "dist", "build", ".next", ".turbo", "vendor"];
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        if legacy::find(&current).is_some() && !current.join(translify_config::FILE).is_file() {
            found.push(current.clone());
        }
        let Ok(entries) = fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            // Hidden folders are skipped: `.config/` is looked into from its project.
            if is_dir && !SKIPPED.contains(&name.as_ref()) && !name.starts_with('.') {
                stack.push(entry.path());
            }
        }
    }
    found.sort();
    found
}

pub fn check_config(start: &Path, config: Option<&Path>) -> anyhow::Result<ExitCode> {
    let project = project::open(start, config)?;
    report::success("The configuration is valid");
    report::field("File", report::portable(&project.config_path));
    report::field("Default language", &project.config.translations.default_language);
    report::field("Catalogs", project.config.translations.files.join(", "));
    report::field("Sources", project.config.source.include.join(", "));
    let ai = &project.config.ai;
    report::field("AI", format!("{} {}", ai.provider_name(), ai.model));
    if let Some(base_url) = &ai.base_url {
        report::field("AI endpoint", base_url);
    }
    report::field(
        "API key",
        match ai.key_variable() {
            Some(key) if translify_config::env::var(&project.root, key).is_some() => format!("{key} is set"),
            Some(key) => format!("{key} is not set (translate and review need it)"),
            None => "none is sent: ai.api_key_env does not name one for ai.base_url".to_owned(),
        },
    );
    Ok(ExitCode::SUCCESS)
}

pub fn schema(out: Option<&Path>) -> anyhow::Result<ExitCode> {
    let text = translify_config::schema_text();
    match out {
        Some(path) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
            }
            fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))?;
        }
        None => print!("{text}"),
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_is_a_valid_configuration() {
        let config = translify_config::parse(TEMPLATE, Path::new(translify_config::FILE)).unwrap();
        assert_eq!(config.source, translify_config::Source::default());
        assert_eq!(config.extraction, translify_config::Extraction::default());
        assert_eq!(config.translations.files, ["messages/**/*.json"]);
    }

    #[test]
    fn fills_the_template_with_the_project_languages() {
        let text = template("fr", "locales/", &["fr".to_owned(), "de".to_owned()]);
        let config = translify_config::parse(&text, Path::new(translify_config::FILE)).unwrap();
        assert_eq!(config.translations.default_language, "fr");
        assert_eq!(config.translations.files, ["locales/**/*.json"]);
        assert_eq!(config.routing.locales, ["fr", "de"]);
        assert_eq!(template("en", "messages", &["en".to_owned()]), TEMPLATE);

        let dir = tempfile::tempdir().unwrap();
        let written = set_up(dir.path(), "fr", "locales", &["fr".to_owned()]).unwrap();
        assert_eq!(written, [dir.path().join(translify_config::FILE), dir.path().join("locales/fr.json")]);
        assert_eq!(fs::read_to_string(dir.path().join("locales/fr.json")).unwrap(), "{}\n");
        assert_eq!(set_up(dir.path(), "fr", "locales", &["fr".to_owned()]).unwrap().len(), 1);
    }

    #[test]
    fn finds_every_old_project_below_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        for project in ["a", "b/c", "node_modules/x", "d"] {
            fs::create_dir_all(dir.path().join(project)).unwrap();
        }
        fs::write(dir.path().join("a/translify.config.ts"), "export default {};\n").unwrap();
        fs::create_dir_all(dir.path().join("b/c/.config")).unwrap();
        fs::write(dir.path().join("b/c/.config/translify.config.json"), "{}").unwrap();
        fs::write(dir.path().join("node_modules/x/translify.config.ts"), "export default {};\n").unwrap();
        let found = projects_below(dir.path());
        assert_eq!(found, [dir.path().join("a"), dir.path().join("b/c")]);
        assert_eq!(migrate(dir.path(), true, false).unwrap(), ExitCode::SUCCESS);
        assert!(dir.path().join("a/.translify/config.yml").is_file());
        assert!(!dir.path().join("b/c/.config").exists());
    }
}
