use super::{Result, emitters::Target, model::Repository};
use crate::hosts::FILE;
use dotfile_lang::{Block, edit};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
use workstation::blocks;

const DEFAULT: &str = "theme";
const FALLBACK_GROUP: &str = "shared";

#[derive(Clone, Debug)]
pub struct Selection {
    pub theme: String,
    pub scopes: BTreeMap<String, String>,
}
pub fn group(path: &str) -> String {
    let mut p = path.split('/');
    let first = p.next().unwrap_or("");
    if first == "linux" {
        format!("linux/{}", p.next().unwrap_or(""))
    } else {
        first.into()
    }
}
pub fn package(path: &str) -> String {
    path.get(group(path).len() + 1..)
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("")
        .into()
}
pub fn inventory(targets: &[Target]) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for target in targets {
        map.entry(group(&target.path))
            .or_default()
            .insert(package(&target.path));
    }
    map.into_iter()
        .map(|(g, p)| (g, p.into_iter().collect()))
        .collect()
}
impl Selection {
    pub fn load(repo: &Repository, targets: &[Target]) -> Result<Self> {
        let source =
            fs::read_to_string(repo.root.join(FILE)).map_err(|e| format!("{FILE}: {e}"))?;
        Self::parse(repo, targets, &source)
    }
    pub fn parse(repo: &Repository, targets: &[Target], source: &str) -> Result<Self> {
        let entries = blocks::parse(source).map_err(|e| format!("{FILE} {e}"))?;
        let mut theme = None;
        let mut scopes = BTreeMap::new();
        let mut errors = Vec::new();
        let mut opened = false;
        for entry in entries {
            let number = entry.number;
            let (key, value) = entry.split();
            if !entry.block.is_empty() {
                if entry.section.is_empty() && key == DEFAULT && !entry.opens {
                    errors.push(format!(
                        "line {number}: '{}' cannot set a theme, generated files are the same on every host",
                        entry.block
                    ));
                }
                continue;
            }
            if !entry.section.is_empty() {
                if entry.opens {
                    errors.push(format!(
                        "line {number}: the unnamed block has no '{}' section",
                        entry.section
                    ));
                }
                continue;
            }
            if entry.opens {
                if opened {
                    errors.push(format!("line {number}: only one unnamed block is allowed"));
                }
                opened = true;
                continue;
            }
            if value.is_empty() {
                errors.push(format!("line {number}: '{key}' has no profile"));
            } else if !repo.themes.contains_key(value) {
                errors.push(format!("line {number}: unknown profile '{value}'"));
            } else if key == DEFAULT {
                theme = Some(value.to_string());
            } else {
                match scope(key, targets) {
                    Ok(Scope::Named(name)) => {
                        scopes.insert(name, value.to_string());
                    }
                    Ok(_) => errors.push(format!("line {number}: '{key}' is set by '{DEFAULT}'")),
                    Err(error) => errors.push(format!("line {number}: {error}")),
                }
            }
        }
        if theme.is_none() && errors.is_empty() {
            errors.push(format!("the unnamed block must set '{DEFAULT}'"));
        }
        match theme {
            Some(theme) if errors.is_empty() => Ok(Self { theme, scopes }),
            _ => Err(format!("{FILE} is not usable:\n  {}", errors.join("\n  "))),
        }
    }
    pub fn default(&self) -> &str {
        &self.theme
    }
    pub fn group(&self, group: &str) -> &str {
        self.scopes.get(group).unwrap_or(&self.theme)
    }
    pub fn package(&self, group: &str, package: &str) -> &str {
        self.scopes
            .get(&format!("{group}/{package}"))
            .map_or_else(|| self.group(group), String::as_str)
    }
    pub fn for_path(&self, path: &str) -> &str {
        self.package(&group(path), &package(path))
    }
    pub fn scope_of(&self, path: &str) -> String {
        let group = group(path);
        let scope = format!("{group}/{}", package(path));
        if self.scopes.contains_key(&scope) {
            scope
        } else {
            group
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Default,
    Named(String),
}
impl Scope {
    fn key(&self) -> &str {
        match self {
            Self::Global | Self::Default => DEFAULT,
            Self::Named(name) => name,
        }
    }
    pub fn label(&self) -> &str {
        match self {
            Self::Global => "global",
            Self::Default => FALLBACK_GROUP,
            Self::Named(name) => name,
        }
    }
}
pub fn scope(scope: &str, targets: &[Target]) -> Result<Scope> {
    let scope = scope.trim_matches('/');
    if scope == "global" {
        return Ok(Scope::Global);
    }
    if scope == FALLBACK_GROUP {
        return Ok(Scope::Default);
    }
    let inventory = inventory(targets);
    let package = scope.rsplit_once('/').is_some_and(|(group, package)| {
        inventory
            .get(group)
            .is_some_and(|packages| packages.iter().any(|name| name == package))
    });
    if package || inventory.contains_key(scope) {
        return Ok(Scope::Named(scope.into()));
    }
    Err(format!(
        "nothing generated is scoped to '{scope}' (groups: {})",
        inventory.keys().cloned().collect::<Vec<_>>().join(", ")
    ))
}
fn unnamed(source: &str) -> Option<Block> {
    blocks::tree(source)
        .ok()?
        .iter()
        .find(|node| node.name.text.is_empty())?
        .block()
        .cloned()
}
pub fn switched(source: &str, selection: &Selection, scope: &Scope, profile: &str) -> String {
    let Some(block) = unnamed(source) else {
        return source.to_string();
    };
    let entry = format!("{} = {}", blocks::key(scope.key()), blocks::value(profile));
    let mut found = false;
    let mut edits = Vec::new();
    for node in &block.nodes {
        let Some(value) = node.value() else {
            continue;
        };
        if node.name.text == scope.key() {
            found = true;
            if value.text.is_empty() {
                edits.push((node.span.clone(), entry.clone()));
            } else if value.text != profile {
                edits.push((value.span.clone(), blocks::value(profile)));
            }
        } else if *scope == Scope::Global && selection.scopes.contains_key(&node.name.text) {
            edits.push((edit::removal(source, &node.span), String::new()));
        }
    }
    let mut text = if found {
        source.to_string()
    } else {
        edit::append(source, &block, &entry)
    };
    for (span, replacement) in edits.into_iter().rev() {
        text.replace_range(span, &replacement);
    }
    text
}
