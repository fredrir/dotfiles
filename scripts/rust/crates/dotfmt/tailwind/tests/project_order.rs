//! Project design-system ordering and cache tests for the native Tailwind
//! path. No Node or subprocess is involved.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use dotfmt_tailwind::Sorter;
use dotfmt_tailwind::config::{Config, OrderSource};
use dotfmt_tailwind::engine::NativeEngine;
use dotfmt_tailwind::project::{self, discover, project_order_for};

fn write_manifest(root: &Path) {
    fs::write(
        root.join("package.json"),
        "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .expect("package.json");
}

#[test]
fn project_theme_makes_custom_classes_known_to_the_native_engine() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(
        root.join("globals.css"),
        r#"
@import "tailwindcss";
@theme { --color-brand: oklch(0.5 0.2 30); }
@utility tab-4 { tab-size: 4; }
"#,
    )
    .expect("globals");

    let order = project_order_for(root, None, None, None, None, None, OrderSource::Auto, &[])
        .expect("project order");
    assert_eq!(
        order.discovery.stylesheet.as_deref(),
        Some(root.join("globals.css").as_path())
    );
    let sorted = order.engine.sort_list("p-4 bg-brand tab-4", true);
    assert_eq!(sorted, "bg-brand p-4 tab-4");
}

#[test]
fn auto_without_a_project_uses_the_builtin_engine() {
    let directory = tempfile::tempdir().expect("project");
    let order = project_order_for(
        directory.path(),
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        &[],
    )
    .expect("auto order");
    assert!(order.discovery.stylesheet.is_none());
    assert_eq!(order.engine.sort_list("p-4 m-2 flex", true), "m-2 flex p-4");
}

#[test]
fn project_order_is_a_configuration_error_when_unavailable() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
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
    .expect_err("strict project order must fail");
    assert!(
        error
            .to_string()
            .contains("no Tailwind stylesheet or config")
    );
}

#[test]
fn auto_falls_back_instead_of_erroring_for_a_missing_explicit_stylesheet() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("globals");
    let order = project_order_for(
        root,
        None,
        Some(Path::new("does-not-exist.css")),
        None,
        None,
        None,
        OrderSource::Auto,
        &[],
    )
    .expect("auto is non-fatal");
    assert_eq!(
        order.discovery.stylesheet.as_deref(),
        Some(root.join("globals.css").as_path())
    );
    assert!(
        order
            .discovery
            .warnings
            .iter()
            .any(|warning| warning.contains("does-not-exist.css"))
    );
}

#[test]
fn design_system_cache_is_invalidated_by_an_imported_stylesheet_change() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@import \"./theme.css\";\n",
    )
    .expect("globals");
    let theme = root.join("theme.css");
    fs::write(&theme, "@theme { --color-brand: red; }\n").expect("theme");
    project::invalidate_caches();

    let first = project_order_for(root, None, None, None, None, None, OrderSource::Auto, &[])
        .expect("first order");
    let second = project_order_for(root, None, None, None, None, None, OrderSource::Auto, &[])
        .expect("second order");
    assert!(
        Arc::ptr_eq(&first.engine, &second.engine),
        "unchanged dependencies should reuse the cached design system"
    );

    fs::write(
        &theme,
        "@theme { --color-brand: red; --color-accent: blue; }\n",
    )
    .expect("theme update");
    let third = project_order_for(root, None, None, None, None, None, OrderSource::Auto, &[])
        .expect("third order");
    assert!(
        !Arc::ptr_eq(&first.engine, &third.engine),
        "changed dependency must rebuild the design system"
    );
    let discovered = discover(root, None, &Config::default())
        .expect("discovery")
        .expect("theme");
    assert!(
        discovered
            .model
            .theme
            .iter()
            .any(|variable| variable.name == "--color-accent")
    );
}

#[test]
fn project_design_and_builtin_engines_have_distinct_unknown_behavior() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("globals");
    let project = project_order_for(root, None, None, None, None, None, OrderSource::Auto, &[])
        .expect("project order");

    // The built-in engine only reorders when every candidate is known; the
    // project design keeps Tailwind's official unknown-first behavior.
    let builtin = Sorter::native(Arc::new(NativeEngine::default_v4()), Config::default());
    assert_eq!(
        builtin.sort_list("custom p-4 m-2"),
        "custom p-4 m-2",
        "unknown classes keep input order with the conservative fallback"
    );
    let project = Sorter::native(project.engine, Config::default());
    assert_eq!(
        project.sort_list("custom p-4 m-2"),
        "custom m-2 p-4",
        "a project design uses the official unknown-first order"
    );
}
