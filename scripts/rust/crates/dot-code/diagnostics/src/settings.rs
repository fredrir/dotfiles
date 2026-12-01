use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

#[derive(Clone, Debug, Default)]
pub struct Settings {
    global: Value,
    languages: BTreeMap<String, Value>,
    flat_languages: BTreeMap<String, Map<String, Value>>,
}

impl Settings {
    pub fn layer(&mut self, flat: &Map<String, Value>) {
        for (key, value) in flat {
            match language_keys(key) {
                Some(languages) => {
                    let Some(overrides) = value.as_object() else {
                        continue;
                    };
                    for language in languages {
                        let flat = self.flat_languages.entry(language.to_owned()).or_default();
                        flat.extend(
                            overrides
                                .iter()
                                .map(|(key, value)| (key.clone(), value.clone())),
                        );
                        let tree = self
                            .languages
                            .entry(language.to_owned())
                            .or_insert_with(|| Value::Object(Map::new()));
                        for (key, value) in overrides {
                            insert(tree, key, value.clone());
                        }
                    }
                }
                None => insert(&mut self.global, key, value.clone()),
            }
        }
    }

    pub fn layer_file(&mut self, path: &Path) {
        if let Some(flat) = read_jsonc(path).as_ref().and_then(Value::as_object) {
            self.layer(flat);
        }
    }

    pub fn get(&self, key: &str, language: &str) -> Option<&Value> {
        self.languages
            .get(language)
            .and_then(|tree| lookup(tree, key))
            .or_else(|| lookup(&self.global, key))
    }

    pub fn bool(&self, key: &str, language: &str) -> Option<bool> {
        self.get(key, language).and_then(Value::as_bool)
    }

    pub fn string(&self, key: &str, language: &str) -> Option<&str> {
        self.get(key, language)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    }

    pub fn section(&self, key: &str, language: &str) -> Value {
        let mut merged = lookup(&self.global, key).cloned().unwrap_or(Value::Null);
        if let Some(overrides) = self
            .languages
            .get(language)
            .and_then(|tree| lookup(tree, key))
        {
            merge(&mut merged, overrides.clone());
        }
        merged
    }

    pub fn whole(&self, language: &str) -> Value {
        let mut merged = self.global.clone();
        if let Some(overrides) = self.languages.get(language) {
            merge(&mut merged, overrides.clone());
        }
        merged
    }

    pub fn language_flat(&self, language: &str) -> Value {
        Value::Object(
            self.flat_languages
                .get(language)
                .cloned()
                .unwrap_or_default(),
        )
    }
}

pub fn read_jsonc(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    jsonc_parser::parse_to_serde_value(&text, &Default::default()).ok()
}

fn language_keys(key: &str) -> Option<Vec<&str>> {
    let inner = key.strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.split("][").collect())
}

fn insert(tree: &mut Value, key: &str, value: Value) {
    let mut node = tree;
    let mut parts = key.split('.').peekable();
    while let Some(part) = parts.next() {
        if !node.is_object() {
            *node = Value::Object(Map::new());
        }
        let Value::Object(object) = node else {
            return;
        };
        if parts.peek().is_none() {
            match object.get_mut(part) {
                Some(existing) => merge(existing, value),
                None => {
                    object.insert(part.to_owned(), value);
                }
            }
            return;
        }
        node = object
            .entry(part.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
    }
}

fn merge(target: &mut Value, source: Value) {
    match (target, source) {
        (Value::Object(target), Value::Object(source)) => {
            for (key, value) in source {
                match target.get_mut(&key) {
                    Some(existing) => merge(existing, value),
                    None => {
                        target.insert(key, value);
                    }
                }
            }
        }
        (target, source) => *target = source,
    }
}

fn lookup<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.')
        .try_fold(tree, |node, part| node.as_object()?.get(part))
}

#[cfg(test)]
#[path = "../tests/unit/settings_tests.rs"]
mod tests;
