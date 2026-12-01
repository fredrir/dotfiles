use std::path::Path;

use globset::{Glob, GlobMatcher};
use serde_json::Value;

use crate::settings::Settings;

const EXTENSIONS: &[(&str, &str)] = &[
    ("ts", "typescript"),
    ("mts", "typescript"),
    ("cts", "typescript"),
    ("tsx", "typescriptreact"),
    ("js", "javascript"),
    ("mjs", "javascript"),
    ("cjs", "javascript"),
    ("jsx", "javascriptreact"),
    ("json", "json"),
    ("jsonc", "jsonc"),
    ("css", "css"),
    ("graphql", "graphql"),
    ("gql", "graphql"),
    ("rs", "rust"),
    ("go", "go"),
    ("py", "python"),
    ("pyi", "python"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("toml", "toml"),
    ("lua", "lua"),
];

const NAMES: &[(&str, &str)] = &[
    ("tsconfig.json", "jsonc"),
    ("jsconfig.json", "jsonc"),
    (".oxlintrc.json", "jsonc"),
    ("biome.json", "json"),
    ("Cargo.lock", "toml"),
    ("uv.lock", "toml"),
];

pub fn detect(path: &Path, settings: &Settings) -> Option<String> {
    associated(path, settings.get("files.associations", "")).or_else(|| builtin(path))
}

fn associated(path: &Path, associations: Option<&Value>) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let full = path.to_str()?;
    associations?
        .as_object()?
        .iter()
        .filter_map(|(pattern, language)| Some((matcher(pattern)?, pattern, language.as_str()?)))
        .filter(|(matcher, pattern, _)| {
            if pattern.contains('/') {
                matcher.is_match(full)
            } else {
                matcher.is_match(name)
            }
        })
        .max_by_key(|(_, pattern, _)| pattern.len())
        .map(|(_, _, language)| language.to_owned())
}

fn matcher(pattern: &str) -> Option<GlobMatcher> {
    let anchored =
        if pattern.contains('/') && !pattern.starts_with('/') && !pattern.starts_with("**") {
            format!("**/{pattern}")
        } else {
            pattern.to_owned()
        };
    Glob::new(&anchored).ok().map(|glob| glob.compile_matcher())
}

fn builtin(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    NAMES
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .or_else(|| {
            let extension = path.extension()?.to_str()?;
            EXTENSIONS
                .iter()
                .find(|(candidate, _)| *candidate == extension)
        })
        .map(|(_, language)| (*language).to_owned())
}

#[cfg(test)]
#[path = "../tests/unit/language_tests.rs"]
mod tests;
