use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::diagnostic::{Diagnostic, DiagnosticKind};
use crate::language::Language;
use patterns::{PatternLayer, Patterns};
use resolve::absolute;

mod editorconfig;
mod overlay;
mod parse;
mod patterns;
mod resolve;

pub use overlay::ConfigOverlay;
pub use parse::{is_list, list_hint, list_value, takes_scalar};
pub use resolve::Resolver;

pub const CONFIG_NAME: &str = "dotfmt.dotfile";

pub fn check_source(source: &str, path: &Path) -> Result<(), Diagnostic> {
    let root = path.parent().unwrap_or(Path::new("."));
    parse::parse(source, path, root).map(drop)
}

pub type Settings = BTreeMap<String, Setting>;

#[derive(Clone, Debug)]
pub struct Setting {
    pub value: String,
    pub source: PathBuf,
    pub line: usize,
    pub global: bool,
}

impl Setting {
    pub fn error(&self, message: impl Display) -> Diagnostic {
        Diagnostic::config(&self.source, self.line, message.to_string())
    }
}

#[derive(Clone, Debug, Default)]
pub struct LanguageConfig {
    pub enabled: bool,
    pub settings: Settings,
}

#[derive(Clone, Debug)]
pub struct Effective {
    pub languages: BTreeMap<Language, LanguageConfig>,
    cwd: PathBuf,
    includes: Patterns,
    excludes: Patterns,
    language_filters: BTreeMap<Language, (Patterns, Patterns)>,
    included_languages: BTreeSet<Language>,
    excluded_languages: BTreeSet<Language>,
    disabled: BTreeSet<Language>,
    explicit_languages: BTreeSet<Language>,
    sources: Vec<PathBuf>,
    has_language_blocks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Language(Language),
    Unmapped,
    Excluded,
    Disabled(Language),
}

impl Selection {
    pub fn language(self) -> Option<Language> {
        match self {
            Self::Language(language) => Some(language),
            _ => None,
        }
    }
}

impl Default for Effective {
    fn default() -> Self {
        Self {
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
            languages: Language::ALL
                .into_iter()
                .map(|language| (language, LanguageConfig::default()))
                .collect(),
            includes: Patterns::default(),
            excludes: Patterns::default(),
            language_filters: BTreeMap::new(),
            included_languages: BTreeSet::new(),
            excluded_languages: BTreeSet::new(),
            disabled: BTreeSet::new(),
            explicit_languages: BTreeSet::new(),
            sources: Vec::new(),
            has_language_blocks: false,
        }
    }
}

impl Effective {
    pub fn settings(&self, language: Language) -> &Settings {
        &self.languages[&language].settings
    }

    pub fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    pub fn excludes_language(&self, language: Language) -> bool {
        (!self.included_languages.is_empty() && !self.included_languages.contains(&language))
            || self.excluded_languages.contains(&language)
    }

    pub fn select(
        &self,
        path: &Path,
        forced: Option<Language>,
    ) -> Result<Option<Language>, Diagnostic> {
        self.select_languages(path, &[], forced)
    }

    pub fn select_languages(
        &self,
        path: &Path,
        requested: &[Language],
        forced: Option<Language>,
    ) -> Result<Option<Language>, Diagnostic> {
        Ok(self.selection(path, requested, forced)?.language())
    }

    pub fn selection(
        &self,
        path: &Path,
        requested: &[Language],
        forced: Option<Language>,
    ) -> Result<Selection, Diagnostic> {
        let absolute = absolute(&self.cwd, path)?;
        let path = absolute.as_path();
        if (!self.includes.is_empty() && !self.includes.matches(path, false).unwrap_or(false))
            || self.excludes.matches(path, true).unwrap_or(false)
        {
            return Ok(Selection::Excluded);
        }
        let builtin = Language::for_path(path);
        let mut selected = None;
        let mut excluded = false;
        for (&language, config) in &self.languages {
            let unlisted = self.excludes_language(language);
            if !(config.enabled || unlisted)
                || (!requested.is_empty() && !requested.contains(&language))
                || forced.is_some_and(|forced| forced != language)
            {
                continue;
            }
            let filters = self.language_filters.get(&language);
            let included = filters.and_then(|(included, _)| included.matches(path, false));
            if !(forced.is_some() || builtin == Some(language) || included == Some(true)) {
                continue;
            }
            if unlisted
                || included == Some(false)
                || filters
                    .is_some_and(|(_, excluded)| excluded.matches(path, true).unwrap_or(false))
            {
                excluded = true;
                continue;
            }
            if let Some(previous) = selected {
                return Err(Diagnostic::new(
                    DiagnosticKind::Configuration,
                    format!(
                        "ambiguous language mapping: {} and {}; use --lang to select one",
                        Language::name(previous),
                        language.name()
                    ),
                )
                .with_path(path));
            }
            selected = Some(language);
        }
        Ok(match (selected, builtin) {
            (Some(language), _) => Selection::Language(language),
            _ if excluded => Selection::Excluded,
            (None, Some(language))
                if !self
                    .languages
                    .get(&language)
                    .is_some_and(|config| config.enabled) =>
            {
                Selection::Disabled(language)
            }
            _ => Selection::Unmapped,
        })
    }

    fn apply(&mut self, layer: Layer) {
        self.apply_layer(layer, true);
    }

    fn apply_layer(&mut self, layer: Layer, declared: bool) {
        if declared {
            self.has_language_blocks |= layer.languages.values().any(|local| !local.is_empty());
        }
        self.sources.extend(layer.source);
        for config in self.languages.values_mut() {
            config.settings.extend(layer.global.clone());
        }
        self.includes.extend(layer.includes);
        self.excludes.extend(layer.excludes);
        if let Some(languages) = layer.included_languages {
            self.included_languages = languages;
        }
        if let Some(languages) = layer.excluded_languages {
            self.excluded_languages = languages;
        }
        for (language, local) in layer.languages {
            let config = self.languages.entry(language).or_default();
            if let Some(enabled) = local.enabled {
                self.explicit_languages.insert(language);
                config.enabled = enabled;
                if enabled {
                    self.disabled.remove(&language);
                } else {
                    self.disabled.insert(language);
                }
            }
            config.settings.extend(local.settings);
            let filters = self.language_filters.entry(language).or_default();
            filters.0.extend(local.includes);
            filters.1.extend(local.excludes);
        }
    }

    fn apply_editorconfig(&mut self, values: &[editorconfig::Value], global: Option<&Path>) {
        let mut applied = Vec::new();
        for (&language, config) in &mut self.languages {
            for (key, setting) in editorconfig::settings(values, language) {
                if config
                    .settings
                    .get(key)
                    .is_some_and(|current| Some(current.source.as_path()) != global)
                {
                    continue;
                }
                if !applied.contains(&setting.source) {
                    applied.push(setting.source.clone());
                }
                config.settings.insert(key.to_owned(), setting);
            }
        }
        applied.sort_by_key(|source| source.components().count());
        let position = self
            .sources
            .iter()
            .take_while(|source| Some(source.as_path()) == global)
            .count();
        self.sources.splice(position..position, applied);
    }

    pub fn apply_overlay(&mut self, overlay: ConfigOverlay) {
        if overlay.is_empty() {
            return;
        }
        self.apply_layer(overlay.layer, false);
    }

    pub(super) fn enable_default_languages(&mut self) {
        if self.has_language_blocks {
            return;
        }
        for (&language, config) in &mut self.languages {
            if !self.explicit_languages.contains(&language) {
                config.enabled = language != Language::Javascript;
            }
        }
    }

    pub(super) fn apply_language_lists(&mut self) {
        for language in Language::ALL {
            let excluded = self.excludes_language(language);
            let included =
                self.included_languages.contains(&language) && !self.disabled.contains(&language);
            if let Some(config) = self.languages.get_mut(&language) {
                config.enabled = !excluded && (included || config.enabled);
            }
        }
    }

    pub(super) fn ignore_language_lists(&mut self) {
        self.included_languages.clear();
        self.excluded_languages.clear();
    }

    fn has_language_blocks(&self) -> bool {
        self.has_language_blocks
    }

    fn has_language_lists(&self) -> bool {
        !self.included_languages.is_empty() || !self.excluded_languages.is_empty()
    }
}

fn language_list<'a>(
    values: impl IntoIterator<Item = &'a str>,
) -> Result<BTreeSet<Language>, String> {
    values
        .into_iter()
        .map(|value| {
            let value = value.trim();
            value
                .strip_prefix('[')
                .and_then(|value| value.strip_suffix(']'))
                .unwrap_or(value)
        })
        .flat_map(|value| value.split(|ch: char| ch == ',' || ch.is_whitespace()))
        .filter(|value| !value.is_empty())
        .map(Language::parse)
        .collect()
}

#[derive(Clone, Debug, Default)]
struct Layer {
    source: Option<PathBuf>,
    global: Settings,
    languages: BTreeMap<Language, Local>,
    includes: Option<Arc<PatternLayer>>,
    excludes: Option<Arc<PatternLayer>>,
    included_languages: Option<BTreeSet<Language>>,
    excluded_languages: Option<BTreeSet<Language>>,
}

impl Layer {
    fn is_empty(&self) -> bool {
        self.global.is_empty()
            && self.languages.values().all(Local::is_empty)
            && self.includes.is_none()
            && self.excludes.is_none()
            && self.included_languages.is_none()
            && self.excluded_languages.is_none()
    }
}

#[derive(Clone, Debug, Default)]
struct Local {
    enabled: Option<bool>,
    settings: Settings,
    includes: Option<Arc<PatternLayer>>,
    excludes: Option<Arc<PatternLayer>>,
    included_languages: Option<BTreeSet<Language>>,
    excluded_languages: Option<BTreeSet<Language>>,
}

impl Local {
    fn is_empty(&self) -> bool {
        self.enabled.is_none()
            && self.settings.is_empty()
            && self.includes.is_none()
            && self.excludes.is_none()
            && self.included_languages.is_none()
            && self.excluded_languages.is_none()
    }
}
