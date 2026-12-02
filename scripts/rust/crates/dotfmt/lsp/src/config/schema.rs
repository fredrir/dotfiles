use std::collections::BTreeMap;
use std::sync::OnceLock;

use dotfmt_core::language::Language;
use serde::Deserialize;
use serde_json::Value;

use super::syntax::{EXCLUDED_FILES, Files, INCLUDED_FILES};

const SOURCE: &str = include_str!("../../../../../../node/packages/dotfmt/schema.json");

pub type Options = BTreeMap<String, Spec>;

#[derive(Debug, Deserialize)]
pub struct Schema {
    global: Options,
    files: Options,
    common: Options,
    languages: BTreeMap<String, Options>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Type {
    Boolean,
    Integer,
    String,
    Array,
}

#[derive(Debug, Deserialize)]
pub struct Spec {
    #[serde(rename = "type")]
    pub kind: Type,
    #[serde(default, rename = "enum")]
    values: Vec<Value>,
    pub minimum: Option<i64>,
    pub maximum: Option<i64>,
    default: Option<Value>,
    #[serde(rename = "defaultDescription")]
    pub default_description: Option<String>,
    pub description: String,
}

impl Spec {
    pub fn values(&self) -> Vec<String> {
        if !self.values.is_empty() {
            return self.values.iter().map(scalar).collect();
        }
        match self.kind {
            Type::Boolean => vec!["true".into(), "false".into()],
            _ => Vec::new(),
        }
    }

    pub fn default(&self) -> Option<String> {
        self.default.as_ref().map(scalar)
    }

    pub fn summary(&self) -> String {
        let values = self.values();
        match self.kind {
            Type::Boolean => "boolean".into(),
            Type::Array => "list".into(),
            _ if !values.is_empty() => values.join(" | "),
            Type::Integer => match (self.minimum, self.maximum) {
                (Some(minimum), Some(maximum)) => format!("integer {minimum}..{maximum}"),
                (Some(minimum), None) => format!("integer >= {minimum}"),
                (None, Some(maximum)) => format!("integer <= {maximum}"),
                (None, None) => "integer".into(),
            },
            Type::String => "string".into(),
        }
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

pub fn schema() -> &'static Schema {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SOURCE).expect("embedded schema.json parses"))
}

impl Schema {
    pub fn global(&self) -> &Options {
        &self.global
    }

    pub fn language(&self, language: Language) -> impl Iterator<Item = (&str, &Spec)> {
        self.common
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "include" | "exclude"))
            .chain(self.languages.get(language.name()).into_iter().flatten())
            .map(|(key, spec)| (key.as_str(), spec))
    }

    pub fn setting(&self, language: Option<Language>, key: &str) -> Option<&Spec> {
        match language {
            None => self.global.get(key),
            Some(language) => self
                .language(language)
                .find_map(|(name, spec)| (name == key).then_some(spec)),
        }
    }

    pub fn files(&self, files: Files, language: bool) -> Option<&Spec> {
        match (language, files) {
            (false, Files::Included) => self.files.get(INCLUDED_FILES),
            (false, Files::Excluded) => self.files.get(EXCLUDED_FILES),
            (true, Files::Included) => self.common.get("include"),
            (true, Files::Excluded) => self.common.get("exclude"),
        }
    }
}
