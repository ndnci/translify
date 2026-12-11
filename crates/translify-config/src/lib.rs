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
