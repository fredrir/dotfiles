use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use workstation::blocks::{self, Comments, Entry, Syntax};

use super::validate_relative;
use crate::context::Context;

pub const FILE: &str = "config/targets.dotfile";

#[derive(Clone, Debug, Default)]
pub struct Targets {
    shared: Vec<(String, String)>,
    hosts: BTreeMap<String, Vec<(String, String)>>,
}

impl Targets {
    pub fn load(context: &Context) -> Result<Self, String> {
        let text = match fs::read_to_string(&context.targets_file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(format!("read {}: {error}", context.targets_file.display()));
            }
        };
        let known = crate::hosts::names(context)?;
        Self::parse(&text, &known)
            .map_err(|error| format!("{}: {error}", context.targets_file.display()))
    }

    pub fn parse(text: &str, known: &[String]) -> Result<Self, String> {
        let mut targets = Self::default();
        for entry in entries(text)? {
            let rules = if entry.block.is_empty() {
                &mut targets.shared
            } else if known.contains(&entry.block) {
                targets.hosts.entry(entry.block.clone()).or_default()
            } else {
                return Err(format!(
                    "line {}: {}",
                    entry.number,
                    crate::hosts::unknown(&entry.block, known)
                ));
            };
            if entry.opens {
                continue;
            }
            let (path, destination) = entry.split();
            if destination.is_empty() {
                return Err(format!(
                    "line {}: expected <path> = <destination>",
                    entry.number
                ));
            }
            validate_relative(path).map_err(|error| format!("line {}: {error}", entry.number))?;
            rules.push((path.to_string(), destination.to_string()));
        }
        Ok(targets)
    }

    pub fn resolve(&self, context: &Context, host: Option<&str>) -> BTreeMap<String, PathBuf> {
        self.shared
            .iter()
            .chain(self.host(host))
            .map(|(path, destination)| (path.clone(), expand_home(context, destination)))
            .collect()
    }

    pub fn groups(&self, host: Option<&str>) -> Vec<String> {
        groups(self.shared.iter().chain(self.host(host)))
    }

    pub fn all_groups(&self) -> Vec<String> {
        groups(self.shared.iter().chain(self.hosts.values().flatten()))
    }

    pub fn is_layered(&self, host: Option<&str>, group: &str, package: &str) -> bool {
        !self.shared.iter().any(|(path, _)| group_of(path) == group)
            || self
                .host(host)
                .iter()
                .any(|(path, _)| covers(path, package) || covers(package, path))
    }

    pub fn owners(&self, path: &str) -> Vec<&str> {
        self.hosts
            .iter()
            .filter(|(_, rules)| rules.iter().any(|(rule, _)| covers(rule, path)))
            .map(|(host, _)| host.as_str())
            .collect()
    }

    fn host(&self, host: Option<&str>) -> &[(String, String)] {
        host.and_then(|host| self.hosts.get(host))
            .map_or(&[], Vec::as_slice)
    }
}

pub struct Rule {
    pub path: String,
    pub destination: String,
}

impl Rule {
    pub fn new(path: impl Into<String>, destination: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            destination: destination.into(),
        }
    }
}

pub struct Addition {
    host: Option<String>,
    rule: Rule,
}

impl Addition {
    pub fn plan(
        context: &Context,
        group: &str,
        path: &str,
        live: &Path,
        preferred: Rule,
    ) -> Result<Option<Self>, String> {
        let host = if group == "shared" {
            None
        } else {
            Some(crate::hosts::resolve(context, None)?.ok_or_else(|| {
                format!(
                    "cannot map {group} here: this machine is not in {}",
                    crate::hosts::FILE
                )
            })?)
        };
        let targets = Targets::load(context)?.resolve(context, host.as_deref());
        if destination(&targets, path).as_deref() == Some(live) {
            return Ok(None);
        }
        let taken = preferred.path != path
            && fs::symlink_metadata(context.root.join(&preferred.path)).is_ok();
        Ok(Some(Self {
            host,
            rule: if taken {
                Rule::new(path, tilde(context, live))
            } else {
                preferred
            },
        }))
    }

    pub fn apply(&self, context: &Context) -> Result<String, String> {
        let text = fs::read_to_string(&context.targets_file)
            .map_err(|error| format!("read {}: {error}", context.targets_file.display()))?;
        insert(&text, self.host.as_deref(), &self.rule)
            .map_err(|error| format!("{}: {error}", context.targets_file.display()))
    }
}

pub fn insert(text: &str, host: Option<&str>, rule: &Rule) -> Result<String, String> {
    let host = host.unwrap_or_default();
    let line = format!("  {} = {}", rule.path, rule.destination);
    let mut lines = text.lines().map(str::to_string).collect::<Vec<_>>();
    let open = entries(text)?
        .into_iter()
        .rfind(|entry| entry.opens && entry.block == host)
        .map(|entry| entry.number);
    if let Some(open) = open {
        let header = lines[open - 1].trim_end();
        if let Some(header) = header.strip_suffix('}') {
            lines[open - 1] = header.to_string();
            lines.splice(open..open, [line, "}".to_string()]);
        } else if let Some(length) = lines[open..].iter().position(|line| line.trim() == "}") {
            lines.insert(open + length, line);
        }
    } else {
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.extend([
            format!("{host} {{").trim_start().to_string(),
            line,
            "}".to_string(),
        ]);
    }
    Ok(joined(&lines, text))
}

pub fn remove(text: &str, path: &str) -> Result<String, String> {
    let dropped = entries(text)?
        .into_iter()
        .filter(|entry| !entry.opens && covers(path, entry.split().0))
        .map(|entry| entry.number)
        .collect::<Vec<_>>();
    let lines = text
        .lines()
        .enumerate()
        .filter(|(offset, _)| !dropped.contains(&(offset + 1)))
        .map(|(_, line)| line.to_string())
        .collect::<Vec<_>>();
    Ok(joined(&lines, text))
}

pub fn destination(targets: &BTreeMap<String, PathBuf>, path: &str) -> Option<PathBuf> {
    let (rule, target) = targets
        .iter()
        .filter(|(rule, _)| covers(rule, path))
        .max_by_key(|(rule, _)| rule.len())?;
    Some(if path == rule {
        target.clone()
    } else {
        target.join(&path[rule.len() + 1..])
    })
}

pub fn covers(rule: &str, path: &str) -> bool {
    path.strip_prefix(rule)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub fn tilde(context: &Context, path: &Path) -> String {
    path.strip_prefix(&context.home).map_or_else(
        |_| path.display().to_string(),
        |relative| format!("~/{}", relative.display()),
    )
}

pub fn group_of(path: &str) -> &str {
    let depth = if path.starts_with("linux/") { 2 } else { 1 };
    path.match_indices('/')
        .nth(depth - 1)
        .map_or(path, |(end, _)| &path[..end])
}

fn groups<'a>(rules: impl Iterator<Item = &'a (String, String)>) -> Vec<String> {
    let mut groups = Vec::<String>::new();
    for (path, _) in rules {
        let group = group_of(path);
        if !groups.iter().any(|known| known == group) {
            groups.push(group.to_string());
        }
    }
    groups
}

fn entries(text: &str) -> Result<Vec<Entry>, String> {
    blocks::parse_with(
        text,
        Syntax {
            comments: Comments::Lines,
            unnamed: true,
            sections: false,
        },
    )
}

fn joined(lines: &[String], original: &str) -> String {
    let mut text = lines.join("\n");
    if original.is_empty() || original.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn expand_home(context: &Context, value: &str) -> PathBuf {
    value.strip_prefix('~').map_or_else(
        || PathBuf::from(value),
        |suffix| context.home.join(suffix.trim_start_matches('/')),
    )
}

#[cfg(test)]
#[path = "../../tests/unit/config/targets_tests.rs"]
mod tests;
