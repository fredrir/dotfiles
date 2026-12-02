use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use oxc_resolver::{ResolveOptions, Resolver};

use super::stylesheet::{canonicalize, read_package_json, read_to_string};

const RESOLVER_TTL: Duration = Duration::from_millis(750);
const WORKSPACE_TTL: Duration = Duration::from_secs(5);
const SCRIPT_EXTENSIONS: [&str; 4] = [".js", ".json", ".node", ".ts"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpecifierOutcome {
    Local(PathBuf),
    Remote,
    Missing,
}

impl SpecifierOutcome {
    pub(crate) fn local(self) -> Option<PathBuf> {
        match self {
            Self::Local(path) => Some(path),
            Self::Remote | Self::Missing => None,
        }
    }
}

pub(crate) fn stylesheet(
    origin: &Path,
    specifier: &str,
    package_root: &Path,
    workspace_root: &Path,
) -> SpecifierOutcome {
    resolve(specifier, |resolvers, specifier| {
        locate(
            &resolvers.stylesheet,
            origin,
            specifier,
            package_root,
            workspace_root,
        )
    })
}

pub(crate) fn script(
    origin: &Path,
    specifier: &str,
    package_root: &Path,
    workspace_root: &Path,
) -> SpecifierOutcome {
    resolve(specifier, |resolvers, specifier| {
        [&resolvers.import, &resolvers.require]
            .into_iter()
            .find_map(|resolver| locate(resolver, origin, specifier, package_root, workspace_root))
    })
}

pub(crate) fn invalidate() {
    resolvers_lock()
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .refresh();
    workspace_cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}

fn resolve(
    specifier: &str,
    find: impl FnOnce(&Resolvers, &str) -> Option<PathBuf>,
) -> SpecifierOutcome {
    let specifier = specifier.trim();
    if specifier.is_empty() {
        return SpecifierOutcome::Missing;
    }
    if is_remote(specifier) {
        return SpecifierOutcome::Remote;
    }
    find(&resolvers(), specifier)
        .filter(|path| path.is_file())
        .map_or(SpecifierOutcome::Missing, |path| {
            SpecifierOutcome::Local(canonicalize(&path))
        })
}

fn is_remote(specifier: &str) -> bool {
    if specifier.starts_with("//") {
        return true;
    }
    let Some((scheme, _)) = specifier.split_once(':') else {
        return false;
    };
    let mut characters = scheme.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
}

fn locate(
    resolver: &Resolver,
    origin: &Path,
    specifier: &str,
    package_root: &Path,
    workspace_root: &Path,
) -> Option<PathBuf> {
    let resolve_from = |directory: &Path, specifier: &str| {
        resolver
            .resolve(directory, specifier)
            .ok()
            .map(|resolution| resolution.into_path_buf())
    };
    let origin_directory = origin.parent().unwrap_or(origin);
    if let Some(path) = resolve_from(origin_directory, specifier) {
        return Some(path);
    }
    if specifier.starts_with('.') || Path::new(specifier).is_absolute() {
        return None;
    }
    [package_root, workspace_root]
        .into_iter()
        .filter(|root| *root != origin_directory)
        .find_map(|root| resolve_from(root, specifier))
        .or_else(|| {
            workspace_packages(workspace_root)
                .iter()
                .find_map(|package| {
                    let subpath = package_subpath(specifier, &package.name)?;
                    if package.has_exports {
                        resolve_from(&package.directory, specifier)
                    } else {
                        resolve_from(&package.directory, &format!("./{subpath}"))
                    }
                })
        })
}

fn package_subpath<'s>(specifier: &'s str, package: &str) -> Option<&'s str> {
    let rest = specifier.strip_prefix(package)?;
    if rest.is_empty() {
        Some(rest)
    } else {
        rest.strip_prefix('/')
    }
}

struct Resolvers {
    stylesheet: Resolver,
    import: Resolver,
    require: Resolver,
    refreshed: Instant,
}

impl Resolvers {
    fn new() -> Self {
        let stylesheet = Resolver::new(ResolveOptions {
            extensions: vec![".css".to_owned()],
            main_fields: vec!["style".to_owned()],
            condition_names: vec!["style".to_owned()],
            prefer_relative: true,
            ..ResolveOptions::default()
        });
        let script = |condition: &str| {
            stylesheet.clone_with_options(ResolveOptions {
                extensions: SCRIPT_EXTENSIONS.map(str::to_owned).to_vec(),
                condition_names: vec!["node".to_owned(), condition.to_owned()],
                ..ResolveOptions::default()
            })
        };
        let import = script("import");
        let require = script("require");
        Self {
            stylesheet,
            import,
            require,
            refreshed: Instant::now(),
        }
    }

    fn refresh(&mut self) {
        self.stylesheet.clear_cache();
        self.refreshed = Instant::now();
    }
}

fn resolvers_lock() -> &'static RwLock<Resolvers> {
    static RESOLVERS: OnceLock<RwLock<Resolvers>> = OnceLock::new();
    RESOLVERS.get_or_init(|| RwLock::new(Resolvers::new()))
}

fn resolvers() -> RwLockReadGuard<'static, Resolvers> {
    let lock = resolvers_lock();
    {
        let resolvers = lock.read().unwrap_or_else(PoisonError::into_inner);
        if resolvers.refreshed.elapsed() < RESOLVER_TTL {
            return resolvers;
        }
    }
    {
        let mut resolvers = lock.write().unwrap_or_else(PoisonError::into_inner);
        if resolvers.refreshed.elapsed() >= RESOLVER_TTL {
            resolvers.refresh();
        }
    }
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
struct WorkspacePackage {
    name: String,
    directory: PathBuf,
    has_exports: bool,
}

type WorkspacePackages = Arc<[WorkspacePackage]>;
type WorkspaceCache = HashMap<PathBuf, (Instant, WorkspacePackages)>;

fn workspace_cache() -> &'static Mutex<WorkspaceCache> {
    static CACHE: OnceLock<Mutex<WorkspaceCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn workspace_packages(workspace_root: &Path) -> WorkspacePackages {
    {
        let cache = workspace_cache()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((inserted, packages)) = cache.get(workspace_root)
            && inserted.elapsed() < WORKSPACE_TTL
        {
            return Arc::clone(packages);
        }
    }
    let packages = scan_workspace_packages(workspace_root);
    workspace_cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            workspace_root.to_path_buf(),
            (Instant::now(), Arc::clone(&packages)),
        );
    packages
}

fn scan_workspace_packages(workspace_root: &Path) -> WorkspacePackages {
    let mut packages = Vec::new();
    let mut seen = HashSet::new();
    for directory in workspace_package_directories(workspace_root) {
        let directory = canonicalize(&directory);
        if !seen.insert(directory.clone()) {
            continue;
        }
        let Some(manifest) = read_package_json(&directory) else {
            continue;
        };
        if let Some(name) = manifest.get("name").and_then(serde_json::Value::as_str) {
            packages.push(WorkspacePackage {
                name: name.to_owned(),
                has_exports: manifest
                    .get("exports")
                    .is_some_and(|exports| !exports.is_null()),
                directory,
            });
        }
    }
    packages.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.directory.cmp(&right.directory))
    });
    packages.into()
}

fn workspace_package_directories(root: &Path) -> Vec<PathBuf> {
    let mut directories = vec![root.to_path_buf()];
    for pattern in workspace_patterns(root) {
        let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
        let (parent, name) = pattern.rsplit_once('/').unwrap_or(("", pattern));
        if parent.contains('*') {
            continue;
        }
        if name != "*" {
            if !name.contains('*') {
                directories.push(root.join(pattern));
            }
            continue;
        }
        let Ok(entries) = fs::read_dir(root.join(parent)) else {
            continue;
        };
        directories.extend(entries.flatten().map(|entry| entry.path()));
    }
    directories.retain(|directory| directory.join("package.json").is_file());
    directories
}

fn workspace_patterns(root: &Path) -> Vec<String> {
    let mut patterns = Vec::new();
    if let Some(text) = read_to_string(&root.join("pnpm-workspace.yaml"))
        .or_else(|| read_to_string(&root.join("pnpm-workspace.yml")))
    {
        for line in text.lines() {
            let Some(value) = line.trim().strip_prefix("- ") else {
                continue;
            };
            let value = value.trim().trim_matches(['\'', '"']);
            if !value.is_empty() && !value.starts_with('!') {
                patterns.push(value.to_owned());
            }
        }
    }
    if let Some(manifest) = read_package_json(root) {
        let workspaces = manifest.get("workspaces");
        let listed = workspaces
            .and_then(serde_json::Value::as_array)
            .or_else(|| workspaces?.get("packages")?.as_array());
        patterns.extend(
            listed
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned),
        );
    }
    if patterns.is_empty() {
        patterns.extend(["packages/*".to_owned(), "apps/*".to_owned()]);
    }
    patterns
}
