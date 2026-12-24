pub mod blocks;
pub mod platform;
pub mod targets;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::context::Context;
use targets::Targets;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PackageKind {
    Link,
    NoLink,
    Secret,
    System,
}

#[derive(Clone, Debug)]
pub struct Package {
    pub kind: PackageKind,
    pub directory: PathBuf,
    pub name: String,
    pub package: String,
}

#[derive(Clone, Debug)]
pub struct Configuration {
    pub targets: BTreeMap<String, PathBuf>,
    pub declared: Targets,
    pub groups: Vec<String>,
    pub packages: Vec<Package>,
}

impl Configuration {
    pub fn load(context: &Context, host: Option<&str>) -> Result<Self, String> {
        let declared = Targets::load(context)?;
        let groups = declared.groups(host);
        let mut packages = collect_packages(context, &groups)?;
        packages.sort_by_key(|package| {
            let group = package.name.rsplit_once('/').map_or("", |(group, _)| group);
            declared.is_layered(host, group, &package.name)
        });
        Ok(Self {
            targets: declared.resolve(context, host),
            declared,
            groups,
            packages,
        })
    }

    pub fn current(context: &Context) -> Result<Self, String> {
        Self::load(context, crate::hosts::resolve(context, None)?.as_deref())
    }

    pub fn map_destination(&self, full: &str) -> Option<PathBuf> {
        targets::destination(&self.targets, full)
    }

    pub fn unmapped(&self, full: &str) -> String {
        let owners = self.declared.owners(full);
        if owners.is_empty() {
            format!(
                "no target declared for {full}; add a rule to {}",
                targets::FILE
            )
        } else {
            format!("{full} belongs to {}, not this machine", owners.join(", "))
        }
    }

    pub fn has_target_under(&self, prefix: &str) -> bool {
        self.targets.keys().any(|key| {
            key.strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }
}

pub fn never_fold(context: &Context, path: &Path) -> bool {
    [
        context.home.clone(),
        context.external_config.clone(),
        context.home.join(".local"),
        context.home.join(".local/share"),
        context.home.join(".local/bin"),
        context.home.join("dotfiles/.bin"),
        context.external_config.join("systemd"),
        context.external_config.join("systemd/user"),
    ]
    .iter()
    .any(|protected| protected == path)
}

pub fn read_list(path: &Path) -> Result<Vec<String>, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    text.lines()
        .enumerate()
        .filter_map(|(offset, line)| {
            let name = line.split('#').next().unwrap_or_default().trim();
            (!name.is_empty()).then_some((offset, name))
        })
        .map(|(offset, name)| {
            validate_relative(name)
                .map_err(|e| format!("{}:{}: {e}", path.display(), offset + 1))?;
            Ok(name.to_string())
        })
        .collect()
}

pub fn collect_packages(context: &Context, groups: &[String]) -> Result<Vec<Package>, String> {
    let mut packages = Vec::new();
    for group in groups {
        let group_directory = context.root.join(group);
        for directory in sorted_directories(&group_directory)? {
            let package = directory
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .ok_or_else(|| {
                    format!(
                        "package directory name is not valid UTF-8: {}",
                        directory.display()
                    )
                })?;
            let kind = if marker_exists(&directory.join(".nolink"))? {
                PackageKind::NoLink
            } else if marker_exists(&directory.join(".secret"))? {
                PackageKind::Secret
            } else if marker_exists(&directory.join(".system"))? {
                PackageKind::System
            } else {
                PackageKind::Link
            };
            packages.push(Package {
                kind,
                directory,
                name: format!("{group}/{package}"),
                package,
            });
        }
    }
    Ok(packages)
}

pub fn sorted_directories(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("read {}: {error}", directory.display())),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("read {}: {error}", directory.display()))?;
        let path = entry.path();
        let metadata =
            fs::metadata(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
        if metadata.is_dir() {
            found.push(path);
        }
    }
    found.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    Ok(found)
}

fn marker_exists(path: &Path) -> Result<bool, String> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

pub fn validate_relative(value: &str) -> Result<(), String> {
    use std::path::Component;
    if value.is_empty()
        || value.contains(['\\', '\0', '\n', '\r'])
        || Path::new(value)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(format!("invalid repository path: {value:?}"));
    }
    Ok(())
}
