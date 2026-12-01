//! Native project discovery tests for the pure-Rust Tailwind path.
//!
//! These use only the public project API and never invoke Node or a process.

use std::fs;
use std::path::{Path, PathBuf};

use dotfmt_tailwind::config::{Config, OrderSource};
use dotfmt_tailwind::project::{
    self, MissingPath, discover, discover_project, is_tailwind_project,
};

fn package(root: &Path, version: &str) {
    fs::write(
        root.join("package.json"),
        format!("{{\"name\":\"fixture\",\"devDependencies\":{{\"tailwindcss\":\"{version}\"}}}}\n"),
    )
    .expect("package.json");
}

fn v4_project(root: &Path) -> PathBuf {
    package(root, "^4.0.0");
    let entry = root.join("globals.css");
    fs::write(
        &entry,
        "@import \"tailwindcss\";\n@theme { --color-brand: oklch(0.5 0.2 30); }\n",
    )
    .expect("globals");
    entry
}

#[test]
fn root_globals_css_is_discovered_and_parsed() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    let entry = v4_project(root);

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert_eq!(theme.stylesheet.as_deref(), Some(entry.as_path()));
    assert_eq!(theme.package_root, root.canonicalize().unwrap());
    assert_eq!(theme.model.version, Some(4));
    assert!(
        theme
            .model
            .theme
            .iter()
            .any(|variable| variable.name == "--color-brand")
    );
    assert!(theme.warnings.is_empty(), "{:?}", theme.warnings);
}

#[test]
fn source_relative_entry_beats_a_farther_conventional_file() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::create_dir_all(root.join("app")).expect("app");
    fs::create_dir_all(root.join("src")).expect("src");
    fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("root");
    let app = root.join("app/globals.css");
    fs::write(&app, "@import \"tailwindcss\";\n").expect("app");
    fs::write(root.join("src/index.css"), "@import \"tailwindcss\";\n").expect("src");

    let source = root.join("app/page.tsx");
    fs::write(&source, "export const a = 1;\n").expect("source");
    let discovery =
        discover_project(root, Some(&source), None, None, None, None).expect("discovery");
    assert_eq!(discovery.stylesheet.as_deref(), Some(app.as_path()));
    assert!(
        discovery
            .warnings
            .iter()
            .any(|warning| warning.contains("multiple Tailwind stylesheet"))
    );
}

#[test]
fn css_module_reference_resolves_to_the_project_entry() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    let entry = v4_project(root);
    fs::create_dir_all(root.join("src")).expect("src");
    let module = root.join("src/button.module.css");
    fs::write(
        &module,
        "@reference \"../globals.css\";\n.button { @apply p-4; }\n",
    )
    .expect("module");

    let discovery =
        discover_project(root, Some(&module), None, None, None, None).expect("discovery");
    assert_eq!(
        discovery.stylesheet.as_deref(),
        Some(entry.canonicalize().unwrap().as_path())
    );
    assert!(
        discovery
            .dependencies
            .iter()
            .any(|path| path == &entry.canonicalize().unwrap())
    );
}

#[test]
fn monorepo_workspace_package_import_is_resolved() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    )
    .expect("pnpm");
    fs::write(root.join("package.json"), "{\"name\":\"root\"}\n").expect("root package");
    let ui = root.join("packages/ui");
    fs::create_dir_all(ui.join("src")).expect("ui src");
    fs::write(
        ui.join("package.json"),
        "{\"name\":\"@repo/ui\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .expect("ui package");
    let entry = ui.join("src/globals.css");
    fs::write(
        &entry,
        "@import \"tailwindcss\";\n@theme { --color-brand: red; }\n",
    )
    .expect("ui globals");
    let app = root.join("apps/web");
    fs::create_dir_all(app.join("src")).expect("app src");
    fs::write(
        app.join("package.json"),
        "{\"name\":\"web\",\"dependencies\":{\"@repo/ui\":\"workspace:*\"}}\n",
    )
    .expect("app package");
    let app_entry = app.join("src/index.css");
    fs::write(&app_entry, "@import \"@repo/ui/src/globals.css\";\n").expect("app entry");

    let discovery = discover_project(&app, None, None, None, None, None).expect("discovery");
    assert_eq!(
        discovery.workspace_root,
        root.canonicalize().unwrap(),
        "workspace root should be the pnpm root"
    );
    assert_eq!(
        discovery.stylesheet.as_deref(),
        Some(entry.canonicalize().unwrap().as_path())
    );
    assert!(
        discovery
            .dependencies
            .iter()
            .any(|path| path == &entry.canonicalize().unwrap())
    );
    assert!(
        discovery
            .warnings
            .iter()
            .any(|warning| warning.contains("outside the source package")),
        "a sibling package stylesheet must be reported: {:?}",
        discovery.warnings
    );
}

#[test]
fn v3_tailwind_directive_is_detected_without_a_hard_failure() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "3.4.0");
    fs::write(root.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
    let entry = root.join("globals.css");
    fs::write(
        &entry,
        "@tailwind base;\n@tailwind components;\n@tailwind utilities;\n",
    )
    .expect("globals");

    let theme = discover(root, None, &Config::default())
        .expect("v3 discovery is best effort")
        .expect("theme");
    assert_eq!(theme.model.version, Some(3));
    assert_eq!(theme.stylesheet.as_deref(), Some(entry.as_path()));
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
            .any(|warning| warning.contains("v3") || warning.contains("not executed")),
        "{:?}",
        theme.warnings
    );
}

#[test]
fn missing_imports_plugins_and_configs_are_warnings_only() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        r#"
@import "tailwindcss";
@import "tw-animate-css";
@plugin "@tailwindcss/typography";
@config "./tailwind.config.js";
@theme { --color-local: red; }
"#,
    )
    .expect("globals");

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    for needle in [
        "tw-animate-css",
        "@tailwindcss/typography",
        "./tailwind.config.js",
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
        theme
            .model
            .theme
            .iter()
            .any(|variable| variable.name == "--color-local"),
        "the best-effort design system should still be built"
    );
}

#[test]
fn configured_missing_files_are_recorded_for_strict_callers() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    v4_project(root);

    let discovery = discover_project(root, None, Some(Path::new("missing.css")), None, None, None)
        .expect("discovery stays non-fatal");
    assert!(matches!(
        discovery.missing.as_slice(),
        [MissingPath::Stylesheet(path)] if path.ends_with("missing.css")
    ));
    assert!(
        discovery
            .warnings
            .iter()
            .any(|warning| warning.contains("missing.css"))
    );
}

#[test]
fn cache_invalidation_finds_newly_added_stylesheets() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    fs::write(root.join("package.json"), "{\"name\":\"fixture\"}\n").expect("package.json");
    project::invalidate_caches();
    assert!(!is_tailwind_project(root));
    let entry = root.join("globals.css");
    fs::write(&entry, "@import \"tailwindcss\";\n").expect("globals");
    project::invalidate_caches();
    assert!(is_tailwind_project(root));
    let discovery = discover_project(root, None, None, None, None, None).expect("discovery");
    assert_eq!(discovery.stylesheet.as_deref(), Some(entry.as_path()));
}

#[test]
fn rust_order_does_not_require_any_project_files() {
    let directory = tempfile::tempdir().expect("project");
    let order = project::project_order_for(
        directory.path(),
        None,
        None,
        None,
        None,
        None,
        OrderSource::Rust,
        &[],
    )
    .expect("rust order");
    assert!(order.discovery.stylesheet.is_none());
    assert!(order.discovery.config.is_none());
}
