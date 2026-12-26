
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use dotfile_lang::Node;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use doc_purge_core::lang;

pub const CONFIG_NAME: &str = "doc-purge.dotfile";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Generated {
    #[default]
    Skip,
    Purge,
}

#[derive(Clone, Debug)]
pub struct LanguageConfig {
    pub enabled: bool,
    pub includes: Option<Arc<Patterns>>,
    pub excludes: Option<Arc<Patterns>>,
}

impl Default for LanguageConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            includes: None,
            excludes: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub glyphs: bool,
    pub docstrings: bool,
    pub first_sentence: bool,
    pub generated: Generated,
    pub respect_gitignore: bool,
    pub languages: BTreeMap<String, LanguageConfig>,
    pub includes: Option<Arc<Patterns>>,
    pub excludes: Option<Arc<Patterns>>,
    pub warnings: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            glyphs: true,
            docstrings: true,
            first_sentence: true,
            generated: Generated::Skip,
            respect_gitignore: true,
            languages: BTreeMap::new(),
            includes: None,
            excludes: None,
            warnings: Vec::new(),
        }
    }
}

impl Config {
    pub fn allows_path(&self, path: &Path) -> bool {
        if self
            .includes
            .as_ref()
            .is_some_and(|patterns| patterns.matches(path, false) != Some(true))
        {
            return false;
        }
        if self
            .excludes
            .as_ref()
            .is_some_and(|patterns| patterns.matches(path, true) == Some(true))
        {
            return false;
        }
        true
    }

    pub fn language_enabled(&self, name: &str, path: &Path) -> bool {
        let Some(language) = self.languages.get(name) else {
            return true;
        };
        if !language.enabled {
            return false;
        }
        if language
            .includes
            .as_ref()
            .is_some_and(|patterns| patterns.matches(path, false) != Some(true))
        {
            return false;
        }
        if language
            .excludes
            .as_ref()
            .is_some_and(|patterns| patterns.matches(path, true) == Some(true))
        {
            return false;
        }
        true
    }
}

#[derive(Debug)]
pub struct Patterns {
    root: PathBuf,
    matcher: Gitignore,
}

impl Patterns {
    fn matches(&self, path: &Path, excluded: bool) -> Option<bool> {
        let mut matched = None;
        for (depth, candidate) in path.ancestors().enumerate() {
            if candidate.parent().is_none() {
                break;
            }
            if candidate == self.root || self.root.starts_with(candidate) {
                continue;
            }
            let result = self.matcher.matched(candidate, depth != 0);
            let found = if result.is_ignore() {
                Some(true)
            } else if result.is_whitelist() {
                Some(false)
            } else {
                None
            };
            if let Some(found) = found {
                if !excluded || found {
                    return Some(found);
                }
                matched = Some(false);
            }
        }
        matched
    }
}

#[derive(Debug)]
pub struct ConfigError {
    pub path: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}

impl ConfigError {
    fn at(path: &Path, line: usize, message: impl Display) -> Self {
        Self {
            path: path.to_path_buf(),
            line: Some(line),
            message: message.to_string(),
        }
    }

    fn io(path: &Path, message: impl Display) -> Self {
        Self {
            path: path.to_path_buf(),
            line: None,
            message: message.to_string(),
        }
    }
}

impl Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(
                formatter,
                "{}:{}: {}",
                self.path.display(),
                line,
                self.message
            ),
            None => write!(formatter, "{}: {}", self.path.display(), self.message),
        }
    }
}

impl std::error::Error for ConfigError {}

pub struct Resolver {
    cwd: PathBuf,
    global: Option<PathBuf>,
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new()
    }
}

impl Resolver {
    pub fn new() -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let global = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|value| !value.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })
            .map(|base| base.join("doc-purge").join(CONFIG_NAME));
        Self { cwd, global }
    }

    pub fn absolute(&self, path: &Path) -> PathBuf {
        absolute(&self.cwd, path)
    }

    pub fn for_path(&self, path: &Path) -> Result<Config, ConfigError> {
        let absolute = self.absolute(path);
        let start = if absolute.is_dir() {
            absolute.as_path()
        } else {
            absolute.parent().unwrap_or(self.cwd.as_path())
        };
        for directory in start.ancestors() {
            let candidate = directory.join(CONFIG_NAME);
            if candidate.is_file() {
                return read(&candidate, directory);
            }
        }
        if let Some(global) = &self.global
            && global.is_file()
        {
            return read(global, &self.cwd);
        }
        Ok(Config::default())
    }
}

fn absolute(cwd: &Path, path: &Path) -> PathBuf {
    let supplied = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let mut normalized = PathBuf::new();
    for component in supplied.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if std::fs::symlink_metadata(&normalized)
                    .is_ok_and(|metadata| metadata.file_type().is_symlink())
                    && let Ok(target) = std::fs::canonicalize(&normalized)
                {
                    normalized = target;
                }
                normalized.pop();
            }
            component => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn read(path: &Path, root: &Path) -> Result<Config, ConfigError> {
    let source = std::fs::read_to_string(path).map_err(|error| ConfigError::io(path, error))?;
    parse(&source, path, root)
}

fn parse(source: &str, path: &Path, root: &Path) -> Result<Config, ConfigError> {
    let nodes = dotfile_lang::parse(source)
        .strict()
        .map_err(|error| ConfigError::at(path, error.line, error.kind))?;
    let reader = Reader { path, root };
    let mut config = Config::default();
    let mut global_seen = false;
    for node in &nodes {
        let name = normalized(node);
        let entries = node.block().map_or(&[][..], |block| &block.nodes);
        match name.as_str() {
            "" => {
                if global_seen {
                    return Err(reader.error(node.line, "duplicate global block"));
                }
                global_seen = true;
                reader.global(entries, &mut config)?;
            }
            "included_files" | "include" => {
                reader.patterns(node.line, "included_files", entries, &mut config.includes)?;
            }
            "excluded_files" | "exclude" => {
                reader.patterns(node.line, "excluded_files", entries, &mut config.excludes)?;
            }
            _ => {
                let key = match lang::for_token(&name) {
                    Some(language) => language.name.to_string(),
                    None => {
                        config.warnings.push(format!(
                            "{}:{}: unknown language '{name}'; the block is kept for when the registry learns it",
                            path.display(),
                            node.line
                        ));
                        name.clone()
                    }
                };
                if config.languages.contains_key(&key) {
                    return Err(reader.error(node.line, format!("duplicate {key} block")));
                }
                let local = reader.language(entries)?;
                config.languages.insert(key, local);
            }
        }
    }
    Ok(config)
}

fn normalized(node: &Node) -> String {
    node.name.text.replace('-', "_")
}

struct Reader<'a> {
    path: &'a Path,
    root: &'a Path,
}

impl Reader<'_> {
    fn error(&self, line: usize, message: impl Display) -> ConfigError {
        ConfigError::at(self.path, line, message)
    }

    fn global(&self, entries: &[Node], config: &mut Config) -> Result<(), ConfigError> {
        let mut seen = BTreeSet::new();
        for node in entries {
            let line = node.line;
            let name = normalized(node);
            if let Some(block) = node.block() {
                match name.as_str() {
                    "included_files" | "include" => {
                        self.patterns(line, "included_files", &block.nodes, &mut config.includes)?;
                    }
                    "excluded_files" | "exclude" => {
                        self.patterns(line, "excluded_files", &block.nodes, &mut config.excludes)?;
                    }
                    _ => return Err(self.error(line, format!("unknown nested block '{name}'"))),
                }
                continue;
            }
            let value = self.setting(node, &name, &mut seen)?;
            match name.as_str() {
                "glyphs" => {
                    let wanted = self.boolean(line, &name, value)?;
                    if !wanted {
                        return Err(self.error(
                            line,
                            "glyphs = false is not applied until core purge options land (wave 2)",
                        ));
                    }
                    config.glyphs = wanted;
                }
                "docstrings" => {
                    let wanted = self.boolean(line, &name, value)?;
                    if !wanted {
                        return Err(self.error(
                            line,
                            "docstrings = false is not applied until core purge options land (wave 2)",
                        ));
                    }
                    config.docstrings = wanted;
                }
                "first_sentence" => {
                    let wanted = self.boolean(line, &name, value)?;
                    if !wanted {
                        return Err(self.error(
                            line,
                            "first_sentence = false (aggressive) is not applied until core purge options land (wave 2)",
                        ));
                    }
                    config.first_sentence = wanted;
                }
                "generated" => {
                    config.generated = match value {
                        "skip" => Generated::Skip,
                        "purge" => Generated::Purge,
                        _ => return Err(self.error(line, "generated must be skip or purge")),
                    };
                }
                "respect_gitignore" => {
                    config.respect_gitignore = self.boolean(line, &name, value)?;
                }
                _ => {
                    return Err(self.error(line, format!("unknown global setting '{name}'")));
                }
            }
        }
        Ok(())
    }

    fn language(&self, entries: &[Node]) -> Result<LanguageConfig, ConfigError> {
        let mut local = LanguageConfig::default();
        let mut seen = BTreeSet::new();
        for node in entries {
            let line = node.line;
            let name = normalized(node);
            if let Some(block) = node.block() {
                match name.as_str() {
                    "included_files" | "include" => {
                        self.patterns(line, "included_files", &block.nodes, &mut local.includes)?;
                    }
                    "excluded_files" | "exclude" => {
                        self.patterns(line, "excluded_files", &block.nodes, &mut local.excludes)?;
                    }
                    _ => return Err(self.error(line, format!("unknown nested block '{name}'"))),
                }
                continue;
            }
            let value = self.setting(node, &name, &mut seen)?;
            match name.as_str() {
                "enabled" => local.enabled = self.boolean(line, &name, value)?,
                "directives" => {
                    return Err(self.error(
                        line,
                        "directives is not applied until core purge options land (wave 2)",
                    ));
                }
                _ => {
                    return Err(self.error(line, format!("unknown language setting '{name}'")));
                }
            }
        }
        Ok(local)
    }

    fn setting<'a>(
        &self,
        node: &'a Node,
        name: &str,
        seen: &mut BTreeSet<String>,
    ) -> Result<&'a str, ConfigError> {
        let value = node
            .value()
            .filter(|_| !name.chars().any(char::is_whitespace))
            .ok_or_else(|| self.error(node.line, "expected a setting in the form key = value"))?;
        if value.text.is_empty() && !value.quoted {
            return Err(self.error(node.line, "missing setting value"));
        }
        if !seen.insert(name.to_string()) {
            return Err(self.error(node.line, format!("duplicate setting '{name}'")));
        }
        Ok(&value.text)
    }

    fn boolean(&self, line: usize, name: &str, value: &str) -> Result<bool, ConfigError> {
        match value {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(self.error(line, format!("{name} must be true or false"))),
        }
    }

    fn patterns(
        &self,
        line: usize,
        name: &str,
        entries: &[Node],
        target: &mut Option<Arc<Patterns>>,
    ) -> Result<(), ConfigError> {
        if target.is_some() {
            return Err(self.error(line, format!("duplicate {name} block")));
        }
        let mut builder = GitignoreBuilder::new(self.root);
        for node in entries {
            builder
                .add_line(Some(self.path.to_path_buf()), &node.name.text)
                .map_err(|error| self.error(node.line, error))?;
        }
        let matcher = builder.build().map_err(|error| self.error(line, error))?;
        *target = Some(Arc::new(Patterns {
            root: self.root.to_path_buf(),
            matcher,
        }));
        Ok(())
    }
}
