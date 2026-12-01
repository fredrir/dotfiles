//! Project stylesheet discovery and the neutral theme model consumed by the
//! native engine.
//!
//! Everything here is pure Rust: stylesheets are parsed as CSS, JavaScript
//! configs and plugins are reported as warnings, and no process, Node, or
//! network access is used. Warnings are returned to the caller; nothing in
//! this module prints.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::config::{Config, OrderSource};
use crate::engine::{EngineOptions, NativeEngine};

pub mod parse;
pub mod stylesheet;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeModel {
    /// Tailwind major version detected for this stylesheet.
    pub version: Option<u32>,
    pub theme: Vec<ThemeVariable>,
    pub utilities: Vec<UtilityDefinition>,
    pub variants: Vec<CustomVariant>,
    pub prefix: Option<String>,
    pub important: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeVariable {
    pub name: String,
    pub value: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UtilityDefinition {
    pub name: String,
    pub declarations: Vec<(String, String)>,
    /// Raw body, used for nested rules and `@apply` signatures.
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomVariant {
    pub name: String,
    pub selector: Option<String>,
    pub body: Option<String>,
}

/// A configured path that does not exist. The caller decides whether that is a
/// warning (`Auto`) or an error (`Project`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MissingPath {
    Stylesheet(PathBuf),
    Config(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    pub package_root: PathBuf,
    pub workspace_root: PathBuf,
    pub stylesheet: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub tailwind_version: Option<String>,
    pub warnings: Vec<String>,
    pub dependencies: Vec<PathBuf>,
    pub missing: Vec<MissingPath>,
}

#[derive(Clone, Debug)]
pub struct ProjectOrder {
    pub engine: Arc<NativeEngine>,
    pub discovery: Discovery,
}

#[derive(Clone, Debug)]
pub struct ProjectTheme {
    pub stylesheet: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub package_root: PathBuf,
    pub dependencies: Vec<PathBuf>,
    pub model: ThemeModel,
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("no Tailwind stylesheet or config found for {}", .0.display())]
    NotFound(PathBuf),
    #[error("configured Tailwind stylesheet does not exist: {}", .0.display())]
    MissingStylesheet(PathBuf),
    #[error("configured Tailwind config does not exist: {}", .0.display())]
    MissingConfig(PathBuf),
    #[error("cannot read Tailwind stylesheet {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("Tailwind design system: {0}")]
    Engine(String),
}

impl Discovery {
    fn from_entry(entry: stylesheet::EntryDiscovery) -> Self {
        Self {
            package_root: entry.package_root,
            workspace_root: entry.workspace_root,
            stylesheet: entry.stylesheet,
            config: entry.config,
            tailwind_version: entry.package_version,
            warnings: entry.warnings,
            dependencies: entry.dependencies,
            missing: entry.missing,
        }
    }
}

/// Discover the nearest Tailwind entry for `source` and parse it.
///
/// This is deliberately lenient: an unreadable stylesheet, unresolved import,
/// unsupported JavaScript plugin/config, or unknown Tailwind version produces
/// warnings and a best-effort model instead of an error.
pub fn discover(
    root: &Path,
    source: Option<&Path>,
    config: &Config,
) -> Result<Option<ProjectTheme>, ProjectError> {
    let discovery = Discovery::from_entry(stylesheet::discover_entry(root, source, config));
    if discovery.stylesheet.is_none() && discovery.config.is_none() {
        return Ok(None);
    }
    let mut warnings = discovery.warnings.clone();
    let theme = load_theme(&discovery, false, &mut warnings)?;
    Ok(Some(match theme {
        Some(mut theme) => {
            merge_warnings(&mut theme.warnings, warnings);
            theme
        }
        None => ProjectTheme {
            stylesheet: discovery.stylesheet.clone(),
            config: discovery.config.clone(),
            package_root: discovery.package_root.clone(),
            dependencies: discovery.dependencies.clone(),
            model: ThemeModel::default(),
            warnings,
        },
    }))
}

#[allow(clippy::too_many_arguments)]
pub fn discover_project(
    root: &Path,
    source: Option<&Path>,
    stylesheet: Option<&Path>,
    stylesheet_base: Option<&Path>,
    config: Option<&Path>,
    config_base: Option<&Path>,
) -> Result<Discovery, ProjectError> {
    let selector = Config {
        stylesheet: stylesheet.map(Path::to_path_buf),
        stylesheet_base: stylesheet_base.map(Path::to_path_buf),
        config_file: config.map(Path::to_path_buf),
        config_base: config_base.map(Path::to_path_buf),
        ..Config::default()
    };
    Ok(Discovery::from_entry(stylesheet::discover_entry(
        root, source, &selector,
    )))
}

#[allow(clippy::too_many_arguments)]
pub fn project_order_for(
    root: &Path,
    source: Option<&Path>,
    stylesheet: Option<&Path>,
    stylesheet_base: Option<&Path>,
    config: Option<&Path>,
    config_base: Option<&Path>,
    order: OrderSource,
    _classes: &[String],
) -> Result<ProjectOrder, ProjectError> {
    let discovery = discover_project(
        root,
        source,
        stylesheet,
        stylesheet_base,
        config,
        config_base,
    )?;
    let strict = matches!(order, OrderSource::Project);
    if strict && let Some(missing) = discovery.missing.first() {
        return Err(match missing {
            MissingPath::Stylesheet(path) => ProjectError::MissingStylesheet(path.clone()),
            MissingPath::Config(path) => ProjectError::MissingConfig(path.clone()),
        });
    }

    let mut warnings = discovery.warnings.clone();
    let engine = if matches!(order, OrderSource::Rust) {
        Arc::new(NativeEngine::default_v4())
    } else {
        match load_theme(&discovery, strict, &mut warnings)? {
            Some(theme) => engine_for(&theme, strict, &mut warnings)?,
            None if strict => {
                return Err(ProjectError::NotFound(discovery.package_root.clone()));
            }
            None => Arc::new(NativeEngine::default_v4()),
        }
    };
    let mut discovery = discovery;
    merge_warnings(&mut discovery.warnings, warnings);
    Ok(ProjectOrder { engine, discovery })
}

/// Whether `root` belongs to a project that uses Tailwind.
///
/// Cheap and cached: callers use this on every file under `tailwind = auto`.
pub fn is_tailwind_project(root: &Path) -> bool {
    let key = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    {
        let cache = project_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some((inserted, value)) = cache.get(&key)
            && inserted.elapsed() < PROJECT_TTL
        {
            return *value;
        }
    }
    let entry = stylesheet::discover_entry(root, None, &Config::default());
    let value = entry.stylesheet.is_some()
        || entry.config.is_some()
        || entry.package_version.is_some()
        || manifest_uses_tailwind(&entry.package_root);
    project_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key, (Instant::now(), value));
    value
}

fn manifest_uses_tailwind(package_root: &Path) -> bool {
    let Ok(text) = fs::read_to_string(package_root.join("package.json")) else {
        return false;
    };
    let Ok(package) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ]
    .iter()
    .any(|section| {
        package
            .get(section)
            .and_then(serde_json::Value::as_object)
            .is_some_and(|dependencies| dependencies.contains_key("tailwindcss"))
    })
}

/// Drop every project discovery and design-system cache.
pub fn invalidate_caches() {
    stylesheet::invalidate();
    theme_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    engine_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    project_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
}

fn load_theme(
    discovery: &Discovery,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<Option<ProjectTheme>, ProjectError> {
    if let Some(path) = discovery.stylesheet.as_deref() {
        return load_stylesheet_theme(path, discovery, strict, warnings);
    }
    if let Some(path) = discovery.config.as_deref() {
        let version = discovery
            .tailwind_version
            .as_deref()
            .and_then(version_major)
            .or(Some(3));
        let theme = ProjectTheme {
            stylesheet: None,
            config: Some(path.to_path_buf()),
            package_root: discovery.package_root.clone(),
            dependencies: discovery.dependencies.clone(),
            model: ThemeModel {
                version,
                ..ThemeModel::default()
            },
            warnings: Vec::new(),
        };
        return Ok(Some(theme));
    }
    Ok(None)
}

fn load_stylesheet_theme(
    path: &Path,
    discovery: &Discovery,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<Option<ProjectTheme>, ProjectError> {
    let key = path.to_path_buf();
    let stamp = dependency_stamp(&discovery.dependencies);
    {
        let cache = theme_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.get(&key)
            && entry.stamp == stamp
            && entry.version == discovery.tailwind_version
        {
            warnings.extend(entry.warnings.iter().cloned());
            return Ok(Some((*entry.theme).clone()));
        }
    }

    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(source) if strict => {
            return Err(ProjectError::Read {
                path: path.to_path_buf(),
                source,
            });
        }
        Err(source) => {
            warnings.push(format!(
                "cannot read Tailwind stylesheet {}: {source}",
                path.display()
            ));
            return Ok(Some(ProjectTheme {
                stylesheet: Some(path.to_path_buf()),
                config: discovery.config.clone(),
                package_root: discovery.package_root.clone(),
                dependencies: discovery.dependencies.clone(),
                model: ThemeModel::default(),
                warnings: Vec::new(),
            }));
        }
    };
    let entry_parsed = parse::parse_with_metadata(&text, None);
    let version = stylesheet::detect_version(
        discovery
            .tailwind_version
            .as_deref()
            .and_then(version_major),
        &entry_parsed,
        discovery.config.is_some(),
    );

    let mut model = ThemeModel {
        version,
        ..ThemeModel::default()
    };
    let mut seen = HashSet::new();
    let mut theme_warnings = Vec::new();
    merge_stylesheet_file(
        path,
        discovery,
        &mut model,
        &mut seen,
        0,
        &mut theme_warnings,
    );
    model.version = version;
    warnings.extend(theme_warnings.iter().cloned());

    let theme = ProjectTheme {
        stylesheet: Some(path.to_path_buf()),
        config: discovery.config.clone(),
        package_root: discovery.package_root.clone(),
        dependencies: discovery.dependencies.clone(),
        model,
        warnings: Vec::new(),
    };
    theme_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            key,
            CachedTheme {
                stamp,
                version: discovery.tailwind_version.clone(),
                theme: Arc::new(theme.clone()),
                warnings: theme_warnings,
            },
        );
    Ok(Some(theme))
}

fn merge_stylesheet_file(
    path: &Path,
    discovery: &Discovery,
    model: &mut ThemeModel,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
    warnings: &mut Vec<String>,
) {
    if depth > 16 {
        return;
    }
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(path.clone()) {
        return;
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(source) => {
            warnings.push(format!(
                "cannot read imported Tailwind stylesheet {}: {source}",
                path.display()
            ));
            return;
        }
    };
    let parsed = parse::parse_with_metadata(&text, None);

    for import in &parsed.imports {
        if is_tailwind_specifier(&import.specifier) {
            continue;
        }
        let Some(resolved) = stylesheet::resolve_project_specifier(
            &path,
            &import.specifier,
            &discovery.package_root,
            &discovery.workspace_root,
        ) else {
            warnings.push(format!(
                "unresolved @import \"{}\" in {}",
                import.specifier,
                path.display()
            ));
            continue;
        };
        if resolved.is_file() && is_css(&resolved) {
            merge_stylesheet_file(&resolved, discovery, model, seen, depth + 1, warnings);
        }
    }
    for reference in &parsed.references {
        if is_tailwind_specifier(&reference.specifier) {
            continue;
        }
        let Some(resolved) = stylesheet::resolve_project_specifier(
            &path,
            &reference.specifier,
            &discovery.package_root,
            &discovery.workspace_root,
        ) else {
            warnings.push(format!(
                "unresolved @reference \"{}\" in {}",
                reference.specifier,
                path.display()
            ));
            continue;
        };
        if resolved.is_file() && is_css(&resolved) {
            merge_stylesheet_file(&resolved, discovery, model, seen, depth + 1, warnings);
        }
    }
    for plugin in &parsed.plugins {
        let missing = stylesheet::resolve_project_specifier(
            &path,
            &plugin.specifier,
            &discovery.package_root,
            &discovery.workspace_root,
        )
        .is_none();
        warnings.push(format!(
            "JavaScript @plugin \"{}\" in {}{} is not executed",
            plugin.specifier,
            path.display(),
            if missing { " (missing)" } else { "" }
        ));
    }
    for config in &parsed.configs {
        let missing = stylesheet::resolve_project_specifier(
            &path,
            &config.specifier,
            &discovery.package_root,
            &discovery.workspace_root,
        )
        .is_none();
        warnings.push(format!(
            "JavaScript @config \"{}\" in {}{} is not executed",
            config.specifier,
            path.display(),
            if missing { " (missing)" } else { "" }
        ));
    }

    warnings.extend(parsed.warnings);
    merge_model(model, parsed.model);
}

fn merge_model(model: &mut ThemeModel, parsed: ThemeModel) {
    model.theme.extend(parsed.theme);
    model.utilities.extend(parsed.utilities);
    model.variants.extend(parsed.variants);
    if parsed.prefix.is_some() {
        model.prefix = parsed.prefix;
    }
    model.important |= parsed.important;
}

fn engine_for(
    theme: &ProjectTheme,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<Arc<NativeEngine>, ProjectError> {
    let key = theme
        .stylesheet
        .clone()
        .or_else(|| theme.config.clone())
        .unwrap_or_else(|| theme.package_root.clone());
    let stamp = dependency_stamp(&theme.dependencies);
    {
        let cache = engine_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.get(&key)
            && entry.stamp == stamp
        {
            return Ok(Arc::clone(&entry.engine));
        }
    }
    let engine = match NativeEngine::from_theme(
        &theme.model,
        EngineOptions {
            prefix: theme.model.prefix.clone(),
            important: theme.model.important,
        },
    ) {
        Ok(engine) => Arc::new(engine),
        Err(error) if strict => return Err(ProjectError::Engine(error.to_string())),
        Err(error) => {
            warnings.push(format!(
                "cannot build the Tailwind design system: {error}; using the built-in order"
            ));
            Arc::new(NativeEngine::default_v4())
        }
    };
    engine_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            key,
            CachedEngine {
                stamp,
                engine: Arc::clone(&engine),
            },
        );
    Ok(engine)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn dependency_stamp(paths: &[PathBuf]) -> Vec<(PathBuf, FileStamp)> {
    let mut stamp: Vec<(PathBuf, FileStamp)> = paths
        .iter()
        .map(|path| {
            let metadata = fs::metadata(path);
            (
                path.clone(),
                FileStamp {
                    modified: metadata.as_ref().ok().and_then(|m| m.modified().ok()),
                    len: metadata.as_ref().map_or(0, fs::Metadata::len),
                },
            )
        })
        .collect();
    stamp.sort_by(|left, right| left.0.cmp(&right.0));
    stamp
}

struct CachedTheme {
    stamp: Vec<(PathBuf, FileStamp)>,
    version: Option<String>,
    theme: Arc<ProjectTheme>,
    warnings: Vec<String>,
}

struct CachedEngine {
    stamp: Vec<(PathBuf, FileStamp)>,
    engine: Arc<NativeEngine>,
}

fn theme_cache() -> &'static Mutex<HashMap<PathBuf, CachedTheme>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedTheme>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn engine_cache() -> &'static Mutex<HashMap<PathBuf, CachedEngine>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedEngine>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

const PROJECT_TTL: Duration = Duration::from_millis(750);

fn project_cache() -> &'static Mutex<HashMap<PathBuf, (Instant, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn merge_warnings(target: &mut Vec<String>, extra: Vec<String>) {
    target.extend(extra);
    let mut seen = HashSet::new();
    target.retain(|warning| seen.insert(warning.clone()));
}

fn is_tailwind_specifier(specifier: &str) -> bool {
    specifier == "tailwindcss" || specifier.starts_with("tailwindcss/")
}

fn is_css(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
}

fn version_major(version: &str) -> Option<u32> {
    let version = version.trim_start_matches('v');
    let version = version.rsplit('@').next().unwrap_or(version);
    let start = version.find(|character: char| character.is_ascii_digit())?;
    let digits: String = version[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_project(root: &Path, css: &str) -> PathBuf {
        fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        )
        .expect("package.json");
        let path = root.join("globals.css");
        fs::write(&path, css).expect("stylesheet");
        path
    }

    #[test]
    fn discovers_and_parses_the_real_entry() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        let path = write_project(
            root,
            r#"
@import "tailwindcss";
@theme inline {
  --color-brand: oklch(0.5 0.2 30);
  --color-*: initial;
}
@utility tab-* { tab-size: --value(integer); }
@custom-variant dark (&:is(.dark *));
"#,
        );
        let theme = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        assert_eq!(theme.stylesheet.as_deref(), Some(path.as_path()));
        assert_eq!(theme.model.version, Some(4));
        assert_eq!(theme.model.theme.len(), 2);
        assert_eq!(theme.model.theme[0].name, "--color-brand");
        assert!(
            theme.model.theme[0]
                .options
                .iter()
                .any(|option| option == "inline")
        );
        assert_eq!(theme.model.utilities[0].name, "tab-*");
        assert_eq!(theme.model.variants[0].name, "dark");
        assert!(theme.warnings.is_empty(), "{:?}", theme.warnings);
    }

    #[test]
    fn missing_imports_plugins_configs_and_references_only_warn() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        write_project(
            root,
            r#"
@import "tailwindcss";
@import "missing-package/theme.css";
@plugin "@tailwindcss/typography";
@config "./tailwind.config.js";
@reference "./missing-entry.css";
"#,
        );
        let theme = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        for needle in [
            "missing-package/theme.css",
            "@tailwindcss/typography",
            "./tailwind.config.js",
            "./missing-entry.css",
        ] {
            assert!(
                theme
                    .warnings
                    .iter()
                    .any(|warning| warning.contains(needle)),
                "{needle}: {:?}",
                theme.warnings
            );
        }
        assert!(
            root.join("globals.css").is_file(),
            "the project must stay intact"
        );
    }

    #[test]
    fn resolves_imported_theme_files() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        )
        .expect("package.json");
        fs::write(
            root.join("globals.css"),
            "@import \"tailwindcss\";\n@import \"./theme.css\";\n",
        )
        .expect("entry");
        fs::write(
            root.join("theme.css"),
            "@theme { --color-brand: red; }\n@utility custom { color: red; }\n",
        )
        .expect("theme");
        let theme = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        assert!(
            theme
                .model
                .theme
                .iter()
                .any(|variable| variable.name == "--color-brand")
        );
        assert!(
            theme
                .model
                .utilities
                .iter()
                .any(|utility| utility.name == "custom")
        );
    }

    #[test]
    fn imported_variants_keep_import_order() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        )
        .expect("package.json");
        fs::write(
            root.join("globals.css"),
            "@import \"tailwindcss\";\n@import \"./theme.css\";\n@custom-variant local (&:is(.local *));\n",
        )
        .expect("entry");
        fs::write(
            root.join("theme.css"),
            "@custom-variant imported (&:is(.imported *));\n",
        )
        .expect("theme");
        let theme = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        let names: Vec<_> = theme
            .model
            .variants
            .iter()
            .map(|variant| variant.name.as_str())
            .collect();
        assert_eq!(names, ["imported", "local"]);
    }

    #[test]
    fn no_project_returns_none() {
        let project = tempfile::tempdir().expect("project");
        assert!(
            discover(project.path(), None, &Config::default())
                .expect("discovery")
                .is_none()
        );
    }

    #[test]
    fn v3_config_only_returns_a_versioned_model() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"3.4.0\"}}\n",
        )
        .expect("package.json");
        fs::write(root.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
        let theme = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        assert_eq!(theme.model.version, Some(3));
        assert!(theme.stylesheet.is_none());
        assert_eq!(
            theme.config.as_deref(),
            Some(
                root.join("tailwind.config.js")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );
        assert!(
            theme
                .warnings
                .iter()
                .any(|warning| warning.contains("v3") || warning.contains("not executed"))
        );
    }

    #[test]
    fn auto_project_order_never_fails_for_missing_explicit_paths() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        write_project(root, "@import \"tailwindcss\";\n");
        let config = Config {
            order: OrderSource::Auto,
            stylesheet: Some(PathBuf::from("missing.css")),
            ..Config::default()
        };
        let order = project_order_for(
            root,
            None,
            config.stylesheet.as_deref(),
            None,
            None,
            None,
            config.order,
            &[],
        )
        .expect("auto never fails");
        assert!(order.discovery.stylesheet.is_some());
        assert!(
            order
                .discovery
                .warnings
                .iter()
                .any(|warning| warning.contains("missing.css"))
        );
    }

    #[test]
    fn project_order_is_strict_for_missing_explicit_paths() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        write_project(root, "@import \"tailwindcss\";\n");
        let error = project_order_for(
            root,
            None,
            Some(Path::new("missing.css")),
            None,
            None,
            None,
            OrderSource::Project,
            &[],
        )
        .expect_err("project order is strict");
        assert!(error.to_string().contains("missing.css"), "{error}");
        assert!(matches!(error, ProjectError::MissingStylesheet(_)));
    }

    #[test]
    fn project_order_is_strict_without_a_stylesheet() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(root.join("package.json"), "{\"name\":\"fixture\"}\n").expect("package");
        let error = project_order_for(
            root,
            None,
            None,
            None,
            None,
            None,
            OrderSource::Project,
            &[],
        )
        .expect_err("no stylesheet");
        assert!(matches!(error, ProjectError::NotFound(_)), "{error}");
    }

    #[test]
    fn rust_order_never_needs_a_project() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        let order = project_order_for(root, None, None, None, None, None, OrderSource::Rust, &[])
            .expect("rust order");
        assert!(order.discovery.stylesheet.is_none());
    }

    #[test]
    fn cache_is_invalidated_when_a_dependency_changes() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        let entry = write_project(root, "@import \"tailwindcss\";\n@import \"./theme.css\";\n");
        fs::write(root.join("theme.css"), "@theme { --color-brand: red; }\n").expect("theme");
        invalidate_caches();
        let first = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        assert_eq!(first.model.theme.len(), 1);
        fs::write(
            root.join("theme.css"),
            "@theme { --color-brand: red; --color-accent: blue; }\n",
        )
        .expect("theme update");
        let modified = fs::metadata(root.join("theme.css"))
            .and_then(|metadata| metadata.modified())
            .expect("mtime");
        let _ = modified;
        let second = discover(root, None, &Config::default())
            .expect("discovery")
            .expect("theme");
        assert_eq!(second.model.theme.len(), 2, "{:?}", second.model.theme);
        assert!(entry.is_file());
    }

    #[test]
    fn invalidate_caches_drops_discovery_results() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(root.join("package.json"), "{\"name\":\"fixture\"}\n").expect("package");
        invalidate_caches();
        assert!(!is_tailwind_project(root));
        fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("globals");
        invalidate_caches();
        assert!(is_tailwind_project(root));
    }
}
