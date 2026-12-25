use std::collections::BTreeMap;

use super::report::Manager;
use crate::config::blocks::{self, Comments, Node};

pub const FILE: &str = "requirement.dotfile";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Package,
    Font,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    pub kind: Kind,
    pub name: String,
    pub package: String,
    pub manager: Option<Manager>,
    pub optional: bool,
}

#[derive(Clone, Copy)]
struct Scope {
    active: bool,
    kind: Kind,
    manager: Option<Manager>,
    optional: bool,
}

struct Resolver {
    native: Option<Manager>,
    found: BTreeMap<(Kind, String), Requirement>,
}

pub fn resolve(
    text: &str,
    profiles: &[String],
    native: Option<Manager>,
) -> Result<Vec<Requirement>, String> {
    let mut resolver = Resolver {
        native,
        found: BTreeMap::new(),
    };
    for block in blocks::parse_tree(text, Comments::Inline)? {
        let name = block.text.as_str();
        if keyword(name) {
            return Err(format!(
                "line {}: '{name}' needs an enclosing {{ }} or <profile> {{ }} block",
                block.number
            ));
        }
        if !name.is_empty() && !sysinfo::inventory::valid_name(name) {
            return Err(format!(
                "line {}: invalid profile name: {name}",
                block.number
            ));
        }
        let scope = Scope {
            active: name.is_empty() || profiles.iter().any(|profile| profile == name),
            kind: Kind::Package,
            manager: None,
            optional: false,
        };
        resolver.walk(block.children.as_deref().unwrap_or_default(), scope)?;
    }
    Ok(resolver.found.into_values().collect())
}

fn keyword(name: &str) -> bool {
    matches!(name, "optional" | "font") || Manager::parse(name).is_some()
}

fn valid_package(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._+@-".contains(character))
}

impl Resolver {
    fn walk(&mut self, nodes: &[Node], scope: Scope) -> Result<(), String> {
        for node in nodes {
            let name = node.text.as_str();
            let Some(children) = &node.children else {
                self.entry(node, scope)?;
                continue;
            };
            if name == "optional" {
                self.walk(
                    children,
                    Scope {
                        optional: true,
                        ..scope
                    },
                )?;
            } else if name == "font" {
                self.walk(
                    children,
                    Scope {
                        kind: Kind::Font,
                        ..scope
                    },
                )?;
            } else if let Some(manager) = Manager::parse(name) {
                self.walk(
                    children,
                    Scope {
                        manager: Some(manager),
                        ..scope
                    },
                )?;
            } else {
                self.mapped(node, children, scope)?;
            }
        }
        Ok(())
    }

    fn entry(&mut self, node: &Node, scope: Scope) -> Result<(), String> {
        let (name, package) = match scope.kind {
            Kind::Font => node.split(),
            Kind::Package if node.text.contains('=') => {
                return Err(format!(
                    "line {}: a package is a bare name; to rename it per manager write {} {{ <manager> = <package> }}",
                    node.number,
                    node.split().0
                ));
            }
            Kind::Package => (node.text.as_str(), node.text.as_str()),
        };
        self.named(node, name, scope)?;
        if !package.is_empty() && !valid_package(package) {
            return Err(format!(
                "line {}: invalid package name: {package}",
                node.number
            ));
        }
        let explicit = !package.is_empty() && (scope.kind == Kind::Font || scope.manager.is_some());
        let chosen = explicit.then(|| (scope.manager.or(self.native), package));
        self.record(name, scope, chosen);
        Ok(())
    }

    fn mapped(&mut self, node: &Node, pairs: &[Node], scope: Scope) -> Result<(), String> {
        let name = node.text.as_str();
        self.named(node, name, scope)?;
        if scope.manager.is_some() {
            return Err(format!(
                "line {}: '{name}' maps managers to packages, so it cannot sit inside a manager block",
                node.number
            ));
        }
        let mut chosen = None;
        for pair in pairs {
            let (tag, package) = pair.split();
            let manager = Manager::parse(tag)
                .filter(|_| pair.children.is_none() && valid_package(package))
                .ok_or_else(|| {
                    format!(
                        "line {}: expected <manager> = <package> inside '{name}'",
                        pair.number
                    )
                })?;
            if chosen.is_none() && manager.serves(self.native) {
                chosen = Some((Some(manager), package));
            }
        }
        self.record(name, scope, chosen);
        Ok(())
    }

    fn named(&self, node: &Node, name: &str, scope: Scope) -> Result<(), String> {
        let (valid, kind) = match scope.kind {
            Kind::Package => (valid_package(name), "package"),
            Kind::Font => (!name.is_empty(), "font"),
        };
        if valid {
            Ok(())
        } else {
            Err(format!(
                "line {}: invalid {kind} name: {name}",
                node.number
            ))
        }
    }

    fn record(&mut self, name: &str, scope: Scope, chosen: Option<(Option<Manager>, &str)>) {
        if !scope.active
            || scope
                .manager
                .is_some_and(|manager| !manager.serves(self.native))
        {
            return;
        }
        let requirement = self
            .found
            .entry((scope.kind, name.to_string()))
            .or_insert_with(|| Requirement {
                kind: scope.kind,
                name: name.to_string(),
                package: match scope.kind {
                    Kind::Package => name.to_string(),
                    Kind::Font => String::new(),
                },
                manager: self.native,
                optional: true,
            });
        requirement.optional &= scope.optional;
        if let Some((manager, package)) = chosen {
            requirement.manager = manager;
            requirement.package = package.to_string();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/doctor/requirements_tests.rs"]
mod tests;
