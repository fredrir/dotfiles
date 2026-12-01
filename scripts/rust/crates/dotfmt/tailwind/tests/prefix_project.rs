//! Black-box prefix project: stylesheet discovery + native prefix sorting.
//!
//! Expected order is official Tailwind 4.3.5 for
//! `@import "tailwindcss" prefix(tw);`. Runtime tests never invoke Node.

#![forbid(unsafe_code)]

use std::fs;
use std::sync::Arc;

use dotfmt_tailwind::engine::NativeEngine;
use dotfmt_tailwind::project::project_order_for;
use dotfmt_tailwind::{Config, OrderSource, Sorter, Version};

#[test]
fn discovered_prefix_stylesheet_sorts_prefixed_classes() {
    let directory = tempfile::tempdir().expect("temp project");
    let root = directory.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"dotfmt-prefix-test","private":true,"dependencies":{"tailwindcss":"4.3.5"}}"#,
    )
    .unwrap();
    let stylesheet = root.join("theme.css");
    fs::write(
        &stylesheet,
        r#"@import "tailwindcss" prefix(tw);

@theme {
  --color-brand-500: oklch(0.62 0.19 259);
  --spacing: 0.25rem;
}

@utility content-auto {
  content-visibility: auto;
}

@custom-variant dark (&:where(.dark, .dark *));
"#,
    )
    .unwrap();
    fs::write(root.join("input.css"), "/* source */\n").unwrap();

    let order = project_order_for(
        root,
        Some(&root.join("input.css")),
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    assert_eq!(
        order.discovery.stylesheet.as_deref(),
        Some(stylesheet.as_path())
    );

    let sorter = Sorter::native(order.engine, Config::default());
    assert_eq!(
        sorter.sort_list("tw:p-4 tw:m-2 tw:flex tw:hover:flex"),
        "tw:m-2 tw:flex tw:p-4 tw:hover:flex"
    );
    assert_eq!(
        sorter.sort_list("tw:bg-brand-500 tw:content-auto tw:p-4"),
        "tw:bg-brand-500 tw:p-4 tw:content-auto"
    );
    assert_eq!(
        sorter.sort_list("custom tw:p-4 flex tw:flex"),
        "custom flex tw:flex tw:p-4"
    );
    assert_eq!(
        sorter.sort_list("hover:tw:flex tw:flex"),
        "hover:tw:flex tw:flex",
        "prefix must be the first token segment"
    );

    let engine: &NativeEngine = sorter.engine().expect("native engine");
    assert!(engine.is_known("tw:flex"));
    assert!(engine.is_known("tw:bg-brand-500"));
    assert!(!engine.is_known("flex"));
    assert!(!engine.is_known("hover:tw:flex"));
    assert!(!engine.is_known("tw:p-4/50"), "padding takes no modifier");
}

#[test]
fn theme_prefix_option_is_used_when_import_has_no_prefix() {
    let directory = tempfile::tempdir().expect("temp project");
    let root = directory.path();
    let stylesheet = root.join("app.css");
    fs::write(
        &stylesheet,
        r#"@import "tailwindcss";
@theme prefix(tw) {
  --color-brand-500: red;
}
"#,
    )
    .unwrap();

    let order = project_order_for(
        root,
        None,
        Some(&stylesheet),
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    let sorter = Sorter::native(order.engine, Config::default());
    assert_eq!(
        sorter.sort_list("tw:bg-brand-500 tw:p-4 tw:flex"),
        "tw:flex tw:bg-brand-500 tw:p-4"
    );
    assert!(!sorter.engine().unwrap().is_known("bg-brand-500"));
}

#[test]
fn builtin_engine_without_prefix_is_unchanged() {
    let sorter = Sorter::native(Arc::new(NativeEngine::default_v4()), Config::default());
    assert_eq!(sorter.sort_list("p-4 m-2 flex"), "m-2 flex p-4");
    // Prefix-shaped classes are unknown without a project prefix.
    assert_eq!(
        sorter.sort_list("tw:p-4 tw:m-2 tw:flex"),
        "tw:p-4 tw:m-2 tw:flex"
    );
}

#[test]
fn invalid_prefix_is_ignored_and_warned_about() {
    let directory = tempfile::tempdir().expect("temp project");
    let root = directory.path();
    let stylesheet = root.join("app.css");
    fs::write(
        &stylesheet,
        r#"@import "tailwindcss" prefix(TW);
@theme { --color-brand-500: red; }
"#,
    )
    .unwrap();

    let order = project_order_for(
        root,
        None,
        Some(&stylesheet),
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    assert!(
        order
            .discovery
            .warnings
            .iter()
            .any(|warning| warning.contains("invalid Tailwind prefix")),
        "{:?}",
        order.discovery.warnings
    );
    let sorter = Sorter::native(order.engine, Config::default());
    assert!(!sorter.engine().unwrap().is_known("tw:flex"));
    assert!(sorter.engine().unwrap().is_known("flex"));
    assert_eq!(sorter.sort_list("tw:flex flex"), "tw:flex flex");
}

#[test]
fn media_prefix_form_and_utility_import_prefix_handling() {
    let directory = tempfile::tempdir().expect("temp project");
    let root = directory.path();
    let stylesheet = root.join("app.css");
    fs::write(
        &stylesheet,
        r#"@import "tailwindcss/utilities.css" prefix(xl);
@import "tailwindcss";
@media prefix(tw) {
  @theme { --color-brand-500: red; }
}
"#,
    )
    .unwrap();

    let order = project_order_for(
        root,
        None,
        Some(&stylesheet),
        None,
        None,
        None,
        OrderSource::Auto,
        Version::Auto,
        &[],
    )
    .expect("project order");
    let sorter = Sorter::native(order.engine, Config::default());
    assert_eq!(
        sorter.sort_list("tw:bg-brand-500 tw:p-4 tw:flex"),
        "tw:flex tw:bg-brand-500 tw:p-4"
    );
    let engine = sorter.engine().unwrap();
    assert!(engine.is_known("tw:flex"));
    assert!(
        !engine.is_known("xl:flex"),
        "utilities.css prefix must be ignored"
    );
    assert!(!engine.is_known("bg-brand-500"));
}

/// `tailwind_order = rust` keeps the project's class prefix: the built-in
/// design is used for ordering, but `tw:p-4` is still the class that the
/// project writes.
#[test]
fn rust_order_keeps_the_discovered_prefix() {
    let directory = tempfile::tempdir().expect("temp project");
    let root = directory.path();
    fs::write(
        root.join("package.json"),
        r#"{"name":"dotfmt-prefix-test","private":true,"devDependencies":{"tailwindcss":"^4.0.0"}}"#,
    )
    .unwrap();
    let stylesheet = root.join("theme.css");
    fs::write(
        &stylesheet,
        r#"@import "tailwindcss" prefix(tw);

@theme {
  --color-brand-500: oklch(0.62 0.19 259);
}

@utility content-auto {
  content-visibility: auto;
}
"#,
    )
    .unwrap();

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
    let engine = order.engine;
    assert_eq!(engine.design().prefix(), Some("tw"));
    assert!(engine.is_known("tw:flex"));
    assert!(!engine.is_known("flex"));
    // The project's own utilities are not part of the built-in design here.
    assert!(!engine.is_known("tw:content-auto"));

    let sorter = Sorter::native(engine, Config::default());
    assert_eq!(
        sorter.sort_list("tw:p-4 tw:m-2 tw:flex"),
        "tw:m-2 tw:flex tw:p-4"
    );
}

/// The prefix is part of the engine cache key, not just of the engine.
#[test]
fn rust_order_prefix_engine_is_cached_per_prefix() {
    let directory = tempfile::tempdir().expect("temp project");
    let root = directory.path();
    let stylesheet = root.join("app.css");
    fs::write(&stylesheet, "@import \"tailwindcss\";\n").unwrap();
    let call = |version| {
        project_order_for(
            root,
            None,
            Some(&stylesheet),
            None,
            None,
            None,
            OrderSource::Rust,
            version,
            &[],
        )
        .expect("rust order")
    };
    let plain = call(Version::Auto);
    assert!(plain.engine.is_builtin(), "no prefix, no override: builtin");
    let prefixed = {
        fs::write(&stylesheet, "@import \"tailwindcss\" prefix(tw);\n").unwrap();
        call(Version::Auto)
    };
    assert_eq!(prefixed.engine.design().prefix(), Some("tw"));
    assert!(
        !Arc::ptr_eq(&plain.engine, &prefixed.engine),
        "a changed stylesheet must rebuild the engine"
    );
}
