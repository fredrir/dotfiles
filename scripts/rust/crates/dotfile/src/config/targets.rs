use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use dotfile_lang::{Block, Node, edit};
use workstation::blocks;

use super::validate_relative;
use crate::context::Context;

pub const FILE: &str = "config/target.dotfile";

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
        for entry in blocks::parse(text)? {
            entry.flat()?;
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
    let entry = format!(
        "{} = {}",
        blocks::key(&rule.path),
        blocks::value(&rule.destination)
    );
    let nodes = blocks::tree(text)?;
    if let Some(block) = nodes
        .iter()
        .rfind(|node| node.name.text == host)
        .and_then(Node::block)
    {
        return Ok(edit::append(text, block, &entry));
    }
    let gap = match text {
        "" => "",
        text if text.ends_with("\n\n") => "",
        text if text.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    let header = format!("{host} {{");
    let end = if text.is_empty() || text.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    Ok(format!(
        "{text}{gap}{}\n  {entry}\n}}{end}",
        header.trim_start()
    ))
}

pub fn remove(text: &str, path: &str) -> Result<String, String> {
    let nodes = blocks::tree(text)?;
    let dropped = nodes
        .iter()
        .filter_map(Node::block)
        .flat_map(|Block { nodes, .. }| nodes)
        .filter(|node| node.value().is_some() && covers(path, &node.name.text))
        .map(|node| edit::removal(text, &node.span))
        .collect::<Vec<_>>();
    let mut text = text.to_string();
    for span in dropped.into_iter().rev() {
        text.replace_range(span, "");
    }
    Ok(text)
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

fn expand_home(context: &Context, value: &str) -> PathBuf {
    value.strip_prefix('~').map_or_else(
        || PathBuf::from(value),
        |suffix| context.home.join(suffix.trim_start_matches('/')),
    )
}

#[cfg(test)]
#[path = "../../tests/unit/config/targets_tests.rs"]
mod tests;
