use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use workstation::walk::SKIP;

#[derive(Clone)]
pub struct Ignores(Option<Arc<Rules>>);

#[derive(Default)]
struct Rules {
    directories: RwLock<HashMap<PathBuf, Arc<Layers>>>,
}

struct Layers {
    repository: bool,
    inside: bool,
    prettier: Vec<Arc<Gitignore>>,
    git: Vec<Arc<Gitignore>>,
}

impl Ignores {
    pub fn new(enabled: bool) -> Self {
        Self(enabled.then(Arc::default))
    }

    pub fn ignored(&self, path: &Path, is_dir: bool) -> bool {
        let Some(rules) = &self.0 else {
            return false;
        };
        let path = resolved(path);
        let mut candidate = path.as_path();
        let mut is_dir = is_dir;
        while let Some(parent) = candidate.parent() {
            if is_dir && rules.layers(candidate).repository {
                break;
            }
            let layers = rules.layers(parent);
            if layers.matches(candidate, is_dir) {
                return true;
            }
            if layers.repository {
                break;
            }
            candidate = parent;
            is_dir = true;
        }
        false
    }

    pub fn matched(&self, path: &Path, is_dir: bool) -> bool {
        let (Some(rules), Some(parent)) = (&self.0, path.parent()) else {
            return false;
        };
        rules.layers(parent).matches(path, is_dir)
    }

    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }
}

impl Rules {
    fn layers(&self, directory: &Path) -> Arc<Layers> {
        if let Some(found) = self
            .directories
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(directory)
        {
            return Arc::clone(found);
        }
        let parent = directory.parent().map(|parent| self.layers(parent));
        let built = Arc::new(Layers::build(directory, parent.as_deref()));
        self.directories
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(directory.to_path_buf(), Arc::clone(&built));
        built
    }
}

impl Layers {
    fn build(directory: &Path, parent: Option<&Layers>) -> Self {
        let repository = directory.join(".git").exists() || directory.join(".jj").exists();
        let inside = repository || parent.is_some_and(|parent| parent.inside);
        let mut prettier: Vec<_> = matcher(directory, &directory.join(".prettierignore"))
            .into_iter()
            .collect();
        let mut git = Vec::new();
        if inside {
            git.extend(matcher(directory, &directory.join(".gitignore")));
        }
        if repository {
            git.extend(exclude_file(directory).and_then(|file| matcher(directory, &file)));
            let (global, _) = GitignoreBuilder::new(directory).build_global();
            if !global.is_empty() {
                git.push(Arc::new(global));
            }
        } else if let Some(parent) = parent {
            prettier.extend(parent.prettier.iter().cloned());
            git.extend(parent.git.iter().cloned());
        }
        Self {
            repository,
            inside,
            prettier,
            git,
        }
    }

    fn matches(&self, path: &Path, is_dir: bool) -> bool {
        decides(&self.prettier, path, is_dir) || decides(&self.git, path, is_dir)
    }
}

fn decides(matchers: &[Arc<Gitignore>], path: &Path, is_dir: bool) -> bool {
    matchers
        .iter()
        .map(|matcher| matcher.matched(path, is_dir))
        .find(|found| !found.is_none())
        .is_some_and(|found| found.is_ignore())
}

fn matcher(root: &Path, file: &Path) -> Option<Arc<Gitignore>> {
    if !file.is_file() {
        return None;
    }
    let mut builder = GitignoreBuilder::new(root);
    builder.add(file);
    builder
        .build()
        .ok()
        .filter(|built| !built.is_empty())
        .map(Arc::new)
}

fn exclude_file(repository: &Path) -> Option<PathBuf> {
    let git = repository.join(".git");
    let directory = if git.is_dir() {
        git
    } else {
        let text = fs::read_to_string(&git).ok()?;
        let linked = repository.join(text.trim().strip_prefix("gitdir:")?.trim());
        match fs::read_to_string(linked.join("commondir")) {
            Ok(common) => linked.join(common.trim()),
            Err(_) => linked,
        }
    };
    Some(directory.join("info").join("exclude"))
}

fn resolved(path: &Path) -> PathBuf {
    path.parent()
        .zip(path.file_name())
        .and_then(|(parent, name)| Some(fs::canonicalize(parent).ok()?.join(name)))
        .unwrap_or_else(|| path.to_path_buf())
}

pub fn skipped(root: &Path, path: &Path) -> bool {
    let Some(relative) = relative(root, path) else {
        return false;
    };
    relative.components().any(|component| {
        let Component::Normal(name) = component else {
            return false;
        };
        SKIP.iter().any(|skip| name == OsStr::new(skip))
    })
}

fn relative(root: &Path, path: &Path) -> Option<PathBuf> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(relative.to_path_buf());
    }
    let root = fs::canonicalize(root).ok()?;
    let path = fs::canonicalize(path).ok()?;
    path.strip_prefix(root).ok().map(Path::to_path_buf)
}
