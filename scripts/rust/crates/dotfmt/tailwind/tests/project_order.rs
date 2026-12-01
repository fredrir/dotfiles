//! Project design-system ordering and cache tests for the native Tailwind
//! path. No Node or subprocess is involved.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use dotfmt_tailwind::Sorter;
use dotfmt_tailwind::config::{Config, OrderSource, Version};
use dotfmt_tailwind::engine::{EngineOrigin, NativeEngine};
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

    let order = project_order_for(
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
        Version::Auto,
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
        Version::Auto,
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
        Version::Auto,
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

    let first = project_order_for(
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
    .expect("first order");
    let second = project_order_for(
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
    let third = project_order_for(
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
    let project = project_order_for(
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

#[test]
fn forced_version_is_part_of_the_design_system_cache_key() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    // `^3` in the manifest, but a v4 stylesheet: the CSS marker decides.
    fs::write(
        root.join("package.json"),
        "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
    )
    .expect("package.json");
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@theme { --color-brand: red; }\n",
    )
    .expect("globals");

    let auto = project_order_for(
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
    .expect("auto order");
    let forced = project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::V3,
        &[],
    )
    .expect("forced v3 order");

    assert_eq!(
        auto.engine.design().version(),
        None,
        "`@import \"tailwindcss\"` beats a `^3` manifest"
    );
    assert_eq!(forced.engine.design().version(), Some(3));
    assert!(
        !Arc::ptr_eq(&auto.engine, &forced.engine),
        "a version override must not reuse the cached engine"
    );
    // The origin differs too, not just the bookkeeping: a v3 table is always
    // partial because its `tailwind.config.js` is never executed.
    assert_eq!(auto.engine.origin(), EngineOrigin::Project);
    assert_eq!(forced.engine.origin(), EngineOrigin::ProjectPartial);
}

/// `tailwind_order = rust` has a fixed reference *order*, but its *rewrites*
/// still depend on project facts. Dropping the theme from the model must not
/// make `--spacing` look like the built-in `0.25rem`: `p-[10px]` would become
/// `p-2.5` (20px instead of 10px) — a silent rendering change.
#[test]
fn rust_order_does_not_rewrite_spacing_when_the_project_overrode_the_scale() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@theme { --spacing: 0.5rem; }\n",
    )
    .expect("globals");

    let config = Config {
        canonicalize: true,
        ..Config::default()
    };
    let auto = project_order_for(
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
    .expect("auto order");
    let rust = project_order_for(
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

    assert_eq!(
        Sorter::native(auto.engine, config.clone()).sort_list("p-[10px] mt-[16px]"),
        "mt-2 p-1.25",
        "the project's own spacing scale is provable under `auto`"
    );
    assert!(
        rust.engine.theme_unprovable(),
        "a project theme exists but is not part of the rust engine"
    );
    assert_eq!(
        Sorter::native(rust.engine, config).sort_list("p-[10px] mt-[16px]"),
        "mt-[16px] p-[10px]",
        "the spacing scale is unprovable, so nothing may be rewritten"
    );
}

/// The other half of the guard: a project with no theme is not unprovable, so
/// `rust` keeps canonicalizing arbitrary lengths with the built-in scale.
#[test]
fn rust_order_still_rewrites_spacing_in_a_project_without_a_theme() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("globals");

    let rust = project_order_for(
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
    assert!(!rust.engine.theme_unprovable());
    assert_eq!(
        Sorter::native(
            rust.engine,
            Config {
                canonicalize: true,
                ..Config::default()
            }
        )
        .sort_list("p-[10px] mt-[16px]"),
        "mt-4 p-2.5"
    );
}

/// `@utility p-*` can make `p-2` mean anything, so a collapse into `p-2` would
/// change declarations. The guard is a theme-derived answer, and `rust` must not
/// lose it by dropping the theme.
#[test]
fn rust_order_does_not_collapse_over_a_project_utility() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(
        root.join("globals.css"),
        "@import \"tailwindcss\";\n@utility p-* { padding: 99px; }\n",
    )
    .expect("globals");

    let collapsing = Config {
        collapse: true,
        ..Config::default()
    };
    let input = "pt-2 pr-2 pb-2 pl-2";
    let auto = project_order_for(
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
    .expect("auto order");
    let auto_sorted = Sorter::native(auto.engine, collapsing.clone()).sort_list(input);
    assert_eq!(auto_sorted, "pt-2 pr-2 pb-2 pl-2");

    let rust = project_order_for(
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
    let rust_sorted = Sorter::native(rust.engine, collapsing).sort_list(input);
    assert_eq!(
        rust_sorted, "pt-2 pr-2 pb-2 pl-2",
        "the collapse must be blocked, not applied blindly"
    );

    // ... and the positive control: the same collapse without a `@utility` is
    // still allowed under `rust`.
    let plain = tempfile::tempdir().expect("project");
    write_manifest(plain.path());
    fs::write(
        plain.path().join("globals.css"),
        "@import \"tailwindcss\";\n",
    )
    .expect("globals");
    let plain_rust = project_order_for(
        plain.path(),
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
    assert_eq!(
        Sorter::native(
            plain_rust.engine,
            Config {
                collapse: true,
                ..Config::default()
            }
        )
        .sort_list(input),
        "p-2"
    );
}

/// The same stylesheet and stamp can be reached by `rust` and `auto` callers in
/// one process (a monorepo with nested dotfiles, or two LSP projects). The cached
/// engine must not be shared: one carries the project theme, the other only
/// `prefix`/`important`.
///
/// `tailwind_version` is pinned because it is the *third* `EngineOptions` field
/// and `auto` fills it from the detected version: with a detected version it
/// already differs from the rust engine, which hides the collision. Pinning it
/// makes every other field equal, which is exactly the case that raced.
#[test]
fn rust_and_auto_engines_never_share_a_cache_entry() {
    // Each call order gets its own project, so both start from a cold cache
    // without clearing the process-wide one (which other tests share).
    for rust_first in [true, false] {
        let directory = tempfile::tempdir().expect("project");
        let root = directory.path();
        write_manifest(root);
        fs::write(
            root.join("globals.css"),
            "@import \"tailwindcss\" prefix(tw);\n@theme { --color-brand: oklch(0.5 0.2 30); }\n",
        )
        .expect("globals");

        let mut rust = None;
        let mut auto = None;
        let calls = if rust_first {
            [OrderSource::Rust, OrderSource::Auto]
        } else {
            [OrderSource::Auto, OrderSource::Rust]
        };
        for order in calls {
            let project =
                project_order_for(root, None, None, None, None, None, order, Version::V4, &[])
                    .expect("order");
            match order {
                OrderSource::Rust => rust = Some(project),
                _ => auto = Some(project),
            }
        }
        let rust = rust.expect("rust order");
        let auto = auto.expect("auto order");
        assert_eq!(
            rust.engine.options(),
            auto.engine.options(),
            "rust_first = {rust_first}: both engines are built from the same options"
        );
        assert!(
            !Arc::ptr_eq(&rust.engine, &auto.engine),
            "rust_first = {rust_first}: the stripped engine must not be shared"
        );
        assert!(
            auto.engine.is_known("tw:bg-brand"),
            "rust_first = {rust_first}: the project engine keeps the theme"
        );
        assert!(
            !rust.engine.is_known("tw:bg-brand"),
            "rust_first = {rust_first}: the rust engine drops the theme"
        );
        assert!(rust.engine.theme_unprovable());
        // The stylesheet overrides `--color-*` only, so the dropped half is the
        // *variables* one: `@utility p-*` is still answered exactly, and a
        // colour-only theme must not block the collapse.
        assert!(rust.engine.spacing_overridden());
        assert!(!rust.engine.is_project_utility("p"));
        assert!(!auto.engine.theme_unprovable());
    }
}

/// A `tailwindcss@^3` manifest with no CSS or config is still a v3 project. The
/// `auto` path used to hand it the v4 order because nothing was discovered.
#[test]
fn forced_v3_without_a_discoverable_project_uses_the_native_v3_order() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    fs::write(
        root.join("package.json"),
        "{\"name\":\"v3\",\"devDependencies\":{\"tailwindcss\":\"^3.4.17\"}}\n",
    )
    .expect("package.json");

    let order = project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Auto,
        Version::V3,
        &[],
    )
    .expect("auto order");
    assert_eq!(order.discovery.stylesheet, None);
    assert_eq!(order.discovery.config, None);
    assert_eq!(order.discovery.project_version, Some(3));
    assert_eq!(order.engine.design().version(), Some(3));
    assert_eq!(order.engine.origin(), EngineOrigin::ProjectPartial);
    assert_eq!(
        order.engine.sort_list("flex p-4 m-2 p-2 p-10", true),
        "m-2 flex p-10 p-2 p-4",
        "the native v3 order, not the v4 one"
    );
}

/// The order table must not depend on whether the checkout root happens to list
/// `"workspaces"`.
///
/// `tailwind_version` used to be resolved from the *nearest* manifest only when
/// discovery did not consider the directory a workspace root, so adding one key
/// to the root `package.json` switched a nested package from the v4 order to the
/// v3 one (and turned a silent run into a notice).
#[test]
fn the_version_source_does_not_depend_on_a_workspaces_key() {
    let mut orders = Vec::new();
    for root_manifest in [
        "{\"name\":\"root\",\"devDependencies\":{\"tailwindcss\":\"^3.4.17\"}}\n",
        "{\"name\":\"root\",\"workspaces\":[\"apps/*\"],\"devDependencies\":{\"tailwindcss\":\"^3.4.17\"}}\n",
    ] {
        let directory = tempfile::tempdir().expect("project");
        let root = directory.path();
        fs::write(root.join("package.json"), root_manifest).expect("root manifest");
        let site = root.join("apps/site");
        fs::create_dir_all(&site).expect("site");
        fs::write(site.join("package.json"), "{\"name\":\"site\"}\n").expect("site manifest");

        let order = project_order_for(
            &site,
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
        assert_eq!(order.discovery.stylesheet, None, "{root_manifest}");
        assert_eq!(
            order.discovery.project_version,
            Some(3),
            "the hoisted tailwindcss@^3 decides the version: {root_manifest}"
        );
        assert_eq!(order.engine.design().version(), Some(3), "{root_manifest}");
        orders.push(order.engine.sort_list("flex p-4 m-2 p-2 p-10", true));
    }
    assert_eq!(
        orders[0], orders[1],
        "adding a workspaces key must not change the order table"
    );
    assert_eq!(orders[0], "m-2 flex p-10 p-2 p-4", "the v3 order, once");
}

/// A `peerDependencies` entry describes what the *consumer* must provide, so it
/// must not make a library sort with the v3 table its consumers do not use.
#[test]
fn a_peer_dependency_alone_does_not_select_the_v3_order() {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    fs::write(
        root.join("package.json"),
        "{\"name\":\"lib\",\"peerDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
    )
    .expect("package.json");

    let order = project_order_for(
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
    assert_eq!(order.discovery.project_version, None);
    assert_eq!(
        order.engine.design().version(),
        None,
        "the built-in v4 preset is not a detected version"
    );
    assert_eq!(order.engine.origin(), EngineOrigin::Builtin);
    assert_eq!(
        order.engine.sort_list("flex p-4 m-2 p-2 p-10", true),
        "m-2 flex p-2 p-4 p-10"
    );

    // The same range in `devDependencies` *is* this package's own choice.
    fs::write(
        root.join("package.json"),
        "{\"name\":\"lib\",\"devDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
    )
    .expect("package.json");
    let order = project_order_for(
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
    assert_eq!(order.discovery.project_version, Some(3));
    assert_eq!(order.engine.design().version(), Some(3));
}

/// Build the `tailwind_order = rust` engine for a project whose stylesheet is
/// `css`. `important` is what makes the engine project-derived, which is the
/// only way into the engine cache: a plain project returns the built-in engine
/// without caching, and the *kind* (and so the unprovable markers) is part of
/// the cache key.
fn rust_engine_with(css: &str) -> Arc<NativeEngine> {
    let directory = tempfile::tempdir().expect("project");
    let root = directory.path();
    write_manifest(root);
    fs::write(root.join("globals.css"), css).expect("globals");
    project_order_for(
        root,
        None,
        None,
        None,
        None,
        None,
        OrderSource::Rust,
        Version::V4,
        &[],
    )
    .expect("rust order")
    .engine
}

/// The rust engine drops the project theme, but it must say which *half* it
/// dropped.
///
/// Marking both halves whenever the theme was non-empty over-reached: a theme of
/// colour variables only cannot define `@utility p-*`, so blocking the collapse
/// there threw away a rewrite that is provably safe; and a theme with only
/// `@utility` definitions does not touch `--spacing`, so value rewrites stayed
/// conservative for no reason.
#[test]
fn rust_order_marks_the_theme_half_it_dropped() {
    let collapsing = || Config {
        collapse: true,
        ..Config::default()
    };
    let colour =
        rust_engine_with("@import \"tailwindcss\" important;\n@theme { --color-brand: red; }\n");
    assert!(colour.theme_unprovable());
    assert!(
        colour.spacing_overridden(),
        "the dropped `@theme` is the variables half"
    );
    assert!(
        !colour.is_project_utility("p"),
        "a colour variable cannot define `@utility p-*`"
    );
    assert_eq!(
        Sorter::native(Arc::clone(&colour), collapsing()).sort_list("px-4 py-4"),
        "p-4",
        "a colour-only theme cannot make the collapse unsafe"
    );

    let utilities =
        rust_engine_with("@import \"tailwindcss\" important;\n@utility p-* { padding: 99px; }\n");
    assert!(utilities.theme_unprovable());
    assert!(
        utilities.is_project_utility("p"),
        "the dropped `@utility` is the utilities half"
    );
    assert!(
        !utilities.spacing_overridden(),
        "an `@utility` does not override `--spacing`"
    );
    assert_eq!(
        Sorter::native(utilities, collapsing()).sort_list("pt-2 pr-2 pb-2 pl-2"),
        "pt-2 pr-2 pb-2 pl-2",
        "`@utility p-*` can make `p-2` mean anything, so the collapse stays blocked"
    );
}

/// The two stripped shapes are different cache entries: the kind compares with
/// `==`, so an engine built for a colour-only theme is never handed to a
/// `@utility` project (or the other way round) even when the path, stamp and
/// options match.
#[test]
fn the_two_stripped_kinds_are_distinct() {
    let colour =
        rust_engine_with("@import \"tailwindcss\" important;\n@theme { --color-brand: red; }\n");
    let utilities =
        rust_engine_with("@import \"tailwindcss\" important;\n@utility p-* { padding: 99px; }\n");
    assert!(
        !Arc::ptr_eq(&colour, &utilities),
        "different stylesheets are different entries"
    );
    assert!(!colour.is_project_utility("p"));
    assert!(utilities.is_project_utility("p"));
}
