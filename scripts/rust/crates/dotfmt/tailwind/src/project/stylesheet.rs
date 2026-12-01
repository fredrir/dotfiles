//! Pure-Rust project entry discovery.
//!
//! The scanner never leaves the project/workspace roots, never executes
//! project code, and treats every lookup as best effort. Directives are parsed
//! as CSS at-rules instead of being found with substring or quoted-string
//! searches, so comments and arbitrary string literals cannot fake an import.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::config::Config;
use crate::project::parse::{self, ParsedStylesheet};
use crate::project::{DesignIncomplete, MissingPath, VersionConflict};

pub const TAILWIND_CONFIG_NAMES: &[&str] = &[
    "tailwind.config.js",
    "tailwind.config.cjs",
    "tailwind.config.mjs",
    "tailwind.config.ts",
    "tailwind.config.cts",
    "tailwind.config.mts",
];
const ROOT_STYLESHEET_NAMES: &[&str] = &["globals.css", "app.css", "tailwind.css", "index.css"];
const NESTED_STYLESHEET_NAMES: &[&str] = &["globals.css", "app.css", "tailwind.css", "index.css"];
const STYLE_DIRECTORIES: &[&str] = &[
    "styles",
    "src/styles",
    "resources/css",
    "assets/css",
    "src/app",
    "app",
];
const SKIPPED_DIRECTORIES: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".cache",
    ".output",
    "coverage",
    "target",
    "vendor",
    ".git",
];
const MAX_IMPORT_DEPTH: usize = 12;
const MAX_IMPORT_FILES: usize = 256;
const MAX_SCAN_FILES: usize = 20_000;
const MAX_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const SCAN_TTL: Duration = Duration::from_millis(750);
const WORKSPACE_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct EntryDiscovery {
    pub stylesheet: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub package_root: PathBuf,
    pub workspace_root: PathBuf,
    pub package_version: Option<String>,
    pub package_major: Option<u32>,
    /// The selected stylesheet belongs to another package and its version
    /// markers disagree with this package's declared major.
    pub version_conflict: Option<VersionConflict>,
    /// Discovery itself hit a limit (stylesheet scan or dependency walk), so a
    /// file the project would have contributed may be missing from this result.
    /// Feeds [`crate::project::Discovery::design_incomplete`].
    pub design_incomplete: DesignIncomplete,
    pub warnings: Vec<String>,
    pub missing: Vec<MissingPath>,
    pub dependencies: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
struct Candidate {
    path: PathBuf,
    stage: u8,
    depth: usize,
    distance: usize,
}

pub fn discover_entry(root: &Path, source: Option<&Path>, config: &Config) -> EntryDiscovery {
    let root = canonicalize(&absolute(root));
    let source = source.map(|path| canonicalize(&absolute(path)));
    let start = source
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(root.as_path());
    let package_root = nearest_package_root(start)
        .filter(|path| !is_home_dir(path))
        .unwrap_or_else(|| root.clone());
    let has_manifest = package_root.join("package.json").is_file();
    let workspace_root = if has_manifest {
        find_workspace_root(&package_root)
    } else {
        package_root.clone()
    };
    let package_version = tailwind_version(&package_root);
    let package_major = package_version
        .as_deref()
        .and_then(crate::project::version_major);
    let mut warnings = Vec::new();
    let mut missing = Vec::new();
    // Set when a scan or import limit truncated discovery: a stylesheet the
    // project would have contributed may be missing, so the design system this
    // results in must not be presented as complete.
    let mut design_incomplete = DesignIncomplete::EMPTY;

    if !has_manifest && is_home_dir(&package_root) {
        warnings.push(
            "no package.json found; skipping the recursive Tailwind stylesheet scan under the home directory"
                .to_owned(),
        );
    }

    let explicit_stylesheet = configured_path(
        &package_root,
        &workspace_root,
        config.stylesheet.as_deref(),
        config.stylesheet_base.as_deref(),
        "stylesheet",
        &mut warnings,
        &mut missing,
    );
    let explicit_config = configured_path(
        &package_root,
        &workspace_root,
        config.config_file.as_deref(),
        config.config_base.as_deref(),
        "config",
        &mut warnings,
        &mut missing,
    );

    let explicit_stylesheet_configured = explicit_stylesheet.is_some();
    let explicit_parsed = explicit_stylesheet.as_deref().and_then(read_parsed);
    let explicit_is_v3 = explicit_parsed
        .as_ref()
        .is_some_and(|parsed| parsed.has_v3_marker && !is_v4_stylesheet(parsed));
    let explicit_is_v4 = explicit_parsed.as_ref().is_some_and(is_v4_stylesheet);

    let discovered_config = find_config_between(&package_root, &workspace_root);
    let mut stylesheet = None;
    let mut config_path = None;

    match package_major {
        Some(3) => {
            config_path = explicit_config.or(discovered_config);
            if let Some(stylesheet_path) = explicit_stylesheet {
                stylesheet = Some(stylesheet_path);
                if config_path.is_some() {
                    warnings.push(
                        "tailwind_stylesheet is used for status only for Tailwind v3; the JavaScript config is not executed"
                            .to_owned(),
                    );
                }
            } else {
                let (found, truncated) = discover_stylesheet(
                    source.as_deref(),
                    &package_root,
                    &workspace_root,
                    &mut warnings,
                );
                design_incomplete.insert(DesignIncomplete::stylesheet_graph(truncated));
                stylesheet = found;
            }
        }
        Some(4) => {
            if explicit_config.is_some() {
                warnings.push(
                    "tailwind_config is ignored for Tailwind v4; using tailwind_stylesheet"
                        .to_owned(),
                );
            } else if discovered_config.is_some() {
                warnings.push(
                    "tailwind.config.* was found, but a Tailwind v4 stylesheet takes precedence; JavaScript configs are not executed"
                        .to_owned(),
                );
            }
            stylesheet = match explicit_stylesheet {
                Some(path) => Some(path),
                None => {
                    let (found, truncated) = discover_stylesheet(
                        source.as_deref(),
                        &package_root,
                        &workspace_root,
                        &mut warnings,
                    );
                    design_incomplete.insert(DesignIncomplete::stylesheet_graph(truncated));
                    found
                }
            };
        }
        _ => {
            if let Some(stylesheet_path) = explicit_stylesheet {
                stylesheet = Some(stylesheet_path);
                if explicit_is_v3 {
                    config_path = explicit_config.or(discovered_config);
                } else if explicit_config.is_some() {
                    warnings.push(
                        "both tailwind_stylesheet and tailwind_config are set; using the stylesheet"
                            .to_owned(),
                    );
                }
            } else if let Some(stylesheet_path) = explicit_config {
                let (found, truncated) = discover_stylesheet(
                    source.as_deref(),
                    &package_root,
                    &workspace_root,
                    &mut warnings,
                );
                design_incomplete.insert(DesignIncomplete::stylesheet_graph(truncated));
                let found_is_v4 = found
                    .as_deref()
                    .and_then(read_parsed)
                    .as_ref()
                    .is_some_and(is_v4_stylesheet);
                if found_is_v4 {
                    warnings.push(
                        "tailwind_config is ignored because a Tailwind v4 stylesheet was found"
                            .to_owned(),
                    );
                    stylesheet = found;
                } else {
                    config_path = Some(stylesheet_path);
                    stylesheet = found;
                }
            } else {
                let (found, truncated) = discover_stylesheet(
                    source.as_deref(),
                    &package_root,
                    &workspace_root,
                    &mut warnings,
                );
                design_incomplete.insert(DesignIncomplete::stylesheet_graph(truncated));
                if let Some(found) = found {
                    let found_is_v3 = read_parsed(&found)
                        .as_ref()
                        .is_some_and(|parsed| parsed.has_v3_marker && !is_v4_stylesheet(parsed));
                    if found_is_v3 {
                        config_path = discovered_config;
                    } else if discovered_config.is_some() {
                        warnings.push(
                            "tailwind.config.* was found, but a Tailwind v4 stylesheet takes precedence"
                                .to_owned(),
                        );
                    }
                    stylesheet = Some(found);
                } else {
                    config_path = discovered_config;
                }
            }
        }
    }

    if let Some(config_path) = config_path.as_ref() {
        warnings.push(format!(
            "JavaScript Tailwind config {} is not executed; using the built-in order",
            config_path.display()
        ));
    }
    if package_major == Some(3) {
        warnings.push(
            "tailwindcss 3.x detected; Tailwind v3 JavaScript configs are not executed, and a Tailwind v4 stylesheet still selects the v4 design system"
                .to_owned(),
        );
    } else if package_major.is_none() && config_path.is_some() && stylesheet.is_none() {
        warnings.push(
            "Tailwind v3 config detected; the JavaScript config is not executed, so the native v3 order is used"
                .to_owned(),
        );
    }
    if explicit_is_v4 && explicit_is_v3 {
        warnings.push(
            "stylesheet contains both v3 @tailwind and v4 markers; treating it as v4".to_owned(),
        );
    }

    if let Some(stylesheet_path) = stylesheet.as_deref()
        && !explicit_stylesheet_configured
        && !stylesheet_path.starts_with(&package_root)
    {
        warnings.push(format!(
            "Tailwind stylesheet {} is outside the source package {}; using the nearest workspace candidate",
            stylesheet_path.display(),
            package_root.display()
        ));
    }

    // A stylesheet discovered in a *different* package decides the order too.
    // That is correct when its markers disagree with this package's manifest (a
    // v4 stylesheet beats a `^3` range), but until now only `--verbose`
    // admitted it, so a v3 package sorted with a sibling's v4 table looked
    // healthy. The caller reports this unconditionally.
    let version_conflict = stylesheet.as_deref().and_then(|stylesheet_path| {
        let declared = package_major?;
        if stylesheet_path.starts_with(&package_root) {
            return None;
        }
        let detected = detect_version(None, &read_parsed(stylesheet_path)?, false)?;
        (detected != declared).then(|| VersionConflict {
            package_version: package_version
                .clone()
                .unwrap_or_else(|| declared.to_string()),
            package_major: declared,
            stylesheet: stylesheet_path.to_path_buf(),
            stylesheet_major: detected,
        })
    });

    let (dependencies, dependencies_truncated) = css_dependencies(
        stylesheet.as_deref(),
        config_path.as_deref(),
        &package_root,
        &workspace_root,
    );
    if dependencies_truncated {
        design_incomplete.insert(DesignIncomplete::STYLESHEET_GRAPH);
        warnings.push(format!(
            "Tailwind @import graph of {} hit its depth/file limit; the design system is incomplete",
            package_root.display()
        ));
    }
    warnings.dedup();

    EntryDiscovery {
        stylesheet,
        config: config_path,
        package_root,
        workspace_root,
        package_version,
        package_major,
        design_incomplete,
        version_conflict,
        warnings,
        missing,
        dependencies,
    }
}

pub fn detect_version(
    package_major: Option<u32>,
    parsed: &ParsedStylesheet,
    config_present: bool,
) -> Option<u32> {
    // Precedence, strongest first:
    // 1. a strong v4 CSS marker: the stylesheet is written for v4 whatever the
    //    manifest range says, so `^3` + `@import "tailwindcss"` is a v4 project;
    // 2. the `package.json`/installed `tailwindcss` major;
    // 3. the weak v3 `@tailwind` marker or a discovered JavaScript config;
    // 4. unknown.
    if is_v4_stylesheet(parsed) {
        return Some(4);
    }
    if package_major.is_some() {
        return package_major;
    }
    if parsed.has_v3_marker || config_present {
        Some(3)
    } else {
        None
    }
}

fn is_v4_stylesheet(parsed: &ParsedStylesheet) -> bool {
    parsed.has_tailwind_import || parsed.has_v4_marker
}

/// Whether `path` carries `@plugin`/`@config` directives.
///
/// Both name JavaScript that this crate never executes, so a design system
/// parsed from that stylesheet is incomplete. Only the file itself is read;
/// [`crate::project::discover`] follows the directive graph.
pub(crate) fn has_javascript_directives(path: &Path) -> bool {
    read_parsed(path).is_some_and(|parsed| !parsed.plugins.is_empty() || !parsed.configs.is_empty())
}

fn is_entry_stylesheet(parsed: &ParsedStylesheet) -> bool {
    parsed.has_tailwind_import
        || parsed.has_v3_marker
        || !parsed.model.theme.is_empty()
        || !parsed.model.utilities.is_empty()
        || !parsed.model.variants.is_empty()
        || !parsed.plugins.is_empty()
        || !parsed.configs.is_empty()
        || !parsed.sources.is_empty()
}

/// Find the entry stylesheet.
///
/// The `bool` reports that a limit (stylesheet scan or import walk) truncated the
/// candidate search, so the winner may not be the real entry.
fn discover_stylesheet(
    source: Option<&Path>,
    package_root: &Path,
    workspace_root: &Path,
    warnings: &mut Vec<String>,
) -> (Option<PathBuf>, bool) {
    let mut candidates = Vec::new();
    let mut truncated = false;
    if let Some(source) = source {
        let source = canonicalize(source);
        if is_css(&source) {
            if read_parsed(&source)
                .as_ref()
                .is_some_and(is_entry_stylesheet)
            {
                candidates.push(Candidate {
                    path: source.clone(),
                    stage: 1,
                    depth: 0,
                    distance: 0,
                });
            }
            let mut seen = HashSet::from([source.clone()]);
            let mut queue = VecDeque::from([(source, 0usize)]);
            while let Some((origin, depth)) = queue.pop_front() {
                if depth >= MAX_IMPORT_DEPTH || seen.len() >= MAX_IMPORT_FILES {
                    truncated = true;
                    continue;
                }
                let Some(parsed) = read_parsed(&origin) else {
                    continue;
                };
                for reference in parsed.imports.iter().chain(parsed.references.iter()) {
                    if !is_css_specifier(&reference.specifier) {
                        continue;
                    }
                    let Some(path) = resolve_specifier_in(
                        &origin,
                        &reference.specifier,
                        package_root,
                        workspace_root,
                    )
                    .local() else {
                        continue;
                    };
                    let path = canonicalize(&path);
                    if !path.is_file() || !seen.insert(path.clone()) {
                        continue;
                    }
                    if read_parsed(&path).as_ref().is_some_and(is_entry_stylesheet) {
                        candidates.push(Candidate {
                            path: path.clone(),
                            stage: 2,
                            depth: depth + 1,
                            distance: 0,
                        });
                    }
                    queue.push_back((path, depth + 1));
                }
            }
        }
    }

    for path in package_styles(package_root) {
        candidates.push(Candidate {
            path,
            stage: 3,
            depth: 0,
            distance: 0,
        });
    }
    for path in conventional_styles(package_root) {
        if read_parsed(&path).as_ref().is_some_and(is_entry_stylesheet) {
            candidates.push(Candidate {
                path,
                stage: 4,
                depth: 0,
                distance: 0,
            });
        }
    }
    if workspace_root != package_root {
        for path in conventional_styles(workspace_root) {
            if read_parsed(&path).as_ref().is_some_and(is_entry_stylesheet) {
                candidates.push(Candidate {
                    path,
                    stage: 6,
                    depth: 0,
                    distance: 0,
                });
            }
        }
        for path in package_styles(workspace_root) {
            candidates.push(Candidate {
                path,
                stage: 6,
                depth: 0,
                distance: 0,
            });
        }
    }
    if !is_home_dir(package_root) {
        let (styles, scan_truncated) = cached_project_styles(package_root);
        if scan_truncated {
            truncated = true;
            warnings.push(format!(
                "Tailwind stylesheet scan of {} hit its file/size limit; a stylesheet may be missing",
                package_root.display()
            ));
        }
        for path in styles {
            candidates.push(Candidate {
                path,
                stage: 5,
                depth: 0,
                distance: 0,
            });
        }
    }

    let source_base = source.and_then(Path::parent).unwrap_or(package_root);
    let mut best: BTreeMap<PathBuf, (u8, usize, usize)> = BTreeMap::new();
    for mut candidate in candidates {
        candidate.path = canonicalize(&candidate.path);
        if !candidate.path.is_file() {
            continue;
        }
        candidate.distance =
            path_distance(source_base, candidate.path.parent().unwrap_or(package_root));
        let rank = (candidate.stage, candidate.depth, candidate.distance);
        best.entry(candidate.path.clone())
            .and_modify(|current| {
                if rank < *current {
                    *current = rank;
                }
            })
            .or_insert(rank);
    }
    let mut candidates: Vec<Candidate> = best
        .into_iter()
        .map(|(path, (stage, depth, distance))| Candidate {
            path,
            stage,
            depth,
            distance,
        })
        .collect();
    candidates.sort_by(|left, right| {
        (left.stage, left.depth, left.distance, &left.path).cmp(&(
            right.stage,
            right.depth,
            right.distance,
            &right.path,
        ))
    });

    let Some(winner) = candidates.first() else {
        return (None, truncated);
    };
    if candidates.len() > 1 {
        let others = candidates
            .iter()
            .skip(1)
            .take(5)
            .map(|candidate| candidate.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let more = candidates.len().saturating_sub(6);
        warnings.push(format!(
            "multiple Tailwind stylesheet candidates found; using {} nearest to the source (also found {others}{})",
            winner.path.display(),
            if more > 0 {
                format!(", and {more} more")
            } else {
                String::new()
            }
        ));
    }
    (Some(winner.path.clone()), truncated)
}

/// What a `@import`/`@reference`/plugin specifier names.
///
/// The third outcome is the point: a specifier this resolver must not follow is
/// not a problem with the project. Treating both as "unresolved" made a single
/// `@import url("https://fonts.googleapis.com/…")` line disable sorting and
/// print an alarm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpecifierOutcome {
    /// A path inside the project that exists.
    Local(PathBuf),
    /// A specifier Tailwind itself does not follow either: an absolute URL
    /// (`https://…`, `//…`), a `data:` URI, or any other scheme, which includes
    /// the `url(…)` forms Tailwind skips. Never a design-system problem.
    Remote,
    /// A relative or bare specifier that should have resolved and did not.
    Missing,
}

impl SpecifierOutcome {
    /// The resolved path, when there is one.
    pub fn local(self) -> Option<PathBuf> {
        match self {
            Self::Local(path) => Some(path),
            Self::Remote | Self::Missing => None,
        }
    }
}

pub fn resolve_specifier(origin: &Path, specifier: &str, root: &Path) -> SpecifierOutcome {
    resolve_specifier_in(origin, specifier, root, root)
}

/// Resolve an `@import`/`@reference`/plugin specifier against the package and
/// workspace roots, including simple workspace package names.
pub(crate) fn resolve_project_specifier(
    origin: &Path,
    specifier: &str,
    package_root: &Path,
    workspace_root: &Path,
) -> SpecifierOutcome {
    resolve_specifier_in(origin, specifier, package_root, workspace_root)
}

/// Whether `specifier` names a resource outside the project.
///
/// An absolute URL scheme (`https:`, `data:`, `ftp:`, …) or a protocol-relative
/// `//host/…` is remote. Tailwind does not fetch these either, so the resolver
/// reports them as [`SpecifierOutcome::Remote`] instead of a failure.
fn is_remote_specifier(specifier: &str) -> bool {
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

fn resolve_specifier_in(
    origin: &Path,
    specifier: &str,
    package_root: &Path,
    workspace_root: &Path,
) -> SpecifierOutcome {
    let specifier = specifier
        .split(['?', '#'])
        .next()
        .unwrap_or(specifier)
        .trim();
    if specifier.is_empty() {
        return SpecifierOutcome::Missing;
    }
    if is_remote_specifier(specifier) {
        return SpecifierOutcome::Remote;
    }
    let path = Path::new(specifier);
    let mut candidates = Vec::new();
    if path.is_absolute() {
        candidates.push(path.to_path_buf());
    } else if specifier.starts_with('.') {
        candidates.push(origin.parent().unwrap_or(origin).join(path));
    } else {
        for directory in [package_root, workspace_root] {
            candidates.push(directory.join("node_modules").join(path));
            candidates.push(directory.join(path));
        }
        for (name, directory) in workspace_index(workspace_root) {
            if let Some(rest) = specifier.strip_prefix(&name) {
                let rest = rest.strip_prefix('/').unwrap_or(rest);
                if rest.is_empty() {
                    candidates.push(directory.clone());
                } else {
                    candidates.push(directory.join(rest));
                }
            }
        }
    }
    candidates
        .into_iter()
        .find_map(|candidate| existing_path(&candidate))
        .map_or(SpecifierOutcome::Missing, SpecifierOutcome::Local)
}

fn existing_path(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(canonicalize(path));
    }
    if path.is_dir() && path.join("package.json").is_file() {
        return Some(canonicalize(path));
    }
    None
}

fn configured_path(
    package_root: &Path,
    workspace_root: &Path,
    path: Option<&Path>,
    base: Option<&Path>,
    kind: &'static str,
    warnings: &mut Vec<String>,
    missing: &mut Vec<MissingPath>,
) -> Option<PathBuf> {
    let path = path?;
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base {
        absolute(base).join(path)
    } else if workspace_root.join(path).is_file() {
        workspace_root.join(path)
    } else {
        package_root.join(path)
    };
    let resolved = absolute(&resolved);
    if resolved.is_file() {
        Some(canonicalize(&resolved))
    } else {
        warnings.push(format!(
            "configured Tailwind {kind} does not exist: {}",
            resolved.display()
        ));
        missing.push(match kind {
            "config" => MissingPath::Config(resolved),
            _ => MissingPath::Stylesheet(resolved),
        });
        None
    }
}

fn package_styles(root: &Path) -> Vec<PathBuf> {
    let Some(package) = read_package_json(root) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    if let Some(style) = package.get("style").and_then(serde_json::Value::as_str) {
        entries.push(style.to_owned());
    }
    if let Some(main) = package.get("main").and_then(serde_json::Value::as_str)
        && main.to_ascii_lowercase().ends_with(".css")
    {
        entries.push(main.to_owned());
    }
    if let Some(module) = package.get("module").and_then(serde_json::Value::as_str)
        && module.to_ascii_lowercase().ends_with(".css")
    {
        entries.push(module.to_owned());
    }
    if let Some(exports) = package.get("exports") {
        collect_css_exports(exports, &mut entries);
    }
    entries
        .into_iter()
        .filter(|entry| entry.to_ascii_lowercase().ends_with(".css"))
        .map(|entry| root.join(entry.trim_start_matches("./")))
        .filter_map(|path| existing_path(&path))
        .filter(|path| path.is_file())
        .collect()
}

fn collect_css_exports(value: &serde_json::Value, entries: &mut Vec<String>) {
    match value {
        serde_json::Value::String(entry) if entry.to_ascii_lowercase().ends_with(".css") => {
            entries.push(entry.clone());
        }
        serde_json::Value::Array(values) => {
            for value in values {
                collect_css_exports(value, entries);
            }
        }
        serde_json::Value::Object(values) => {
            for value in values.values() {
                collect_css_exports(value, entries);
            }
        }
        _ => {}
    }
}

fn conventional_styles(root: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for name in ROOT_STYLESHEET_NAMES {
        paths.push(root.join(name));
    }
    for name in [
        "src/globals.css",
        "src/app.css",
        "src/tailwind.css",
        "src/index.css",
        "src/main.css",
        "app/globals.css",
        "app/app.css",
        "app/tailwind.css",
        "resources/css/app.css",
        "assets/css/app.css",
    ] {
        paths.push(root.join(name));
    }
    for directory in STYLE_DIRECTORIES {
        paths.extend(read_directory_css(&root.join(directory)));
    }
    let mut seen = HashSet::new();
    paths.retain(|path| seen.insert(path.clone()));
    for name in NESTED_STYLESHEET_NAMES {
        paths.extend(shallow_named_styles(root, name));
    }
    paths
        .into_iter()
        .filter(|path| path.is_file())
        .map(|path| canonicalize(&path))
        .collect()
}

fn read_directory_css(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_css(path))
        .collect()
}

fn shallow_named_styles(root: &Path, name: &str) -> Vec<PathBuf> {
    let walker = ignore::WalkBuilder::new(root)
        .standard_filters(true)
        .require_git(false)
        .follow_links(false)
        .max_depth(Some(4))
        .filter_entry(project_entry)
        .build();
    walker
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
        .filter(|path| path.file_name().and_then(OsStr::to_str) == Some(name))
        .collect()
}

/// Every Tailwind-looking stylesheet under `root`, plus whether the scan hit a
/// limit before it covered the tree.
fn cached_project_styles(root: &Path) -> (Vec<PathBuf>, bool) {
    let modified = fs::metadata(root)
        .and_then(|metadata| metadata.modified())
        .ok();
    {
        let cache = scan_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = cache.get(root)
            && entry.inserted.elapsed() < SCAN_TTL
            && entry.modified == modified
        {
            return (entry.paths.clone(), entry.truncated);
        }
    }
    let (paths, truncated) = scan_project_styles(root);
    scan_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            root.to_path_buf(),
            ScanCache {
                inserted: Instant::now(),
                modified,
                paths: paths.clone(),
                truncated,
            },
        );
    (paths, truncated)
}

fn scan_project_styles(root: &Path) -> (Vec<PathBuf>, bool) {
    let walker = ignore::WalkBuilder::new(root)
        .standard_filters(true)
        .require_git(false)
        .follow_links(false)
        .max_depth(Some(16))
        .filter_entry(project_entry)
        .build();
    let mut paths = Vec::new();
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut truncated = false;
    for entry in walker.flatten() {
        files += 1;
        if files > MAX_SCAN_FILES || bytes > MAX_SCAN_BYTES {
            truncated = true;
            break;
        }
        let path = entry.path();
        if !entry.file_type().is_some_and(|kind| kind.is_file()) || !is_css(path) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        bytes = bytes.saturating_add(metadata.len());
        let Some(parsed) = read_parsed(path) else {
            continue;
        };
        if parsed.has_tailwind_import || is_entry_stylesheet(&parsed) {
            paths.push(canonicalize(path));
        }
    }
    paths.sort();
    paths.dedup();
    (paths, truncated)
}

fn project_entry(entry: &ignore::DirEntry) -> bool {
    entry.depth() == 0
        || !entry.file_name().to_str().is_some_and(|name| {
            SKIPPED_DIRECTORIES
                .iter()
                .any(|skipped| name.eq_ignore_ascii_case(skipped))
        })
}

#[derive(Clone, Debug)]
struct ScanCache {
    inserted: Instant,
    modified: Option<SystemTime>,
    paths: Vec<PathBuf>,
    truncated: bool,
}

fn scan_cache() -> &'static Mutex<HashMap<PathBuf, ScanCache>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, ScanCache>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Drop the cached gitignore-aware stylesheet scan.
pub fn clear_scan_cache() {
    scan_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    workspace_index_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
}

/// Drop every discovery cache owned by this module.
pub fn invalidate() {
    clear_scan_cache();
}

type WorkspaceIndex = Vec<(String, PathBuf)>;
type WorkspaceIndexCache = HashMap<PathBuf, (Instant, WorkspaceIndex)>;

fn workspace_index_cache() -> &'static Mutex<WorkspaceIndexCache> {
    static CACHE: OnceLock<Mutex<WorkspaceIndexCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn workspace_index(workspace_root: &Path) -> WorkspaceIndex {
    {
        let cache = workspace_index_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some((inserted, index)) = cache.get(workspace_root)
            && inserted.elapsed() < WORKSPACE_TTL
        {
            return index.clone();
        }
    }
    let index = scan_workspace_packages(workspace_root);
    workspace_index_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            workspace_root.to_path_buf(),
            (Instant::now(), index.clone()),
        );
    index
}

fn scan_workspace_packages(workspace_root: &Path) -> WorkspaceIndex {
    let mut packages = Vec::new();
    let mut seen = HashSet::new();
    for directory in workspace_package_directories(workspace_root) {
        if !seen.insert(directory.clone()) {
            continue;
        }
        let Some(package) = read_package_json(&directory) else {
            continue;
        };
        if let Some(name) = package.get("name").and_then(serde_json::Value::as_str) {
            packages.push((name.to_owned(), canonicalize(&directory)));
        }
    }
    packages.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    packages
}

fn workspace_package_directories(root: &Path) -> Vec<PathBuf> {
    let mut directories = vec![root.to_path_buf()];
    let mut patterns = Vec::new();
    if let Some(text) = read_to_string(&root.join("pnpm-workspace.yaml"))
        .or_else(|| read_to_string(&root.join("pnpm-workspace.yml")))
    {
        for line in text.lines() {
            let line = line.trim();
            let Some(value) = line.strip_prefix("- ") else {
                continue;
            };
            let value = value.trim().trim_matches(['\'', '"']);
            if !value.is_empty() && !value.starts_with('!') {
                patterns.push(value.to_owned());
            }
        }
    }
    if let Some(package) = read_package_json(root) {
        match package.get("workspaces") {
            Some(serde_json::Value::Array(values)) => {
                patterns.extend(
                    values
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_owned),
                );
            }
            Some(serde_json::Value::Object(value)) => {
                if let Some(serde_json::Value::Array(values)) = value.get("packages") {
                    patterns.extend(
                        values
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_owned),
                    );
                }
            }
            _ => {}
        }
    }
    if patterns.is_empty() {
        patterns.extend(["packages/*".to_owned(), "apps/*".to_owned()]);
    }
    for pattern in patterns {
        let Some((parent, name)) = pattern.rsplit_once('/') else {
            continue;
        };
        if name != "*" || parent.contains('*') {
            continue;
        }
        let Ok(entries) = fs::read_dir(root.join(parent)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && path.join("package.json").is_file() {
                directories.push(path);
            }
        }
    }
    directories
}

/// The Tailwind version a package can be sorted with.
///
/// Precedence: an installed `node_modules/tailwindcss` above the package wins
/// over a `package.json` range, and both are read from the *manifest chain* (see
/// [`manifest_chain`]) rather than from the nearest manifest alone. Whether the
/// root package happens to list `"workspaces"` must not change the answer, or
/// adding one key would silently switch a nested package from v4 to the v3
/// order.
///
/// `peerDependencies` is deliberately not consulted: a peer dependency
/// describes what the *consumer* must provide, so a library that peers on
/// `tailwindcss@^3` would otherwise sort its own source with the v3 table for
/// consumers that use v4.
fn tailwind_version(package_root: &Path) -> Option<String> {
    installed_tailwind_version(package_root).or_else(|| manifest_tailwind_version(package_root))
}

fn installed_tailwind_version(package_root: &Path) -> Option<String> {
    for directory in manifest_chain(package_root) {
        let path = directory
            .join("node_modules")
            .join("tailwindcss")
            .join("package.json");
        if let Some(version) = read_version(&path) {
            return Some(version);
        }
    }
    None
}

fn manifest_tailwind_version(package_root: &Path) -> Option<String> {
    for directory in manifest_chain(package_root) {
        let Some(package) = read_package_json(&directory) else {
            continue;
        };
        // `peerDependencies` is not here on purpose; see `tailwind_version`.
        for key in ["dependencies", "devDependencies", "optionalDependencies"] {
            if let Some(version) = package
                .get(key)
                .and_then(serde_json::Value::as_object)
                .and_then(|dependencies| dependencies.get("tailwindcss"))
                .and_then(serde_json::Value::as_str)
            {
                return Some(version.to_owned());
            }
        }
    }
    None
}

/// Every directory whose `package.json`/`node_modules` can describe Tailwind for
/// `package_root`: the package itself and every ancestor, bounded by the home
/// directory (exclusive).
///
/// Deliberately independent of [`find_workspace_root`]: a workspace marker
/// (`"workspaces"`, `pnpm-workspace.yaml`, …) decides where *stylesheets* and
/// *configs* are looked for, but not which Tailwind version this package is
/// sorted with. Stopping at the workspace root — or at the nearest manifest —
/// made the answer depend on whether the checkout root happened to list
/// `"workspaces"`, so adding one key silently switched a nested package from
/// the v4 order to the v3 one. Walking the whole chain is also what hoisting
/// means: a `tailwindcss` installed at the checkout root applies here.
fn manifest_chain(package_root: &Path) -> Vec<PathBuf> {
    let package_root = canonicalize(&absolute(package_root));
    let mut chain = Vec::new();
    let mut current = Some(package_root.as_path());
    while let Some(directory) = current {
        if is_home_dir(directory) {
            break;
        }
        chain.push(directory.to_path_buf());
        current = directory.parent();
    }
    chain
}

fn ancestor_chain(package_root: &Path, workspace_root: &Path) -> Vec<PathBuf> {
    let mut chain = Vec::new();
    let mut current = Some(package_root);
    while let Some(directory) = current {
        chain.push(directory.to_path_buf());
        if directory == workspace_root {
            break;
        }
        current = directory.parent();
    }
    chain
}

fn read_package_json(directory: &Path) -> Option<serde_json::Value> {
    let text = fs::read_to_string(directory.join("package.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn read_version(path: &Path) -> Option<String> {
    let package = read_package_json(path.parent()?)?;
    package
        .get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

fn find_config_between(package_root: &Path, workspace_root: &Path) -> Option<PathBuf> {
    for directory in ancestor_chain(package_root, workspace_root) {
        for name in TAILWIND_CONFIG_NAMES {
            let path = directory.join(name);
            if path.is_file() {
                return Some(canonicalize(&path));
            }
        }
    }
    None
}

fn nearest_package_root(start: &Path) -> Option<PathBuf> {
    let start = absolute(start);
    let mut current = Some(if start.is_file() {
        start.parent().unwrap_or(&start)
    } else {
        start.as_path()
    });
    while let Some(directory) = current {
        if directory.join("package.json").is_file() {
            return Some(canonicalize(directory));
        }
        current = directory.parent();
    }
    None
}

fn find_workspace_root(package_root: &Path) -> PathBuf {
    let package_root = canonicalize(&absolute(package_root));
    let mut current = Some(package_root.as_path());
    let mut git_root = None;
    while let Some(directory) = current {
        if has_workspace_marker(directory) {
            return canonicalize(directory);
        }
        if git_root.is_none() && directory.join(".git").exists() {
            git_root = Some(directory.to_path_buf());
        }
        if is_home_dir(directory) {
            break;
        }
        current = directory.parent();
    }
    git_root.map_or(package_root.clone(), |root| canonicalize(&root))
}

fn has_workspace_marker(directory: &Path) -> bool {
    if directory.join("pnpm-workspace.yaml").is_file()
        || directory.join("pnpm-workspace.yml").is_file()
        || directory.join("lerna.json").is_file()
        || directory.join("turbo.json").is_file()
        || directory.join("nx.json").is_file()
        || directory.join("rush.json").is_file()
    {
        return true;
    }
    read_package_json(directory).is_some_and(|package| package.get("workspaces").is_some())
}

fn is_home_dir(path: &Path) -> bool {
    std::env::var_os("HOME").is_some_and(|home| {
        let home = canonicalize(Path::new(&home));
        canonicalize(path) == home
    })
}

/// Every file the design system was parsed from, in a stable order.
///
/// The `bool` reports that a limit cut the walk short, so the list is not the
/// whole graph: [`crate::project::project_order_for`] stamps its caches with it
/// and a truncated list can hide a change, so callers must treat the design as
/// incomplete.
fn css_dependencies(
    stylesheet: Option<&Path>,
    config: Option<&Path>,
    package_root: &Path,
    workspace_root: &Path,
) -> (Vec<PathBuf>, bool) {
    let mut dependencies = Vec::new();
    let mut seen = HashSet::new();
    let mut truncated = false;
    if let Some(stylesheet) = stylesheet {
        truncated = collect_css_dependencies(
            stylesheet,
            &mut seen,
            &mut dependencies,
            0,
            package_root,
            workspace_root,
        );
    }
    if let Some(config) = config {
        let config = canonicalize(config);
        if seen.insert(config.clone()) {
            dependencies.push(config);
        }
    }
    dependencies.sort();
    dependencies.dedup();
    (dependencies, truncated)
}

/// Whether the walk hit a limit (`true`) instead of covering the whole graph.
fn collect_css_dependencies(
    origin: &Path,
    seen: &mut HashSet<PathBuf>,
    dependencies: &mut Vec<PathBuf>,
    depth: usize,
    package_root: &Path,
    workspace_root: &Path,
) -> bool {
    if depth >= MAX_IMPORT_DEPTH || seen.len() >= MAX_IMPORT_FILES {
        return true;
    }
    let origin = canonicalize(origin);
    if !seen.insert(origin.clone()) {
        return false;
    }
    dependencies.push(origin.clone());
    let Some(parsed) = read_parsed(&origin) else {
        return false;
    };
    let mut truncated = false;
    for reference in parsed.imports.iter().chain(parsed.references.iter()) {
        if !is_css_specifier(&reference.specifier) || is_tailwind_specifier(&reference.specifier) {
            continue;
        }
        let Some(path) =
            resolve_specifier_in(&origin, &reference.specifier, package_root, workspace_root)
                .local()
        else {
            continue;
        };
        if path.is_file() && is_css(&path) {
            truncated |= collect_css_dependencies(
                &path,
                seen,
                dependencies,
                depth + 1,
                package_root,
                workspace_root,
            );
        }
    }
    truncated
}

fn read_parsed(path: &Path) -> Option<ParsedStylesheet> {
    let text = read_to_string(path)?;
    Some(parse::parse_with_metadata(&text, None))
}

fn read_to_string(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn is_css(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
}

fn is_css_specifier(specifier: &str) -> bool {
    specifier
        .split(['?', '#'])
        .next()
        .unwrap_or(specifier)
        .to_ascii_lowercase()
        .ends_with(".css")
}

fn is_tailwind_specifier(specifier: &str) -> bool {
    specifier == "tailwindcss" || specifier.starts_with("tailwindcss/")
}

fn path_distance(from: &Path, to: &Path) -> usize {
    let from: Vec<Component<'_>> = from.components().collect();
    let to: Vec<Component<'_>> = to.components().collect();
    let common = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    from.len() + to.len() - common * 2
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|directory| directory.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn canonicalize(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(root: &Path, version: &str) {
        fs::write(
            root.join("package.json"),
            format!(
                "{{\"name\":\"fixture\",\"devDependencies\":{{\"tailwindcss\":\"{version}\"}}}}\n"
            ),
        )
        .expect("package.json");
    }

    fn discover(root: &Path, source: Option<&Path>) -> EntryDiscovery {
        discover_entry(root, source, &Config::default())
    }

    /// The detected major, asked exactly the way `load_stylesheet_theme` asks it:
    /// a `package.json` range string plus the parsed entry stylesheet.
    fn detected(css: &str, package_version: Option<&str>, config: bool) -> Option<u32> {
        let parsed = parse::parse_with_metadata(css, None);
        detect_version(
            package_version.and_then(crate::project::version_major),
            &parsed,
            config,
        )
    }

    /// Rung 1: a strong v4 CSS marker beats the manifest range. `^3` plus
    /// `@import "tailwindcss"` is a v4 project, because v3 never uses that
    /// directive.
    #[test]
    fn version_precedence_strong_v4_css_marker_beats_a_v3_manifest() {
        assert_eq!(
            detected("@import \"tailwindcss\";\n", Some("^3.4.0"), false),
            Some(4)
        );
        for css in [
            "@theme { --color-brand: red; }\n",
            "@utility tab-4 { tab-size: 4; }\n",
            "@custom-variant dark (&:is(.dark *));\n",
            "@source \"./src\";\n",
            "@plugin \"@tailwindcss/typography\";\n",
            "@reference \"./globals.css\";\n",
            "@tailwind base;\n@import \"tailwindcss/utilities.css\";\n",
        ] {
            assert_eq!(
                detected(css, Some("3"), false),
                Some(4),
                "{css:?} must be a strong v4 marker"
            );
        }
    }

    /// Rung 2: without a v4 CSS marker the manifest major decides.
    #[test]
    fn version_precedence_falls_back_to_the_manifest_major() {
        assert_eq!(detected("/* plain */\n", Some("^3.4.0"), false), Some(3));
        assert_eq!(detected("/* plain */\n", Some("~4.1.2"), false), Some(4));
        // A v3 `@tailwind` marker does not override a v4 manifest either.
        assert_eq!(
            detected("@tailwind base;\n", Some("^4.0.0"), false),
            Some(4)
        );
    }

    /// Rung 3: the weak v3 marker, or a discovered JavaScript config, means v3.
    #[test]
    fn version_precedence_weak_v3_marker_or_config_is_three() {
        assert_eq!(detected("@tailwind base;\n", None, false), Some(3));
        assert_eq!(detected("/* plain */\n", None, true), Some(3));
        assert_eq!(detected("/* plain */\n", None, false), None);
    }

    /// Rung 4: nothing to go on stays unknown instead of guessing.
    #[test]
    fn version_precedence_without_any_marker_is_unknown() {
        assert_eq!(detected(":root { --x: 1; }\n", None, false), None);
    }

    #[test]
    fn nearest_conventional_stylesheet_is_a_warning_not_an_error() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "^4.0.0");
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/index.css"), "@import \"tailwindcss\";\n").expect("index");
        fs::write(root.join("src/app.css"), "@import \"tailwindcss\";\n").expect("app");
        let source = root.join("src/deep/component.tsx");
        fs::create_dir_all(source.parent().unwrap()).expect("source dir");
        fs::write(&source, "export {};\n").expect("source");
        let discovery = discover(root, Some(&source));
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("src/app.css").canonicalize().unwrap().as_path())
        );
        assert!(
            discovery
                .warnings
                .iter()
                .any(|warning| warning.contains("multiple Tailwind stylesheet"))
        );
    }

    #[test]
    fn explicit_missing_paths_are_warnings_and_discovery_continues() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.1.0");
        fs::write(root.join("globals.css"), "@import 'tailwindcss';\n").expect("globals");
        let config = Config {
            stylesheet: Some(PathBuf::from("missing.css")),
            ..Config::default()
        };
        let discovery = discover_entry(root, None, &config);
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("globals.css").canonicalize().unwrap().as_path())
        );
        assert!(
            discovery
                .warnings
                .iter()
                .any(|warning| warning.contains("missing.css"))
        );
        assert!(matches!(
            discovery.missing.as_slice(),
            [MissingPath::Stylesheet(path)] if path.ends_with("missing.css")
        ));
    }

    #[test]
    fn source_import_graph_ignores_arbitrary_quoted_strings() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.0.0");
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(
            root.join("src/app.css"),
            "@import \"./theme.css\";\n:root { --x: './not-a.css'; }\n",
        )
        .expect("app");
        fs::write(
            root.join("src/theme.css"),
            "@import \"tailwindcss\";\n@theme { --color-brand: red; }\n",
        )
        .expect("theme");
        let source = root.join("src/module.css");
        fs::write(&source, "@import \"./app.css\";\n").expect("source");
        let discovery = discover(root, Some(&source));
        // app.css is a plain wrapper; the file that actually contains the
        // Tailwind entry markers is the real design-system entry.
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("src/theme.css").canonicalize().unwrap().as_path())
        );
    }

    #[test]
    fn reference_in_a_css_module_resolves_to_the_real_entry() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.0.0");
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/globals.css"), "@import \"tailwindcss\";\n").expect("entry");
        let module = root.join("src/button.module.css");
        fs::write(
            &module,
            "@reference \"./globals.css\";\n.button { @apply p-4; }\n",
        )
        .expect("module");
        let discovery = discover(root, Some(&module));
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(
                root.join("src/globals.css")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );
    }

    #[test]
    fn project_scan_finds_nested_tailwind_css_and_skips_node_modules() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.0.0");
        fs::create_dir_all(root.join("packages/ui/styles")).expect("styles");
        fs::write(
            root.join("packages/ui/styles/theme.css"),
            "@import 'tailwindcss/theme.css' layer(theme);\n",
        )
        .expect("theme");
        fs::create_dir_all(root.join("node_modules/pkg")).expect("node modules");
        fs::write(
            root.join("node_modules/pkg/ignored.css"),
            "@import \"tailwindcss\";\n",
        )
        .expect("ignored");
        clear_scan_cache();
        let discovery = discover(root, None);
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(
                root.join("packages/ui/styles/theme.css")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );
    }

    #[test]
    fn project_scan_respects_gitignore() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.0.0");
        fs::write(root.join(".gitignore"), "ignored/\n").expect("gitignore");
        fs::create_dir_all(root.join("ignored")).expect("ignored");
        fs::write(root.join("ignored/theme.css"), "@import \"tailwindcss\";\n")
            .expect("ignored theme");
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/theme.css"), "@import \"tailwindcss\";\n").expect("theme");
        clear_scan_cache();
        let discovery = discover(root, None);
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("src/theme.css").canonicalize().unwrap().as_path())
        );
    }

    #[test]
    fn package_style_and_exports_are_discovered() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/theme.css"), "@import \"tailwindcss\";\n").expect("theme");
        fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture\",\"exports\":{\"./theme\":\"./src/theme.css\"}}\n",
        )
        .expect("package");
        let discovery = discover(root, None);
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("src/theme.css").canonicalize().unwrap().as_path())
        );
    }

    #[test]
    fn v3_config_wins_only_without_v4_markers() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "3.4.0");
        fs::write(root.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
        fs::write(root.join("globals.css"), "@tailwind base;\n").expect("v3 css");
        let discovery = discover(root, None);
        // The v3 CSS entry is reported for editor/status purposes, while the
        // JavaScript config remains unevaluated.
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("globals.css").canonicalize().unwrap().as_path())
        );
        assert_eq!(
            discovery.config.as_deref(),
            Some(
                root.join("tailwind.config.js")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );

        package(root, "4.0.0");
        fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("v4 css");
        let discovery = discover(root, None);
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("globals.css").canonicalize().unwrap().as_path())
        );
        assert!(discovery.config.is_none());
    }

    #[test]
    fn monorepo_workspace_root_and_package_import_are_resolved() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("pnpm-workspace.yaml"),
            "packages:\n  - packages/*\n",
        )
        .expect("pnpm");
        fs::write(root.join("package.json"), "{\"name\":\"root\"}\n").expect("root package");
        let package = root.join("packages/ui");
        fs::create_dir_all(package.join("src")).expect("ui");
        fs::write(
            package.join("package.json"),
            "{\"name\":\"@repo/ui\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        )
        .expect("ui package");
        fs::write(
            package.join("src/globals.css"),
            "@import \"tailwindcss\";\n@theme { --color-brand: red; }\n",
        )
        .expect("globals");
        let app = root.join("apps/web");
        fs::create_dir_all(app.join("src")).expect("app");
        fs::write(
            app.join("package.json"),
            "{\"name\":\"web\",\"dependencies\":{\"@repo/ui\":\"workspace:*\"}}\n",
        )
        .expect("app package");
        fs::write(
            app.join("src/index.css"),
            "@import \"@repo/ui/src/globals.css\";\n",
        )
        .expect("entry");
        let discovery = discover(root, None);
        assert_eq!(discovery.workspace_root, root.canonicalize().unwrap());
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(
                package
                    .join("src/globals.css")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );
    }

    #[test]
    fn explicit_stylesheet_wins_for_v4_even_when_config_exists() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.0.0");
        fs::write(root.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
        fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("globals");
        let config = Config {
            stylesheet: Some(PathBuf::from("globals.css")),
            ..Config::default()
        };
        let discovery = discover_entry(root, None, &config);
        assert_eq!(
            discovery.stylesheet.as_deref(),
            Some(root.join("globals.css").canonicalize().unwrap().as_path())
        );
        assert!(discovery.config.is_none());
        assert!(
            discovery
                .warnings
                .iter()
                .any(|warning| warning.contains("not executed"))
        );
    }

    #[test]
    fn dependencies_follow_the_directive_graph_only() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "4.0.0");
        fs::write(
            root.join("globals.css"),
            "@import \"tailwindcss\";\n@import \"./theme.css\";\n/* @import \"./nope.css\" */\n",
        )
        .expect("globals");
        fs::write(root.join("theme.css"), "@theme { --color-brand: red; }\n").expect("theme");
        let discovery = discover(root, None);
        assert!(
            discovery
                .dependencies
                .iter()
                .any(|path| path.file_name() == Some(OsStr::new("globals.css")))
        );
        assert!(
            discovery
                .dependencies
                .iter()
                .any(|path| path.file_name() == Some(OsStr::new("theme.css")))
        );
        assert!(
            !discovery
                .dependencies
                .iter()
                .any(|path| path.file_name() == Some(OsStr::new("nope.css")))
        );
    }

    #[test]
    fn missing_configured_config_is_recorded_but_does_not_fail_discovery() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        package(root, "3.4.0");
        let config = Config {
            config_file: Some(PathBuf::from("tailwind.config.js")),
            ..Config::default()
        };
        let discovery = discover_entry(root, None, &config);
        assert_eq!(discovery.config, None);
        assert!(matches!(
            discovery.missing.as_slice(),
            [MissingPath::Config(path)] if path.ends_with("tailwind.config.js")
        ));
    }

    #[test]
    fn config_is_found_up_to_the_workspace_root_not_beyond() {
        let project = tempfile::tempdir().expect("project");
        let root = project.path();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"root\",\"workspaces\":[\"packages/*\"]}\n",
        )
        .expect("root package");
        fs::write(root.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
        let package = root.join("packages/ui");
        fs::create_dir_all(&package).expect("ui");
        fs::write(
            package.join("package.json"),
            "{\"name\":\"ui\",\"devDependencies\":{\"tailwindcss\":\"3.4.0\"}}\n",
        )
        .expect("ui package");
        let discovery = discover_entry(&package, None, &Config::default());
        assert_eq!(
            discovery.config.as_deref(),
            Some(
                root.join("tailwind.config.js")
                    .canonicalize()
                    .unwrap()
                    .as_path()
            )
        );
        assert_eq!(discovery.workspace_root, root.canonicalize().unwrap());
    }
}
