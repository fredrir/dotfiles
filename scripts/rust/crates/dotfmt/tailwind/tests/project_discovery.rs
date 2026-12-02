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

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("directory");
    fs::write(path, text).expect("file");
}

fn has_theme_variable(theme: &project::ProjectTheme, name: &str) -> bool {
    theme
        .model
        .theme
        .iter()
        .any(|variable| variable.name == name)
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
    assert_eq!(theme.package_root, root);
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
    assert_eq!(discovery.stylesheet.as_deref(), Some(entry.as_path()));
    assert!(discovery.dependencies.iter().any(|path| path == &entry));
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
        discovery.workspace_root, root,
        "workspace root should be the pnpm root"
    );
    assert_eq!(discovery.stylesheet.as_deref(), Some(entry.as_path()));
    assert!(discovery.dependencies.iter().any(|path| path == &entry));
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
        Some(root.join("tailwind.config.js").as_path())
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
    assert_eq!(order.engine.origin(), EngineOrigin::ProjectPartial);
    let sorter = dotfmt_tailwind::Sorter::native(order.engine, Config::default());
    assert_eq!(
        sorter.sort_list("m-2 bg-brand-500 flex"),
        "m-2 bg-brand-500 flex"
    );
}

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
    fs::create_dir_all(root.join("preset")).expect("preset");
    fs::write(root.join("preset/package.json"), "{\"name\":\"preset\"}\n").expect("manifest");

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(
        !theme.design_incomplete.is_empty(),
        "both imports were dropped"
    );
    for (needle, reason) in [("theme.txt", "not a stylesheet"), ("preset", "unresolved")] {
        assert!(
            theme
                .warnings
                .iter()
                .any(|warning| warning.contains(needle) && warning.contains(reason)),
            "{needle}: {:?}",
            theme.warnings
        );
    }
}

#[test]
fn installed_packages_resolve_through_exports_and_style_entries() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    write(
        &root.join("globals.css"),
        r#"@import "tailwindcss";
@import "tw-animate-css";
@import "@fontsource/sans";
@import "@fontsource/sans/italic.css";
@import "legacy-style";
"#,
    );
    let modules = root.join("node_modules");
    write(
        &modules.join("tw-animate-css/package.json"),
        r#"{"name":"tw-animate-css","exports":{".":{"style":"./dist/tw-animate.css"}}}"#,
    );
    write(
        &modules.join("tw-animate-css/dist/tw-animate.css"),
        "@theme { --color-style-condition: red; }\n",
    );
    write(
        &modules.join("@fontsource/sans/package.json"),
        r#"{"name":"@fontsource/sans","exports":{".":{"sass":"./index.scss","default":"./index.css"},"./*.css":{"default":"./*.css"}}}"#,
    );
    write(
        &modules.join("@fontsource/sans/index.css"),
        "@theme { --color-default-condition: red; }\n",
    );
    write(
        &modules.join("@fontsource/sans/italic.css"),
        "@theme { --color-subpath-pattern: red; }\n",
    );
    write(
        &modules.join("legacy-style/package.json"),
        r#"{"name":"legacy-style","style":"dist/legacy.css"}"#,
    );
    write(
        &modules.join("legacy-style/dist/legacy.css"),
        "@theme { --color-style-field: red; }\n",
    );

    let theme = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(theme.design_incomplete.is_empty(), "{:?}", theme.warnings);
    for name in [
        "--color-style-condition",
        "--color-default-condition",
        "--color-subpath-pattern",
        "--color-style-field",
    ] {
        assert!(
            has_theme_variable(&theme, name),
            "{name}: {:?}",
            theme.warnings
        );
    }
    for file in [
        "tw-animate-css/dist/tw-animate.css",
        "@fontsource/sans/index.css",
        "@fontsource/sans/italic.css",
        "legacy-style/dist/legacy.css",
    ] {
        assert!(
            theme.dependencies.iter().any(|path| path.ends_with(file)),
            "{file}: {:?}",
            theme.dependencies
        );
    }
}

#[cfg(unix)]
#[test]
fn a_linked_workspace_package_resolves_its_own_dependencies() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write(
        &root.join("package.json"),
        r#"{"name":"root","workspaces":["*"]}"#,
    );
    let ui = root.join("ui");
    write(
        &ui.join("package.json"),
        r#"{"name":"@acme/ui","exports":{"./globals.css":"./src/styles/globals.css"}}"#,
    );
    write(
        &ui.join("src/styles/globals.css"),
        "@import \"tailwindcss\";\n@import \"ui-only\";\n@theme { --color-ui: red; }\n",
    );
    write(
        &ui.join("node_modules/ui-only/package.json"),
        r#"{"name":"ui-only","exports":{".":{"style":"./ui-only.css"}}}"#,
    );
    write(
        &ui.join("node_modules/ui-only/ui-only.css"),
        "@theme { --color-ui-only: red; }\n",
    );
    let app = root.join("app");
    write(
        &app.join("package.json"),
        r#"{"name":"@acme/app","dependencies":{"@acme/ui":"workspace:*","tailwindcss":"^4.0.0"}}"#,
    );
    let entry = app.join("index.css");
    write(
        &entry,
        "@import \"@acme/ui/globals.css\";\n@source \"./src\";\n",
    );
    fs::create_dir_all(app.join("node_modules/@acme")).expect("scope");
    std::os::unix::fs::symlink(&ui, app.join("node_modules/@acme/ui")).expect("link");

    let theme = discover(&app, Some(&entry), &Config::default())
        .expect("discovery")
        .expect("theme");
    assert_eq!(theme.stylesheet.as_deref(), Some(entry.as_path()));
    assert!(theme.design_incomplete.is_empty(), "{:?}", theme.warnings);
    for name in ["--color-ui", "--color-ui-only"] {
        assert!(
            has_theme_variable(&theme, name),
            "{name}: {:?}",
            theme.warnings
        );
    }
}

#[test]
fn uninstalled_workspace_packages_resolve_through_their_manifests() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write(
        &root.join("package.json"),
        r#"{"name":"root","workspaces":["*"]}"#,
    );
    write(
        &root.join("ui/package.json"),
        r#"{"name":"@acme/ui","exports":{"./globals.css":"./src/styles/globals.css"}}"#,
    );
    write(
        &root.join("ui/src/styles/globals.css"),
        "@import \"tailwindcss\";\n@theme { --color-ui: red; }\n",
    );
    write(
        &root.join("tokens/package.json"),
        r#"{"name":"@acme/tokens","style":"tokens.css"}"#,
    );
    write(
        &root.join("tokens/tokens.css"),
        "@theme { --color-tokens: red; }\n",
    );
    write(
        &root.join("tokens/extra.css"),
        "@theme { --color-tokens-extra: red; }\n",
    );
    let app = root.join("app");
    write(
        &app.join("package.json"),
        r#"{"name":"@acme/app","dependencies":{"tailwindcss":"^4.0.0"}}"#,
    );
    let entry = app.join("index.css");
    write(
        &entry,
        r#"@import "@acme/ui/globals.css";
@import "@acme/tokens";
@import "@acme/tokens/extra.css";
@source "./src";
"#,
    );

    let theme = discover(&app, Some(&entry), &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(theme.design_incomplete.is_empty(), "{:?}", theme.warnings);
    for name in ["--color-ui", "--color-tokens", "--color-tokens-extra"] {
        assert!(
            has_theme_variable(&theme, name),
            "{name}: {:?}",
            theme.warnings
        );
    }

    let unexported = app.join("unexported.css");
    write(
        &unexported,
        "@import \"tailwindcss\";\n@import \"@acme/ui/src/styles/globals.css\";\n",
    );
    let theme = discover(&app, Some(&unexported), &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(
        theme
            .warnings
            .iter()
            .any(|warning| warning.contains("unresolved")
                && warning.contains("@acme/ui/src/styles/globals.css")),
        "a subpath outside the exports map stays private: {:?}",
        theme.warnings
    );
}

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

#[test]
fn discovery_incompleteness_does_not_depend_on_a_warm_theme_cache() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    package(root, "^4.0.0");
    let entry = root.join("globals.css");
    fs::write(&entry, "@import \"tailwindcss\";\n").expect("globals");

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

#[test]
fn remote_imports_leave_the_design_system_complete() {
    for import in [
        "@import url(\"https://fonts.googleapis.com/css2?family=Inter\");",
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
        assert_eq!(
            order.engine.sort_list("p-4 zzz flex", true),
            "zzz flex p-4",
            "{import}"
        );
    }
}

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
