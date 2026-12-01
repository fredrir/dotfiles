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

use crate::config::{Config, OrderSource, Version};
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

/// Why a design system is incomplete.
///
/// A project can be incomplete for both reasons at once, and a notice that
/// names one cause must not hide the other, so this is a set rather than a
/// boolean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesignIncomplete(u8);

impl DesignIncomplete {
    /// No active cause.
    pub const EMPTY: Self = Self(0);
    /// `@plugin`, `@config`, or a discovered `tailwind.config.*`: JavaScript
    /// that this crate never executes, so whatever it would add is missing.
    pub const JAVASCRIPT: Self = Self(1 << 0);
    /// Part of the CSS graph could not be read or resolved: an `@import` or
    /// `@reference` target that is missing, is not a stylesheet, or a scan that
    /// hit its limit.
    pub const STYLESHEET_GRAPH: Self = Self(1 << 1);

    /// [`Self::STYLESHEET_GRAPH`] when `truncated`, [`Self::EMPTY`] otherwise.
    pub const fn stylesheet_graph(truncated: bool) -> Self {
        if truncated {
            Self::STYLESHEET_GRAPH
        } else {
            Self::EMPTY
        }
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether `cause` (a single-bit value) is active.
    pub const fn contains(self, cause: Self) -> bool {
        self.0 & cause.0 != 0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// The causes in `self` that `stated` does not already name.
    pub const fn difference(self, stated: Self) -> Self {
        Self(self.0 & !stated.0)
    }

    pub fn insert(&mut self, cause: Self) {
        self.0 |= cause.0;
    }

    /// The active causes, in a stable order.
    pub fn iter(self) -> impl Iterator<Item = Self> {
        [Self::JAVASCRIPT, Self::STYLESHEET_GRAPH]
            .into_iter()
            .filter(move |cause| self.contains(*cause))
    }

    /// The active causes as a clause for a notice, in a stable order.
    pub fn describe(self) -> String {
        self.iter()
            .map(|cause| {
                if cause == Self::JAVASCRIPT {
                    "JavaScript @plugin/@config is not executed"
                } else {
                    "part of its stylesheet graph could not be read or resolved"
                }
            })
            .collect::<Vec<_>>()
            .join(" and ")
    }
}

impl std::ops::BitOr for DesignIncomplete {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

impl std::ops::BitOrAssign for DesignIncomplete {
    fn bitor_assign(&mut self, other: Self) {
        self.insert(other);
    }
}

/// The selected stylesheet belongs to another package and their Tailwind
/// versions disagree.
///
/// A strong v4 CSS marker beating a `^3` range is the right precedence — for the
/// package that owns the stylesheet. When discovery picked a stylesheet from a
/// *sibling* package, the source package is sorted with a table its own
/// `package.json` contradicts, and that must be said out loud instead of being
/// left in the `--verbose` warnings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionConflict {
    /// The `tailwindcss` range this package declares.
    pub package_version: String,
    /// The major that range asks for.
    pub package_major: u32,
    /// The stylesheet the order was taken from instead.
    pub stylesheet: PathBuf,
    /// The major that stylesheet's own markers ask for.
    pub stylesheet_major: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discovery {
    pub package_root: PathBuf,
    pub workspace_root: PathBuf,
    pub stylesheet: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub tailwind_version: Option<String>,
    /// The Tailwind major version detected from the project itself — a strong v4
    /// CSS marker, then the `package.json`/installed range, then the weak v3
    /// `@tailwind` marker — *before* any `tailwind_version` override. `None` when
    /// nothing was detected.
    ///
    /// Not a version source of its own: [`project_order_for`] copies it out of
    /// the parsed [`ThemeModel::version`], and [`discover_project`] falls back to
    /// the manifest major because it does not load a theme. It exists so a
    /// caller can report "this is a v3 project" even when the engine in use has a
    /// different version — `tailwind_order = rust` always builds v4.
    pub project_version: Option<u32>,
    /// The design system is missing something the project's JavaScript would
    /// have contributed (`@plugin`/`@config`/`tailwind.config.*`), or part of its
    /// CSS graph could not be read or resolved. `dotfmt` never executes that
    /// code, so the resulting order is incomplete and must not be presented as
    /// the project's own.
    ///
    /// [`project_order_for`] fills this from the parsed stylesheet graph, which
    /// includes `@import`/`@reference`; [`discover_project`] also reports a
    /// truncated discovery scan, plus what the entry stylesheet itself says,
    /// because it does not load a theme.
    ///
    /// A set, not a boolean: both causes can be active, and a notice that names
    /// one must not hide the other. See [`Self::design_incomplete_causes`].
    pub design_incomplete: DesignIncomplete,
    /// The chosen stylesheet belongs to another package and disagrees with this
    /// package's own `tailwindcss` range. Reported unconditionally, because the
    /// resulting order is not the one `package.json` promises.
    pub version_conflict: Option<VersionConflict>,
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
    /// See [`Discovery::design_incomplete`]. Derived from the parsed stylesheet
    /// graph (including `@import`/`@reference`) and the discovered config.
    pub design_incomplete: DesignIncomplete,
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
    #[error(
        "Tailwind v3 project {} needs its JavaScript config for tailwind_order = project, and JavaScript is never executed; use tailwind_order = auto, or set tailwind_version = 3 to select the native v3 order",
        .0.display()
    )]
    V3Order(PathBuf),
    #[error("Tailwind design system: {0}")]
    Engine(String),
}

impl Discovery {
    fn from_entry(entry: stylesheet::EntryDiscovery) -> Self {
        let mut design_incomplete = entry.design_incomplete;
        if entry.config.is_some() {
            design_incomplete.insert(DesignIncomplete::JAVASCRIPT);
        }
        if let Some(path) = entry.stylesheet.as_deref() {
            design_incomplete.insert(entry_stylesheet_causes(path));
        }
        Self {
            package_root: entry.package_root,
            workspace_root: entry.workspace_root,
            stylesheet: entry.stylesheet,
            config: entry.config,
            tailwind_version: entry.package_version,
            project_version: entry.package_major,
            design_incomplete,
            version_conflict: entry.version_conflict,
            warnings: entry.warnings,
            dependencies: entry.dependencies,
            missing: entry.missing,
        }
    }

    /// Why [`Self::design_incomplete`] is set.
    ///
    /// A notice is suppressed only when *every* active cause has already been
    /// stated by another notice, so callers must reason over the set instead of
    /// a boolean: a v3 project can be incomplete because of its JavaScript
    /// config *and* because of an unreadable `@import` at the same time.
    pub fn design_incomplete_causes(&self) -> DesignIncomplete {
        self.design_incomplete
    }

    /// Whether the design system is incomplete at all.
    pub fn is_design_incomplete(&self) -> bool {
        !self.design_incomplete.is_empty()
    }
}

/// The causes the *entry stylesheet itself* declares.
///
/// This is the answer [`discover_project`] always gives: the directives of the
/// entry file alone, never of imported files, so it does not depend on whether
/// an earlier call happened to parse (and cache) the whole theme. Reading the
/// file unconditionally is deliberate — a cached graph answer made
/// `discover_project` report an imported `@plugin` (or an imported broken
/// `@import`) only when the cache happened to be warm.
///
/// [`project_order_for`] replaces it with the theme-derived set, which covers the
/// whole directive graph.
fn entry_stylesheet_causes(path: &Path) -> DesignIncomplete {
    if stylesheet::has_javascript_directives(path) {
        DesignIncomplete::JAVASCRIPT
    } else {
        DesignIncomplete::EMPTY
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
            design_incomplete: discovery.design_incomplete,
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

/// Resolve the ordering engine for `root`.
///
/// `version` is the `tailwind_version` override: [`Version::Auto`] keeps the
/// major detected from the project, [`Version::V3`] selects the native v3
/// order table, [`Version::V4`] the built-in v4 design.
#[allow(clippy::too_many_arguments)]
pub fn project_order_for(
    root: &Path,
    source: Option<&Path>,
    stylesheet: Option<&Path>,
    stylesheet_base: Option<&Path>,
    config: Option<&Path>,
    config_base: Option<&Path>,
    order: OrderSource,
    version: Version,
    _classes: &[String],
) -> Result<ProjectOrder, ProjectError> {
    let mut discovery = discover_project(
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
    let forced = match version {
        Version::Auto => None,
        Version::V3 => Some(3),
        Version::V4 => Some(4),
    };

    let mut warnings = discovery.warnings.clone();
    let engine = if matches!(order, OrderSource::Rust) {
        rust_engine(&mut discovery, forced, &mut warnings)?
    } else {
        match load_theme(&discovery, strict, &mut warnings)? {
            Some(theme) => {
                let effective = forced.or(theme.model.version);
                if strict && matches!(version, Version::Auto) && effective == Some(3) {
                    // `tailwind_order = project` promises the project's own
                    // order, which only its JavaScript config can produce.
                    // Silently using the native v3 table would be the M3 bug.
                    // An explicit `tailwind_version = 3` is the escape hatch:
                    // the caller has said which table it wants, and strict
                    // discovery still guarantees the project exists.
                    return Err(ProjectError::V3Order(discovery.package_root.clone()));
                }
                // The parsed theme is authoritative: it sees the whole
                // directive graph, not just the entry stylesheet.
                discovery.design_incomplete = theme.design_incomplete;
                discovery.project_version = theme.model.version.or(discovery.project_version);
                engine_for(
                    &theme,
                    EngineOptions {
                        prefix: theme.model.prefix.clone(),
                        important: theme.model.important,
                        // The detected or forced version: `Some(3)` selects the
                        // native v3 order.
                        version: effective,
                    },
                    strict,
                    &mut warnings,
                )?
            }
            None if strict => {
                return Err(ProjectError::NotFound(discovery.package_root.clone()));
            }
            // Nothing to parse: no stylesheet and no config. A forced
            // `tailwind_version` still applies, and so does a version the
            // project itself declares — a `tailwindcss@^3` manifest without any
            // CSS is a v3 project, and handing it the v4 order used to be the
            // silent M3 mismatch. `NativeEngine::v3()` is `ProjectPartial`, so
            // unknown classes keep their input order. A bare project (no
            // manifest, no CSS) keeps the built-in v4 engine.
            None => match forced.or(discovery.project_version) {
                Some(3) => Arc::new(NativeEngine::v3()),
                _ => Arc::new(NativeEngine::default_v4()),
            },
        }
    };
    merge_warnings(&mut discovery.warnings, warnings);
    Ok(ProjectOrder { engine, discovery })
}

/// `tailwind_order = rust` uses the checked-in preset, never a project theme.
///
/// Discovery still runs: the class prefix and `important` flag are part of the
/// class syntax, so ignoring them would leave `tw:p-4 tw:m-2` unsorted. Theme
/// variables, utilities and variants are deliberately dropped from the order.
///
/// The order is a fixed reference order, but the *rewrites* still depend on
/// project facts, and those facts must not be replaced by
/// [`ThemeModel::default`]: canonicalizing `p-[10px]` to `p-2.5` is only sound
/// when `--spacing` is still the built-in `0.25rem`, and collapsing
/// `pt-2 pr-2 pb-2 pl-2` into `p-2` is only sound when the project does not
/// define `@utility p-*`. Both answers live in the theme that is dropped here,
/// so the dropped half is marked unprovable and the guards in the sorter fire.
///
/// The two halves are marked *separately*. Marking both whenever the theme is
/// non-empty over-reaches: a theme of colour variables only (`@theme {
/// --color-brand: red; }`) cannot define `@utility p-*`, so blocking the
/// collapse there throws away a rewrite that is provably safe. A bare project
/// keeps the plain engine, so `mt-[16px]` still canonicalizes.
fn rust_engine(
    discovery: &mut Discovery,
    forced: Option<u32>,
    warnings: &mut Vec<String>,
) -> Result<Arc<NativeEngine>, ProjectError> {
    let theme = load_theme(discovery, false, warnings)?;
    if let Some(theme) = &theme {
        // The reporting flags describe the project, not the engine, so they are
        // filled in for this mode too. The parsed theme is authoritative: it
        // sees the whole directive graph.
        discovery.design_incomplete = theme.design_incomplete;
        discovery.project_version = theme.model.version.or(discovery.project_version);
    }
    let (key, stamp, model, theme_variables, utilities) = match &theme {
        Some(theme) => (
            engine_key(theme),
            dependency_stamp(&theme.dependencies),
            ThemeModel {
                prefix: theme.model.prefix.clone(),
                important: theme.model.important,
                ..ThemeModel::default()
            },
            // Exactly the halves this engine drops: `theme` variables and
            // `@utility` definitions are not part of `model`, so each non-empty
            // one is a fact the engine cannot answer.
            !theme.model.theme.is_empty(),
            !theme.model.utilities.is_empty(),
        ),
        None => (
            discovery.package_root.clone(),
            dependency_stamp(&discovery.dependencies),
            ThemeModel::default(),
            false,
            false,
        ),
    };
    let options = EngineOptions {
        prefix: model.prefix.clone(),
        important: model.important,
        version: forced,
    };
    let kind = EngineKind::Stripped {
        theme_variables,
        utilities,
    };
    if options.prefix.is_none() && !options.important && options.version.is_none() {
        // Nothing from the project applies to the class syntax; keep the plain
        // built-in engine so the caller keeps its built-in origin and behaviour.
        // The unprovable markers are free, so they are kept for the rewrites.
        return Ok(Arc::new(kind.apply(NativeEngine::default_v4())));
    }
    engine_cached(key, stamp, &model, options, false, kind, false, warnings)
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
            // A discovered `tailwind.config.*` is JavaScript this crate never
            // executes.
            design_incomplete: discovery
                .design_incomplete
                .union(DesignIncomplete::JAVASCRIPT),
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
                // Nothing could be read: every `@theme`/`@utility` the project
                // declares is missing from the engine.
                design_incomplete: discovery
                    .design_incomplete
                    .union(DesignIncomplete::STYLESHEET_GRAPH),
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
    // Discovery already knows what the entry stylesheet says about
    // `@plugin`/`@config` and whether its scan was truncated; the graph walk
    // below adds everything reachable only through `@import`/`@reference`.
    let mut incomplete = discovery.design_incomplete;
    merge_stylesheet_file(
        path,
        discovery,
        &mut model,
        &mut seen,
        0,
        &mut theme_warnings,
        &mut incomplete,
    );
    model.version = version;
    warnings.extend(theme_warnings.iter().cloned());

    let theme = ProjectTheme {
        stylesheet: Some(path.to_path_buf()),
        config: discovery.config.clone(),
        package_root: discovery.package_root.clone(),
        dependencies: discovery.dependencies.clone(),
        model,
        design_incomplete: incomplete,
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

/// The `@import`/`@reference` depth this module follows. Deeper graphs are
/// truncated, which makes the design system incomplete rather than silently
/// shorter.
const MAX_THEME_IMPORT_DEPTH: usize = 16;

fn merge_stylesheet_file(
    path: &Path,
    discovery: &Discovery,
    model: &mut ThemeModel,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
    warnings: &mut Vec<String>,
    incomplete: &mut DesignIncomplete,
) {
    if depth > MAX_THEME_IMPORT_DEPTH {
        // Truncating the graph drops whatever `@theme`/`@utility` the deeper
        // files declare, so the result is not the project's design system.
        *incomplete |= DesignIncomplete::STYLESHEET_GRAPH;
        warnings.push(format!(
            "Tailwind @import depth limit ({MAX_THEME_IMPORT_DEPTH}) reached at {}; the design system is incomplete",
            path.display()
        ));
        return;
    }
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(path.clone()) {
        return;
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(source) => {
            *incomplete |= DesignIncomplete::STYLESHEET_GRAPH;
            warnings.push(format!(
                "cannot read imported Tailwind stylesheet {}: {source}",
                path.display()
            ));
            return;
        }
    };
    let parsed = parse::parse_with_metadata(&text, None);
    // `@plugin`/`@config` are JavaScript this crate never executes, so the
    // design system is missing whatever they would have contributed. This is
    // the JavaScript cause, not the CSS-graph one: the notice names them
    // separately.
    if !parsed.plugins.is_empty() || !parsed.configs.is_empty() {
        *incomplete |= DesignIncomplete::JAVASCRIPT;
    }

    for import in &parsed.imports {
        if is_tailwind_specifier(&import.specifier) {
            continue;
        }
        merge_directive_target(
            &path,
            &import.specifier,
            "@import",
            discovery,
            model,
            seen,
            depth,
            warnings,
            incomplete,
        );
    }
    for reference in &parsed.references {
        if is_tailwind_specifier(&reference.specifier) {
            continue;
        }
        merge_directive_target(
            &path,
            &reference.specifier,
            "@reference",
            discovery,
            model,
            seen,
            depth,
            warnings,
            incomplete,
        );
    }
    for plugin in &parsed.plugins {
        let missing = matches!(
            stylesheet::resolve_project_specifier(
                &path,
                &plugin.specifier,
                &discovery.package_root,
                &discovery.workspace_root,
            ),
            stylesheet::SpecifierOutcome::Missing
        );
        warnings.push(format!(
            "JavaScript @plugin \"{}\" in {}{} is not executed",
            plugin.specifier,
            path.display(),
            if missing { " (missing)" } else { "" }
        ));
    }
    for config in &parsed.configs {
        let missing = matches!(
            stylesheet::resolve_project_specifier(
                &path,
                &config.specifier,
                &discovery.package_root,
                &discovery.workspace_root,
            ),
            stylesheet::SpecifierOutcome::Missing
        );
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

/// Follow one `@import`/`@reference` target.
///
/// A target that is *dropped* makes the design system incomplete: the file may
/// have declared `@theme`, `@utility` or `@custom-variant`. A resolvable target
/// that is a directory or not CSS used to be dropped with no warning at all,
/// which is the silent half of C3.
///
/// A remote specifier is not a dropped target. Tailwind itself does not follow
/// `@import url("https://fonts.googleapis.com/…")`, `@import "https://…"` or
/// `data:` URIs, so skipping one is the correct behaviour and says nothing about
/// the design system. Treating it like a failure disabled sorting and printed an
/// alarm for one of the most common lines in a real stylesheet.
#[allow(clippy::too_many_arguments)]
fn merge_directive_target(
    origin: &Path,
    specifier: &str,
    directive: &str,
    discovery: &Discovery,
    model: &mut ThemeModel,
    seen: &mut HashSet<PathBuf>,
    depth: usize,
    warnings: &mut Vec<String>,
    incomplete: &mut DesignIncomplete,
) {
    let resolved = match stylesheet::resolve_project_specifier(
        origin,
        specifier,
        &discovery.package_root,
        &discovery.workspace_root,
    ) {
        stylesheet::SpecifierOutcome::Local(path) => path,
        stylesheet::SpecifierOutcome::Remote => return,
        stylesheet::SpecifierOutcome::Missing => {
            *incomplete |= DesignIncomplete::STYLESHEET_GRAPH;
            warnings.push(format!(
                "unresolved {directive} \"{specifier}\" in {}",
                origin.display()
            ));
            return;
        }
    };
    if !resolved.is_file() {
        *incomplete |= DesignIncomplete::STYLESHEET_GRAPH;
        warnings.push(format!(
            "{directive} \"{specifier}\" in {} resolves to {}, which is not a file",
            origin.display(),
            resolved.display()
        ));
        return;
    }
    if !is_css(&resolved) {
        *incomplete |= DesignIncomplete::STYLESHEET_GRAPH;
        warnings.push(format!(
            "{directive} \"{specifier}\" in {} resolves to {}, which is not a stylesheet",
            origin.display(),
            resolved.display()
        ));
        return;
    }
    merge_stylesheet_file(
        &resolved,
        discovery,
        model,
        seen,
        depth + 1,
        warnings,
        incomplete,
    );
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

/// Build (or reuse) the design system for a parsed project theme.
///
/// Partial-ness is derived here from the parsed stylesheet (see
/// [`ProjectTheme::design_incomplete`]) and baked into the engine *before* it is
/// cached; a caller must never mark the returned engine afterwards, or the
/// cached copy would disagree with it.
fn engine_for(
    theme: &ProjectTheme,
    options: EngineOptions,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<Arc<NativeEngine>, ProjectError> {
    engine_cached(
        engine_key(theme),
        dependency_stamp(&theme.dependencies),
        &theme.model,
        options,
        !theme.design_incomplete.is_empty(),
        EngineKind::Full,
        strict,
        warnings,
    )
}

fn engine_key(theme: &ProjectTheme) -> PathBuf {
    theme
        .stylesheet
        .clone()
        .or_else(|| theme.config.clone())
        .unwrap_or_else(|| theme.package_root.clone())
}

/// Which model an engine was built from.
///
/// [`engine_cached`] compares this alongside the key, so a stripped
/// `tailwind_order = rust` engine is never handed to a `tailwind_order = auto`
/// caller that discovers the same stylesheet (monorepo, or an LSP session with
/// nested dotfiles) — or the other way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineKind {
    /// The full parsed [`ThemeModel`], as built for `auto`/`project`.
    Full,
    /// `tailwind_order = rust`: `prefix`/`important` only.
    ///
    /// The two dropped theme halves are tracked separately, because the markers
    /// they justify are not the same: `@theme` variables are the only reason to
    /// distrust `--spacing` (canonicalization), `@utility` definitions are the
    /// only reason to distrust a collapse target. Marking both whenever either
    /// exists disabled the collapse for a colour-only theme, which cannot define
    /// `@utility p-*`. Both flags are part of the cache key, or a cached engine
    /// could be reused with the wrong markers.
    Stripped {
        theme_variables: bool,
        utilities: bool,
    },
}

impl EngineKind {
    /// Apply the unprovable markers this kind was built with.
    fn apply(self, mut engine: NativeEngine) -> NativeEngine {
        if let Self::Stripped {
            theme_variables,
            utilities,
        } = self
        {
            if theme_variables {
                engine = engine.mark_theme_variables_unprovable();
            }
            if utilities {
                engine = engine.mark_utilities_unprovable();
            }
        }
        engine
    }
}

/// The engine cache keyed by its inputs.
///
/// The key must cover everything the engine is built from: the stylesheet or
/// config path, its dependency stamp, the [`EngineOptions`] (`prefix`,
/// `important`, `version`), the derived partial flag, and the [`EngineKind`].
/// Keying on the file alone would hand a `tailwind_version = 3` caller a cached
/// v4 engine, or a `tailwind_order = auto` caller the stripped `rust` engine.
#[allow(clippy::too_many_arguments)]
fn engine_cached(
    key: PathBuf,
    stamp: Vec<(PathBuf, FileStamp)>,
    model: &ThemeModel,
    options: EngineOptions,
    partial: bool,
    kind: EngineKind,
    strict: bool,
    warnings: &mut Vec<String>,
) -> Result<Arc<NativeEngine>, ProjectError> {
    {
        let cache = engine_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.get(&key)
            && entry.stamp == stamp
            && entry.options == options
            && entry.partial == partial
            && entry.kind == kind
        {
            return Ok(Arc::clone(&entry.engine));
        }
    }
    let engine = match NativeEngine::from_theme(model, options.clone()) {
        Ok(engine) => {
            let engine = kind.apply(engine);
            Arc::new(if partial {
                engine.mark_partial()
            } else {
                engine
            })
        }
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
                options,
                partial,
                kind,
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
    options: EngineOptions,
    partial: bool,
    kind: EngineKind,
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

/// The Tailwind major version in a `package.json` range or an installed
/// version string: `^4.1.0`, `~3`, `4.0.0`, `v3.4.17` and
/// `tailwindcss@3.4.17` all resolve.
pub fn version_major(version: &str) -> Option<u32> {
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
            Version::Auto,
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
            Version::Auto,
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
            Version::Auto,
            &[],
        )
        .expect_err("no stylesheet");
        assert!(matches!(error, ProjectError::NotFound(_)), "{error}");
    }

    #[test]
    fn rust_order_never_needs_a_project() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        let order = project_order_for(
            root,
            None,
            None,
            None,
            None,
            None,
            OrderSource::Rust,
            Version::Auto,
            &[],
        )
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
