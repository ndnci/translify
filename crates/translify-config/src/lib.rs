//! Translify's configuration: `.translify/config.yml`, the project's environment variables,
//! and the conversion of Translify 1 configurations.

pub mod env;
pub mod legacy;
mod load;
pub mod model;

pub use load::{DIR, Error, FILE, Location, Problem, SCHEMA_URL, find_root, load, parse, render, validate};
pub use model::*;

/// The JSON Schema of `.translify/config.yml`.
pub fn schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Config)).unwrap_or_default()
}

/// The JSON Schema as published at [`SCHEMA_URL`]: indented, with a final newline.
pub fn schema_text() -> String {
    serde_json::to_string_pretty(&schema()).unwrap_or_default() + "\n"
}

#[cfg(test)]
mod tests {
    /// The schema published with the documentation (`apps/docs/public/schema/config.json`)
    /// matches the code. Run with `UPDATE_SCHEMA=1` to rewrite it.
    #[test]
    fn the_published_schema_is_current() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/docs/public/schema/config.json");
        let text = super::schema_text();
        if std::env::var_os("UPDATE_SCHEMA").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
        } else {
            let published = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(published == text, "{} is out of date: run `UPDATE_SCHEMA=1 cargo test -p translify-config`", path.display());
        }
    }
}
