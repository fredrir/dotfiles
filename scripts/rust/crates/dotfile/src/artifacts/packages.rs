use std::collections::BTreeSet;

pub use crate::config::sorted_directories as directories;
use crate::config::targets::Targets;
use crate::context::Context;

pub const DEFAULT_GROUPS: &[&str] = &[
    "shared",
    "linux/common",
    "linux/arch",
    "linux/kde",
    "linux/hyprland",
    "macos",
];

pub fn package_groups(context: &Context) -> Result<Vec<String>, String> {
    let mut seen = BTreeSet::new();
    Ok(DEFAULT_GROUPS
        .iter()
        .map(|group| (*group).to_string())
        .chain(Targets::load(context)?.all_groups())
        .filter(|group| seen.insert(group.clone()))
        .collect())
}

pub fn validate_packages(context: &Context, groups: &[String]) -> Result<(), String> {
    for group in groups {
        for package in directories(&context.root.join(group))? {
            let name = package
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    format!(
                        "package directory name is not valid UTF-8: {}",
                        package.display()
                    )
                })?;
            validate_package(name).map_err(|_| {
                format!("package directory has an unsupported name: {group}/{name}")
            })?;
        }
    }
    Ok(())
}

pub fn validate_group(group: &str) -> Result<(), String> {
    crate::config::validate_relative(group)?;
    if group.is_empty() {
        return Err("empty group".to_string());
    }
    if group
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || "._/-".contains(character))
    {
        Ok(())
    } else {
        Err(format!("invalid group: {group}"))
    }
}

pub fn validate_package(package: &str) -> Result<(), String> {
    crate::config::validate_relative(package)?;
    if package.is_empty() {
        return Err("empty package".to_string());
    }
    if package
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || "._+@-".contains(character))
    {
        Ok(())
    } else {
        Err(format!("invalid package: {package}"))
    }
}
