use std::path::{Path, PathBuf};
use std::sync::Arc;

use dotfmt_core::config::{Effective, Setting, Settings};
use dotfmt_core::language::Language;

use crate::workspace::Workspace;

#[derive(Default)]
pub struct Inherited {
    parents: Option<Arc<Effective>>,
    editor: Option<Effective>,
    own: Vec<PathBuf>,
}

impl Inherited {
    pub fn load(workspace: &Workspace, path: &Path) -> Self {
        if !path.is_absolute() {
            return Self::default();
        }
        let parents = path
            .parent()
            .and_then(Path::parent)
            .and_then(|directory| workspace.resolver(path).for_directory(directory).ok());
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let own = parents
            .iter()
            .flat_map(|parents| parents.sources())
            .filter(|source| {
                std::fs::canonicalize(source).is_ok_and(|source| source == canonical)
                    || source.as_path() == path
            })
            .cloned()
            .collect();
        let editor = workspace
            .overlay(path)
            .filter(|overlay| !overlay.is_empty())
            .map(|overlay| {
                let mut effective = Effective::default();
                effective.apply_overlay((*overlay).clone());
                effective
            });
        Self {
            parents,
            editor,
            own,
        }
    }

    pub fn setting(&self, language: Option<Language>, key: &str) -> Option<&Setting> {
        lookup(self.parents.as_deref()?, language, key).filter(|setting| self.foreign(setting))
    }

    pub fn editor(&self, language: Option<Language>, key: &str) -> Option<&Setting> {
        lookup(self.editor.as_ref()?, language, key)
    }

    pub fn enabled(&self, language: Language) -> Option<bool> {
        let parents = self.parents.as_deref()?;
        parents
            .sources()
            .iter()
            .any(|source| !self.own.contains(source))
            .then(|| parents.languages[&language].enabled)
    }

    pub fn base(&self, language: Language) -> Settings {
        self.parents
            .iter()
            .flat_map(|parents| parents.settings(language))
            .filter(|(_, setting)| self.foreign(setting))
            .map(|(key, setting)| (key.clone(), setting.clone()))
            .collect()
    }

    fn foreign(&self, setting: &Setting) -> bool {
        !self.own.contains(&setting.source)
    }
}

fn lookup<'a>(
    effective: &'a Effective,
    language: Option<Language>,
    key: &str,
) -> Option<&'a Setting> {
    match language {
        Some(language) => effective.settings(language).get(key),
        None => Language::ALL
            .into_iter()
            .filter_map(|language| effective.settings(language).get(key))
            .find(|setting| setting.global),
    }
}
