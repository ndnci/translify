//! Pairing a translated catalog with the default-language catalog it is translated from.

use std::collections::{BTreeMap, HashMap};

use indexmap::IndexMap;

use super::{CatalogFile, Error, by_language, flatten, merge};

/// The default language's catalogs of a project, to find the source texts of each translated
/// file.
///
/// A project may hold several independent catalogs, such as one per application
/// (`messages/web/en.json`, `messages/mobile/en.json`): a translated file only ever receives
/// the keys of its own.
#[derive(Debug)]
pub struct References<'a> {
    default_language: &'a str,
    by_path: HashMap<&'a str, &'a CatalogFile>,
    /// The files of each catalog, by the directory that holds the language's file or directory.
    by_directory: BTreeMap<String, Vec<&'a CatalogFile>>,
}

impl<'a> References<'a> {
    /// The catalogs of `default_language` among `files`.
    pub fn new(files: &'a [CatalogFile], default_language: &'a str) -> Self {
        let mut by_path = HashMap::new();
        let mut by_directory: BTreeMap<String, Vec<&CatalogFile>> = BTreeMap::new();
        for file in files.iter().filter(|file| file.language == default_language) {
            by_path.insert(file.relative.as_str(), file);
            by_directory.entry(Place::of(file).directory()).or_default().push(file);
        }
        Self { default_language, by_path, by_directory }
    }

    /// The keys and source texts of `target`, a file of another language: see
    /// [`files_of`](Self::files_of).
    pub fn of(&self, target: &CatalogFile) -> Result<IndexMap<String, String>, Error> {
        Ok(flatten(&merge(&self.files_of(target)?)))
    }

    /// The default-language files `target` is translated from:
    ///
    /// 1. the file at the same path but for the language (`messages/web/en.json` for
    ///    `messages/web/fr.json`);
    /// 2. else every file of the same catalog (`messages/en.json` for
    ///    `messages/fr/common.json`);
    /// 3. else, when the project has a single catalog, kept in another directory, its file of
    ///    the same name or every file.
    ///
    /// With several catalogs and none beside `target`, there is no telling which one it
    /// translates: that is an error, never a guess.
    pub fn files_of(&self, target: &CatalogFile) -> Result<Vec<&'a CatalogFile>, Error> {
        let place = Place::of(target);
        let candidates = place.in_language(self.default_language);
        if let Some(file) = candidates.iter().find_map(|path| self.by_path.get(path.as_str())) {
            return Ok(vec![file]);
        }
        if let Some(files) = self.by_directory.get(&place.directory()) {
            return Ok(files.clone());
        }
        let mut directories = self.by_directory.values();
        match (directories.next(), directories.next()) {
            (None, _) => Ok(Vec::new()),
            (Some(files), None) => {
                let same_name = files.iter().find(|file| Place::of(file).inside() == place.inside());
                Ok(same_name.map_or_else(|| files.clone(), |file| vec![*file]))
            }
            _ => Err(Error::UnpairedCatalog {
                file: target.relative.clone(),
                expected: candidates.into_iter().next().unwrap_or_default(),
                sources: self.by_directory.values().flatten().map(|file| file.relative.clone()).collect(),
            }),
        }
    }
}

/// Where the language stands in a catalog's path.
struct Place<'a> {
    parts: Vec<&'a str>,
    language: &'a str,
    /// The part naming the language: a directory, or the file name.
    position: usize,
}

impl<'a> Place<'a> {
    fn of(file: &'a CatalogFile) -> Self {
        let parts: Vec<&str> = file.relative.split('/').collect();
        // The group is the path inside the language's directory.
        let inside = file.group.as_ref().map_or(0, |group| group.split('/').count());
        Self { position: parts.len().saturating_sub(inside + 1), language: &file.language, parts }
    }

    /// The directory holding the language's file or directory: what tells catalogs apart.
    fn directory(&self) -> String {
        self.parts[..self.position].join("/")
    }

    /// The path inside the language's directory; empty for a language's single file.
    fn inside(&self) -> &[&'a str] {
        &self.parts[self.position + 1..]
    }

    /// The paths this file may have in `language`, the likeliest first. The language's code can
    /// stand more than once in a path, as a language or as something else (`apps/fr/fr.json`):
    /// the last one is replaced, then the last two and so on, then only the language's own part.
    fn in_language(&self, language: &str) -> Vec<String> {
        let named: Vec<usize> = (0..self.parts.len()).filter(|index| self.replace(*index, language).is_some()).collect();
        let mut paths: Vec<String> = (0..named.len()).rev().map(|first| self.path(&named[first..], language)).collect();
        paths.push(self.path(&[self.position], language));
        paths
    }

    fn path(&self, positions: &[usize], language: &str) -> String {
        let part = |(index, part): (usize, &&str)| {
            positions.contains(&index).then(|| self.replace(index, language)).flatten().unwrap_or_else(|| (*part).to_owned())
        };
        self.parts.iter().enumerate().map(part).collect::<Vec<_>>().join("/")
    }

    /// The part at `index` in another language, if it names this file's language.
    fn replace(&self, index: usize, language: &str) -> Option<String> {
        let part = self.parts[index];
        if part == self.language {
            return Some(language.to_owned());
        }
        let is_file = index + 1 == self.parts.len();
        (is_file && part.strip_suffix(".json") == Some(self.language)).then(|| format!("{language}.json"))
    }
}

/// A key holding different texts in several files of one language. Commands that read all the
/// files of a language as one catalog only see the last one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyConflict {
    /// The language.
    pub language: String,
    /// The dot key.
    pub key: String,
    /// The files holding it, relative to the project root.
    pub files: Vec<String>,
}

/// The keys that merging the files of each language would confuse: those with different texts
/// in several files.
pub fn key_conflicts(files: &[CatalogFile]) -> Vec<KeyConflict> {
    let mut conflicts = Vec::new();
    for (language, language_files) in by_language(files) {
        let mut texts: IndexMap<String, Vec<(&str, String)>> = IndexMap::new();
        for file in language_files {
            for (key, text) in file.flat() {
                texts.entry(key).or_default().push((&file.relative, text));
            }
        }
        for (key, held) in texts {
            if held.iter().any(|(_, text)| *text != held[0].1) {
                let files = held.into_iter().map(|(file, _)| file.to_owned()).collect();
                conflicts.push(KeyConflict { language: language.to_owned(), key, files });
            }
        }
    }
    conflicts
}

#[cfg(test)]
mod tests {
    use translify_config::Translations;

    use super::*;

    /// Loads catalogs, each holding its own path as a key.
    fn load(paths: &[&str]) -> Vec<CatalogFile> {
        let dir = tempfile::tempdir().unwrap();
        for path in paths {
            let file = dir.path().join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, serde_json::json!({ *path: "text" }).to_string()).unwrap();
        }
        super::super::load(dir.path(), &Translations { files: vec!["**/*.json".into()], ..Translations::default() }).unwrap()
    }

    /// The sources of `target`, whose language must be `language`.
    fn sources(paths: &[&str], target: &str, language: &str) -> Result<Vec<String>, String> {
        let files = load(paths);
        let target = files.iter().find(|file| file.relative == target).unwrap();
        assert_eq!(target.language, language);
        let references = References::new(&files, "en");
        references.files_of(target).map(|files| files.iter().map(|file| file.relative.clone()).collect()).map_err(|error| error.to_string())
    }

    fn paired(paths: &[&str], target: &str) -> Vec<String> {
        sources(paths, target, "fr").unwrap()
    }

    #[test]
    fn pairs_each_catalog_with_its_own_source() {
        let files = ["messages/mobile/en.json", "messages/mobile/fr.json", "messages/web/en.json", "messages/web/fr.json"];
        assert_eq!(paired(&files, "messages/mobile/fr.json"), ["messages/mobile/en.json"]);
        assert_eq!(paired(&files, "messages/web/fr.json"), ["messages/web/en.json"]);

        let files = [
            "apps/api/messages/en/common.json",
            "apps/api/messages/fr/common.json",
            "apps/web/messages/en/common.json",
            "apps/web/messages/en/home.json",
            "apps/web/messages/fr/common.json",
            "apps/web/messages/fr/other.json",
        ];
        assert_eq!(paired(&files, "apps/api/messages/fr/common.json"), ["apps/api/messages/en/common.json"]);
        assert_eq!(paired(&files, "apps/web/messages/fr/common.json"), ["apps/web/messages/en/common.json"]);
        assert_eq!(
            paired(&files, "apps/web/messages/fr/other.json"),
            ["apps/web/messages/en/common.json", "apps/web/messages/en/home.json"],
            "without a file of its name, the whole catalog of its application, and only that one"
        );
    }

    #[test]
    fn pairs_the_layouts_of_a_single_catalog() {
        assert_eq!(paired(&["messages/en.json", "messages/fr.json"], "messages/fr.json"), ["messages/en.json"]);
        assert_eq!(paired(&["en.json", "fr.json"], "fr.json"), ["en.json"]);
        let split = ["messages/en/auth/login.json", "messages/en/faq.json", "messages/fr/auth/login.json", "messages/fr/faq.json"];
        assert_eq!(paired(&split, "messages/fr/auth/login.json"), ["messages/en/auth/login.json"]);
        assert_eq!(paired(&split, "messages/fr/faq.json"), ["messages/en/faq.json"]);
        // One layout per language: the whole source catalog.
        assert_eq!(paired(&["messages/en.json", "messages/fr/common.json"], "messages/fr/common.json"), ["messages/en.json"]);
        assert_eq!(
            paired(&["messages/en/a.json", "messages/en/b.json", "messages/fr.json"], "messages/fr.json"),
            ["messages/en/a.json", "messages/en/b.json"]
        );
        // The source kept apart from the translations.
        assert_eq!(paired(&["source/en.json", "translated/fr.json"], "translated/fr.json"), ["source/en.json"]);
        let apart = ["source/en/a.json", "source/en/b.json", "translated/fr/b.json", "translated/fr/c.json"];
        assert_eq!(paired(&apart, "translated/fr/b.json"), ["source/en/b.json"]);
        assert_eq!(paired(&apart, "translated/fr/c.json"), ["source/en/a.json", "source/en/b.json"]);
    }

    #[test]
    fn pairs_paths_that_repeat_the_language_code() {
        // An application named like a language is not the language.
        let files = ["apps/fr/messages/en.json", "apps/fr/messages/fr.json", "apps/en/messages/en.json", "apps/en/messages/fr.json"];
        assert_eq!(paired(&files[..2], "apps/fr/messages/fr.json"), ["apps/fr/messages/en.json"]);
        let files = ["apps/en/messages/en/a.json", "apps/en/messages/fr/a.json", "apps/web/messages/en/a.json"];
        assert_eq!(sources(&files, "apps/en/messages/fr/a.json", "fr").unwrap(), ["apps/en/messages/en/a.json"]);
        // The code names both the directory and the file.
        let files = ["messages/en/en.json", "messages/en/home.json", "messages/fr/fr.json"];
        assert_eq!(paired(&files, "messages/fr/fr.json"), ["messages/en/en.json"]);
        // A group named like the target language.
        let files = ["messages/en/de.json", "messages/en/fr.json", "messages/fr/de.json", "messages/fr/fr.json"];
        assert_eq!(paired(&files, "messages/fr/fr.json"), ["messages/en/fr.json"]);
        assert_eq!(paired(&files, "messages/fr/de.json"), ["messages/en/de.json"]);
    }

    #[test]
    fn pairs_windows_paths() {
        let parse = |path| CatalogFile::parse(std::path::Path::new(r"C:\project"), path, "{}".into()).unwrap();
        let files = [parse(r"api\en\common.json"), parse(r"web\en\common.json"), parse(r"web\fr\common.json")];
        let sources = References::new(&files, "en").files_of(&files[2]).unwrap();
        assert_eq!(sources.iter().map(|file| file.relative.as_str()).collect::<Vec<_>>(), ["web/en/common.json"]);
    }

    #[test]
    fn refuses_to_guess_between_several_catalogs() {
        let files = ["messages/admin/fr.json", "messages/mobile/en.json", "messages/web/en.json"];
        let error = sources(&files, "messages/admin/fr.json", "fr").unwrap_err();
        for path in ["messages/admin/fr.json", "messages/admin/en.json", "messages/mobile/en.json", "messages/web/en.json"] {
            assert!(error.contains(path), "{path} is not in: {error}");
        }
    }

    #[test]
    fn finds_the_keys_that_merging_confuses() {
        let parse = |path, text: &str| CatalogFile::parse(std::path::Path::new("/p"), path, text.into()).unwrap();
        let files = [
            parse("mobile/en.json", r#"{"title":"Scan","ok":"OK"}"#),
            parse("web/en.json", r#"{"title":"Home","ok":"OK"}"#),
            parse("web/fr.json", r#"{"title":"Page"}"#),
        ];
        assert_eq!(
            key_conflicts(&files),
            [KeyConflict { language: "en".into(), key: "title".into(), files: vec!["mobile/en.json".into(), "web/en.json".into()] }]
        );
    }
}
