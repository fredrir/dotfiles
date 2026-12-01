//! Native project discovery tests for the pure-Rust Tailwind path.
//!
//! These use only the public project API and never invoke Node or a process.

use std::fs;
use std::path::{Path, PathBuf};

use dotfmt_tailwind::config::{Config, OrderSource, Version};
use dotfmt_tailwind::engine::EngineOrigin;
use dotfmt_tailwind::project::{
    self, DesignIncomplete, MissingPath, discover, discover_project, is_tailwind_project,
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
        Version::Auto,
        &[],
    )
    .expect("rust order");
    assert!(order.discovery.stylesheet.is_none());
    assert!(order.discovery.config.is_none());
}

/// `@plugin`/`@config` name JavaScript that is never executed, so the design
/// system is incomplete and the engine must say so before it is cached.
#[test]
fn plugin_and_config_directives_mark_the_design_system_incomplete() {
    for directive in [
        "@plugin \"@tailwindcss/typography\";\n",
        "@config \"./tailwind.config.js\";\n",
    ] {
        let directory = tempfile::tempdir().expect("project");
        let root = directory.path();
        package(root, "^4.0.0");
        let entry = root.join("globals.css");
        fs::write(
            &entry,
            format!("@import \"tailwindcss\";\n{directive}@theme {{ --color-brand: red; }}\n"),
        )
        .expect("globals");

        let discovery = discover_project(root, None, None, None, None, None).expect("discovery");
        assert!(
            !discovery.design_incomplete.is_empty(),
            "discovery must report {directive:?} without inspecting the engine"
        );
        let order = project::project_order_for(
            root,
            None,
            None,
            None,
            None,
            None,
            OrderSource::Auto,
            Version::Auto,
            &[],
        )
        .expect("project order");
        assert!(
            !order.discovery.design_incomplete.is_empty(),
            "{directive:?}"
        );
        assert_eq!(
            order.engine.origin(),
            EngineOrigin::ProjectPartial,
            "{directive:?}: the engine must be partial before it is cached"
        );
        // The cached engine for the same inputs keeps the same origin.
        let again = project::project_order_for(
            root,
            None,
            None,
            None,
            None,
            None,
            OrderSource::Auto,
            Version::Auto,
            &[],
        )
        .expect("project order");
        assert_eq!(again.engine.origin(), EngineOrigin::ProjectPartial);
    }
}

/// The same fact discovered through an `@import` edge.
#[test]
fn imported_plugin_directives_mark_the_design_system_incomplete() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@import \"./plugins.css\";\n",
    )
    .expect("globals");
    fs::write(root.join("plugins.css"), "@plugin \"./plugins.ts\";\n").expect("plugins");

    let order = project::project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    assert!(!order.discovery.design_incomplete.is_empty());
    assert_eq!(order.engine.origin(), EngineOrigin::ProjectPartial);

    // The flag describes the project, so `tailwind_order = rust` reports it
    // too, even though that mode deliberately ignores the project theme.
    let rust = project::project_order_for(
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
    assert!(!rust.discovery.design_incomplete.is_empty());
}

/// A self-contained stylesheet is a complete design system: it must not be
/// downgraded to partial, or unknown classes would stop using Tailwind's order.
#[test]
fn a_self_contained_stylesheet_is_a_complete_design_system() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    v4_project(root);

    let order = project::project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    assert!(order.discovery.design_incomplete.is_empty());
    assert_eq!(order.engine.origin(), EngineOrigin::Project);
}

/// `tailwind_order = project` promises the project's own order, which only its
/// JavaScript config can produce for v3.
#[test]
fn project_order_on_a_v3_project_is_a_configuration_diagnostic() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^3.4.0");
    fs::write(root.join("tailwind.config.js"), "module.exports = {};\n").expect("config");

    let error = project::project_order_for(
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
    .expect_err("a v3 project cannot honour tailwind_order = project");
    let message = error.to_string();
    assert!(message.contains("tailwind_order = auto"), "{message}");
    assert!(message.contains("tailwind_version = 3"), "{message}");

    // Forcing the version is the documented escape hatch.
    let order = project::project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Project,
        Version::V3,
        &[],
    )
    .expect("tailwind_version = 3 selects the native v3 order");
    assert_eq!(order.engine.design().version(), Some(3));
}

/// An `@import` the resolver cannot follow may pull in the whole design system,
/// so a warning alone is not enough: the design must be reported incomplete, or
/// the caller would sort with `Project` semantics (unknown classes hoisted) on a
/// design system that is missing its theme.
#[test]
fn an_unresolved_import_makes_the_design_system_incomplete() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@import \"@acme/ui/theme.css\";\n@theme { --color-brand: red; }\n",
    )
    .expect("globals");

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(
        !theme.design_incomplete.is_empty(),
        "an unresolved @import drops the theme it would have provided"
    );
    assert!(
        theme
            .warnings
            .iter()
            .any(|warning| warning.contains("@acme/ui/theme.css")),
        "{:?}",
        theme.warnings
    );

    let order = project::project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    assert!(!order.discovery.design_incomplete.is_empty());
    // `ProjectPartial` keeps unknown classes in input order instead of hoisting
    // a class that may well be defined by the missing file.
    assert_eq!(order.engine.origin(), EngineOrigin::ProjectPartial);
    let sorter = dotfmt_tailwind::Sorter::native(order.engine, Config::default());
    assert_eq!(
        sorter.sort_list("m-2 bg-brand-500 flex"),
        "m-2 bg-brand-500 flex"
    );
}

/// A target that resolves to a non-CSS file used to be dropped with no warning
/// at all, so the design looked complete.
#[test]
fn a_non_css_import_target_warns_and_makes_the_design_incomplete() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@import \"./theme.txt\";\n@import \"./preset\";\n",
    )
    .expect("globals");
    fs::write(root.join("theme.txt"), "--color-brand: red;\n").expect("theme");
    // A directory only resolves when it looks like a package.
    fs::create_dir_all(root.join("preset")).expect("preset");
    fs::write(root.join("preset/package.json"), "{\"name\":\"preset\"}\n").expect("manifest");

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(
        !theme.design_incomplete.is_empty(),
        "both imports were dropped"
    );
    for needle in ["theme.txt", "preset"] {
        assert!(
            theme
                .warnings
                .iter()
                .any(|warning| warning.contains(needle) && warning.contains("not a")),
            "{needle}: {:?}",
            theme.warnings
        );
    }
}

/// Following `@import` is bounded, and hitting the bound is not "nothing here".
#[test]
fn an_import_depth_limit_makes_the_design_incomplete() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@import \"./chain-0.css\";\n",
    )
    .expect("globals");
    for index in 0..24 {
        fs::write(
            root.join(format!("chain-{index}.css")),
            format!(
                "@import \"./chain-{}.css\";\n@theme {{ --color-c{index}: red; }}\n",
                index + 1
            ),
        )
        .expect("chain file");
    }

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(
        !theme.design_incomplete.is_empty(),
        "the tail of the graph was dropped"
    );
    assert!(
        theme
            .warnings
            .iter()
            .any(|warning| warning.contains("depth limit")),
        "{:?}",
        theme.warnings
    );
}

/// `discover_project` must not answer from a stale theme cache: the flag it
/// reports is derived from the entry file, not from "was a theme parsed earlier
/// in this process".
#[test]
fn discovery_incompleteness_does_not_depend_on_a_warm_theme_cache() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    let entry = root.join("globals.css");
    fs::write(&entry, "@import \"tailwindcss\";\n").expect("globals");

    // Warm the theme cache with a complete entry, then add `@plugin` with a new
    // file length so the stamp changes.
    discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    fs::write(
        &entry,
        "@import \"tailwindcss\";\n@plugin \"@tailwindcss/typography\";\n",
    )
    .expect("globals update");

    let discovery = discover_project(root, None, None, None, None, None).expect("discovery");
    assert!(
        !discovery.design_incomplete.is_empty(),
        "the cached theme predates the @plugin directive"
    );
}

/// Tailwind does not follow a remote `@import` either, so skipping one says
/// nothing about the design system. Treating every skipped specifier as a
/// failure disabled sorting and printed an alarm for one of the most common
/// lines in a real stylesheet.
#[test]
fn remote_imports_leave_the_design_system_complete() {
    for import in [
        // Google Fonts, the reported case.
        "@import url(\"https://fonts.googleapis.com/css2?family=Inter\");",
        // The same thing without `url()`, and protocol-relative.
        "@import \"https://fonts.googleapis.com/css2?family=Inter\";",
        "@import url(//fonts.googleapis.com/css2?family=Inter);",
        "@import \"data:text/css;base64,Ym9keXtjb2xvcjpyZWR9\";",
    ] {
        let directory = tempfile::tempdir().expect("project");
        let root = directory.path();
        package(root, "^4.0.0");
        fs::write(
            root.join("globals.css"),
            format!("@import \"tailwindcss\";\n{import}\n"),
        )
        .expect("globals");

        let order = project::project_order_for(
            root,
            None,
            None,
            None,
            None,
            None,
            OrderSource::Auto,
            Version::Auto,
            &[],
        )
        .expect("project order");
        assert!(
            order.discovery.design_incomplete.is_empty(),
            "{import}: {:?}",
            order.discovery.warnings
        );
        assert!(
            !order
                .discovery
                .warnings
                .iter()
                .any(|warning| warning.contains("fonts.googleapis") || warning.contains("data:")),
            "{import}: a remote import must not warn: {:?}",
            order.discovery.warnings
        );
        assert_eq!(order.engine.origin(), EngineOrigin::Project, "{import}");
        // Complete design system, complete behaviour: the unknown class hoists
        // and the rest is sorted.
        assert_eq!(
            order.engine.sort_list("p-4 zzz flex", true),
            "zzz flex p-4",
            "{import}"
        );
    }
}

/// The other half: a relative import that should have resolved still makes the
/// design system incomplete, and it is the *stylesheet-graph* cause.
#[test]
fn a_missing_relative_import_is_a_stylesheet_graph_cause() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@import \"./missing.css\";\n",
    )
    .expect("globals");

    let order = project::project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    let causes = order.discovery.design_incomplete_causes();
    assert!(
        causes.contains(DesignIncomplete::STYLESHEET_GRAPH),
        "{causes:?}"
    );
    assert!(!causes.contains(DesignIncomplete::JAVASCRIPT), "{causes:?}");
    assert_eq!(
        causes.describe(),
        "part of its stylesheet graph could not be read or resolved"
    );
    assert_eq!(order.engine.origin(), EngineOrigin::ProjectPartial);
}

/// Both causes can be active at once. A single boolean — or a cause derived from
/// warning text — made one of them win, so the notice named only that one.
#[test]
fn a_design_system_can_be_incomplete_for_both_causes() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@plugin \"@tailwindcss/typography\";\n@import \"./missing.css\";\n",
    )
    .expect("globals");

    let order = project::project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    let causes = order.discovery.design_incomplete_causes();
    assert!(causes.contains(DesignIncomplete::JAVASCRIPT), "{causes:?}");
    assert!(
        causes.contains(DesignIncomplete::STYLESHEET_GRAPH),
        "{causes:?}"
    );
    let described = causes.describe();
    assert!(
        described.contains("@plugin/@config is not executed"),
        "{described}"
    );
    assert!(
        described.contains("stylesheet graph could not be read or resolved"),
        "{described}"
    );

    // Stating one cause must leave the other one to be reported: the CLI
    // suppression rule is "every active cause already stated".
    let javascript_only = causes.difference(DesignIncomplete::JAVASCRIPT);
    assert_eq!(
        javascript_only.describe(),
        "part of its stylesheet graph could not be read or resolved"
    );
    assert!(
        causes
            .difference(DesignIncomplete::JAVASCRIPT.union(DesignIncomplete::STYLESHEET_GRAPH))
            .is_empty()
    );
}
