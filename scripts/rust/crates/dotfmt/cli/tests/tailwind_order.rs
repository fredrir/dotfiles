#![forbid(unsafe_code)]

mod common;

use common::dotfmt;
use std::fs;
use std::path::{Path, PathBuf};

const SOURCE: &str = "export const A=()=> <div className=\"p-4 flex m-2 text-sm\"/>;\n";

fn project(order: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("project directory");
    fs::write(
        root.path().join("package.json"),
        "{\"name\":\"noproj\",\"private\":true}\n",
    )
    .expect("package.json");
    fs::write(
        root.path().join("dotfmt.dotfile"),
        format!(
            "typescript {{\n tailwind = on\n tailwind_order = {order}\n type_aware = false\n}}\n"
        ),
    )
    .expect("dotfmt.dotfile");
    fs::create_dir_all(root.path().join("src")).expect("src");
    fs::write(root.path().join("src/a.tsx"), SOURCE).expect("source");
    root
}

#[test]
fn project_order_without_a_local_tailwind_is_a_configuration_error() {
    let root = project("project");
    let output = dotfmt(root.path())
        .args(["--stdin", "src/a.tsx"])
        .stdin(SOURCE)
        .run();
    assert_eq!(output.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.contains("tailwind order:"), "{output:?}");
    assert!(
        output
            .stderr
            .contains("no Tailwind stylesheet or config found"),
        "{output:?}"
    );
}

#[test]
fn auto_order_uses_the_builtin_native_order_without_a_local_tailwind() {
    let root = project("auto");
    let output = dotfmt(root.path())
        .args(["--stdin", "src/a.tsx"])
        .stdin(SOURCE)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        !output.stderr.contains("using the Rust order"),
        "the native path has no Node fallback warning: {output:?}"
    );
    assert!(
        output.stdout.contains("className=\"m-2 flex p-4 text-sm\""),
        "{output:?}"
    );
}

#[test]
fn sibling_package_stylesheet_warns_only_with_verbose() {
    let root = tempfile::tempdir().expect("monorepo");
    let root_path = root.path();
    fs::write(
        root_path.join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    )
    .expect("workspace");
    fs::write(
        root_path.join("package.json"),
        "{\"name\":\"root\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .expect("root package");
    fs::write(
        root_path.join("dotfmt.dotfile"),
        "css {\n  tailwind = on\n}\n",
    )
    .expect("config");
    let ui = root_path.join("packages/ui/src");
    fs::create_dir_all(&ui).expect("ui");
    fs::write(
        root_path.join("packages/ui/package.json"),
        "{\"name\":\"@repo/ui\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .expect("ui package");
    fs::write(ui.join("globals.css"), "@import \"tailwindcss\";\n").expect("ui stylesheet");
    let web = root_path.join("packages/web/src");
    fs::create_dir_all(&web).expect("web");
    fs::write(
        root_path.join("packages/web/package.json"),
        "{\"name\":\"web\"}\n",
    )
    .expect("web package");
    let entry = web.join("index.css");
    let content = "@import \"@repo/ui/src/globals.css\";\n.a{color:red}\n";
    fs::write(&entry, content).expect("web entry");

    let quiet = dotfmt(root_path).args(["packages/web/src/index.css"]).run();
    assert!(quiet.success(), "{quiet:?}");
    assert!(
        !quiet.stderr.contains("outside the source package"),
        "discovery warnings must be quiet by default: {quiet:?}"
    );

    fs::write(&entry, content).expect("reset");
    let verbose = dotfmt(root_path)
        .args(["--verbose", "packages/web/src/index.css"])
        .run();
    assert!(verbose.success(), "{verbose:?}");
    assert!(
        verbose.stderr.contains("outside the source package"),
        "the sibling stylesheet must be reported under --verbose: {verbose:?}"
    );
}

/// A project under `app/` (not the tempdir itself): the test harness points
/// `HOME` at the tempdir, and discovery deliberately refuses to scan the home
/// directory.
fn nested_project(root: &Path, package_json: &str, dotfile: &str) -> PathBuf {
    let app = root.join("app");
    fs::create_dir_all(app.join("src")).expect("src");
    fs::write(app.join("package.json"), package_json).expect("package.json");
    fs::write(root.join("dotfmt.dotfile"), dotfile).expect("dotfmt.dotfile");
    app
}

/// `tailwind_order = project` on a v3 project cannot be honoured silently: the
/// project's order needs its JavaScript config, and JavaScript is never
/// executed. This used to succeed with the v4 order.
#[test]
fn project_order_on_a_v3_project_is_a_configuration_error_that_says_what_to_do() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"v3\",\"devDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
        "typescript {\n tailwind = on\n tailwind_order = project\n type_aware = false\n}\n",
    );
    fs::write(app.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
    fs::write(app.join("src/a.tsx"), SOURCE).expect("source");

    let output = dotfmt(root.path())
        .args(["--stdin", "app/src/a.tsx"])
        .stdin(SOURCE)
        .run();
    assert_eq!(output.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert!(output.stderr.contains("tailwind order:"), "{output:?}");
    assert!(
        output.stderr.contains("tailwind_order = auto"),
        "the diagnostic must say what to do: {output:?}"
    );
    assert!(
        output.stderr.contains("tailwind_version = 3"),
        "the diagnostic must name the native v3 escape hatch: {output:?}"
    );
}

/// The v3 notice is unconditional (`--verbose` is not required) and appears
/// once per project, not once per file.
#[test]
fn auto_order_on_a_v3_project_reports_the_native_v3_order_once_per_project() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"v3\",\"devDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
        "typescript {\n tailwind = on\n type_aware = false\n}\n",
    );
    fs::write(app.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
    for name in ["a.tsx", "b.tsx"] {
        fs::write(app.join("src").join(name), SOURCE).expect("source");
    }

    let output = dotfmt(root.path()).args(["app/src"]).run();
    assert!(output.success(), "{output:?}");
    assert_eq!(
        output.stderr.matches("Tailwind v3 order for").count(),
        1,
        "one notice per project, not per file: {output:?}"
    );
    assert!(
        output.stderr.contains("native v3 order"),
        "the notice must be self-explanatory: {output:?}"
    );
    // What the user loses must be named, not just "v3".
    for needle in ["theme.extend", "plugins", "prefix/separator", "corePlugins"] {
        assert!(
            output.stderr.contains(needle),
            "the notice must name {needle}: {output:?}"
        );
    }
    assert!(
        output
            .stderr
            .contains("prefixed class names may be unknown"),
        "{output:?}"
    );
}

/// `tailwind_order = rust` keeps the discovered prefix. This used to leave
/// `tw:p-4 tw:m-2 tw:flex` untouched because the CLI skipped discovery.
#[test]
fn rust_order_keeps_the_discovered_prefix() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"prefix\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        "typescript {\n tailwind = on\n tailwind_order = rust\n type_aware = false\n}\n",
    );
    fs::write(
        app.join("src/globals.css"),
        "@import \"tailwindcss\" prefix(tw);\n@theme { --color-brand: red; }\n",
    )
    .expect("globals");
    let source = "export const A=()=> <div className=\"tw:p-4 tw:flex tw:m-2\"/>;\n";
    fs::write(app.join("src/a.tsx"), source).expect("source");

    let output = dotfmt(root.path())
        .args(["--stdin", "app/src/a.tsx"])
        .stdin(source)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        output
            .stdout
            .contains("className=\"tw:m-2 tw:flex tw:p-4\""),
        "{output:?}"
    );
}

/// `tailwind_order = rust` always builds the built-in v4 order, but the project
/// can still be v3. The notice used to be keyed on the *engine* version, so this
/// case printed nothing at all.
#[test]
fn rust_order_on_a_v3_project_says_which_order_it_used() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"v3\",\"devDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
        "typescript {\n tailwind = on\n tailwind_order = rust\n type_aware = false\n}\n",
    );
    fs::write(app.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
    let source = "export const A=()=> <div className=\"tw-p-4 tw-m-2 tw-flex\"/>;\n";
    fs::write(app.join("src/a.tsx"), source).expect("source");

    let output = dotfmt(root.path())
        .args(["--stdin", "app/src/a.tsx"])
        .stdin(source)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        output
            .stderr
            .contains("tailwind_order = rust uses the built-in v4 order"),
        "the notice must name the override: {output:?}"
    );
    assert!(
        output.stderr.contains("tailwind_order = auto"),
        "and the way to get the v3 order: {output:?}"
    );
}

/// A design system that is missing its `@plugin` utilities must say so on the
/// default path, not only under `--verbose` and not only in the LSP.
#[test]
fn an_incomplete_design_system_is_reported_once_per_project() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"v4\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        "typescript {\n tailwind = on\n type_aware = false\n}\n",
    );
    fs::write(
        app.join("src/globals.css"),
        "@import \"tailwindcss\";\n@plugin \"@tailwindcss/typography\";\n",
    )
    .expect("globals");
    // `prose` comes from the plugin, so the design system is incomplete and the
    // list must keep its input order.
    let source = "export const A=()=> <div className=\"prose p-4 flex\"/>;\n";
    for name in ["a.tsx", "b.tsx"] {
        fs::write(app.join("src").join(name), source).expect("source");
    }

    let output = dotfmt(root.path()).args(["app/src"]).run();
    assert!(output.success(), "{output:?}");
    assert_eq!(
        output
            .stderr
            .matches("Tailwind design is incomplete for")
            .count(),
        1,
        "one notice per project, not per file: {output:?}"
    );
    assert!(
        output.stderr.contains("@plugin/@config is not executed"),
        "the notice must name the cause: {output:?}"
    );
    assert!(
        output.stderr.contains("keep their input order"),
        "and the consequence: {output:?}"
    );
    assert!(
        output.stderr.contains("--verbose"),
        "and how to see the details: {output:?}"
    );

    let formatted = fs::read_to_string(app.join("src/a.tsx")).expect("formatted");
    assert!(
        formatted.contains("className=\"prose p-4 flex\""),
        "class lists with an unknown class keep their input order: {formatted}"
    );
}

/// A remote `@import` is not a design-system gap: Tailwind skips it too. This
/// used to report "the design system is incomplete", return the class list
/// unchanged, and make `--check` call a file clean.
#[test]
fn a_google_fonts_import_does_not_disable_sorting() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"v4\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        "typescript {\n tailwind = on\n type_aware = false\n}\n",
    );
    fs::write(
        app.join("app.css"),
        "@import \"tailwindcss\";\n@import url(\"https://fonts.googleapis.com/css2?family=Inter\");\n",
    )
    .expect("app.css");
    let source = "export const A=()=> <div className=\"p-4 zzz flex\"/>;\n";
    fs::write(app.join("src/a.tsx"), source).expect("source");

    let output = dotfmt(root.path())
        .args(["--stdin", "app/src/a.tsx"])
        .stdin(source)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        !output.stderr.contains("Tailwind design is incomplete"),
        "a remote @import must not warn: {output:?}"
    );
    assert!(!output.stderr.contains("fonts.googleapis"), "{output:?}");
    assert!(
        output.stdout.contains("className=\"zzz flex p-4\""),
        "the list must still be sorted: {output:?}"
    );
}

/// `app.css` with an `@plugin` (JavaScript, never executed) and a theme, for the
/// three `tailwind_order` modes. The incomplete notice must describe what each
/// mode actually does with an unknown class.
fn incomplete_project(root: &Path, order: &str) -> PathBuf {
    let app = nested_project(
        root,
        "{\"name\":\"v4\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        &format!(
            "typescript {{\n tailwind = on\n tailwind_order = {order}\n type_aware = false\n}}\n"
        ),
    );
    fs::write(
        app.join("app.css"),
        "@import \"tailwindcss\";\n@plugin \"@tailwindcss/typography\";\n@theme { --spacing: 0.25rem; }\n",
    )
    .expect("app.css");
    app
}

const PROSE: &str = "export const A=()=> <div className=\"flex p-4 prose\"/>;\n";

/// `tailwind_order = rust` keeps the built-in engine, and
/// `conservative_fallback` deliberately does not apply there: the unknown class
/// is hoisted and the known ones are sorted. The notice used to promise the
/// opposite ("class lists containing them keep their input order").
#[test]
fn the_incomplete_notice_describes_the_rust_order() {
    let root = tempfile::tempdir().expect("project");
    let app = incomplete_project(root.path(), "rust");
    fs::write(app.join("src/a.tsx"), PROSE).expect("source");

    let output = dotfmt(root.path())
        .args(["--stdin", "app/src/a.tsx"])
        .stdin(PROSE)
        .run();
    assert!(output.success(), "{output:?}");
    let app = app.canonicalize().expect("app");
    assert_eq!(
        output.stderr,
        format!(
            "dotfmt: tailwind: Tailwind design is incomplete for {}: JavaScript @plugin/@config is not executed. Classes it would define are unknown, so they sort first, in their input order, and only the classes the built-in order knows are ranked. Use --verbose for details.\n",
            app.display()
        ),
        "the notice must describe what rust mode actually does"
    );
    assert!(
        output.stdout.contains("className=\"prose flex p-4\""),
        "rust mode hoists the unknown class: {output:?}"
    );
}

/// `auto` and `project` keep the input order, so their notice says so.
#[test]
fn the_incomplete_notice_describes_the_auto_and_project_orders() {
    for order in ["auto", "project"] {
        let root = tempfile::tempdir().expect("project");
        let app = incomplete_project(root.path(), order);
        fs::write(app.join("src/a.tsx"), PROSE).expect("source");

        let output = dotfmt(root.path())
            .args(["--stdin", "app/src/a.tsx"])
            .stdin(PROSE)
            .run();
        assert!(output.success(), "{order}: {output:?}");
        let app = app.canonicalize().expect("app");
        assert_eq!(
            output.stderr,
            format!(
                "dotfmt: tailwind: Tailwind design is incomplete for {}: JavaScript @plugin/@config is not executed. Classes it would define are unknown, so class lists containing them keep their input order. Use --verbose for details.\n",
                app.display()
            ),
            "{order}: the notice must describe what this mode actually does"
        );
        assert!(
            output.stdout.contains("className=\"flex p-4 prose\""),
            "{order}: the input order is kept: {output:?}"
        );
    }
}

/// A v3 project can be incomplete for its config *and* for an unreadable
/// `@import`. The v3 notice already covers the JavaScript cause, so the
/// incomplete notice must still name the CSS-graph one — the old rule matched
/// the warning text, so both causes collapsed into "JavaScript" and the missing
/// import was never reported.
#[test]
fn a_v3_project_names_the_css_graph_cause_next_to_the_javascript_one() {
    let root = tempfile::tempdir().expect("project");
    let app = nested_project(
        root.path(),
        "{\"name\":\"v3\",\"devDependencies\":{\"tailwindcss\":\"^3.4.0\"}}\n",
        "typescript {\n tailwind = on\n type_aware = false\n}\n",
    );
    fs::write(app.join("tailwind.config.js"), "module.exports = {};\n").expect("config");
    fs::write(
        app.join("globals.css"),
        "@tailwind base;\n@import \"./missing.css\";\n",
    )
    .expect("globals");
    let source = "export const A=()=> <div className=\"p-10 p-2\"/>;\n";
    fs::write(app.join("src/a.tsx"), source).expect("source");

    let output = dotfmt(root.path())
        .args(["--stdin", "app/src/a.tsx"])
        .stdin(source)
        .run();
    assert!(output.success(), "{output:?}");
    assert_eq!(
        output.stderr.matches("Tailwind v3 order for").count(),
        1,
        "{output:?}"
    );
    assert_eq!(
        output
            .stderr
            .matches("Tailwind design is incomplete for")
            .count(),
        1,
        "{output:?}"
    );
    assert!(
        output.stderr.contains("tailwind.config.js is not read"),
        "the v3 notice states the JavaScript cause: {output:?}"
    );
    assert!(
        output
            .stderr
            .contains("part of its stylesheet graph could not be read or resolved"),
        "the CSS-graph cause must be named too: {output:?}"
    );
    assert!(
        !output
            .stderr
            .contains("JavaScript @plugin/@config is not executed"),
        "a cause that was already stated is not repeated: {output:?}"
    );
}

/// Root manifest plus a workspace. `packages/legacy` pins v3, but discovery
/// picks the v4 stylesheet of `packages/modern`, which is outside the source
/// package.
fn sibling_stylesheet_project(root: &Path, legacy_own_stylesheet: bool) -> PathBuf {
    fs::write(
        root.join("package.json"),
        "{\"name\":\"root\",\"private\":true,\"workspaces\":[\"packages/*\"]}\n",
    )
    .expect("root manifest");
    fs::write(
        root.join("dotfmt.dotfile"),
        "typescript {\n  tailwind = on\n  type_aware = false\n}\n",
    )
    .expect("dotfile");
    let legacy = root.join("packages/legacy");
    fs::create_dir_all(&legacy).expect("legacy");
    fs::write(
        legacy.join("package.json"),
        "{\"name\":\"legacy\",\"dependencies\":{\"tailwindcss\":\"^3.4.17\"}}\n",
    )
    .expect("legacy manifest");
    let modern = root.join("packages/modern");
    fs::create_dir_all(&modern).expect("modern");
    fs::write(modern.join("app.css"), "@import \"tailwindcss\";\n").expect("modern stylesheet");
    if legacy_own_stylesheet {
        fs::write(legacy.join("app.css"), "@import \"tailwindcss\";\n").expect("legacy stylesheet");
    }
    fs::write(
        legacy.join("l.tsx"),
        "export const A=()=> <div className=\"p-10 p-2\"/>;\n",
    )
    .expect("source");
    legacy
}

/// A strong v4 CSS marker beats a `^3` range — right for the package that owns
/// the stylesheet, wrong to keep quiet about when the stylesheet came from a
/// sibling package. The notice used to be `--verbose` only, so a v3 package
/// sorted with a v4 table looked healthy.
#[test]
fn a_sibling_stylesheet_that_outranks_the_manifest_is_reported() {
    let root = tempfile::tempdir().expect("monorepo");
    let legacy = sibling_stylesheet_project(root.path(), false);

    let output = dotfmt(root.path()).args(["packages/legacy/l.tsx"]).run();
    assert!(output.success(), "{output:?}");
    let legacy = legacy.canonicalize().expect("legacy");
    let stylesheet = legacy
        .parent()
        .expect("packages")
        .join("modern/app.css")
        .canonicalize()
        .expect("stylesheet");
    assert!(
        output.stderr.contains(&format!(
            "Tailwind version conflict for {}",
            legacy.display()
        )),
        "the notice must name the source package: {output:?}"
    );
    for needle in [
        "package.json declares tailwindcss ^3.4.17",
        "written for Tailwind 4",
        "tailwind_version = 3",
    ] {
        assert!(
            output.stderr.contains(needle),
            "the notice must contain {needle:?}: {output:?}"
        );
    }
    assert!(
        output.stderr.contains(&stylesheet.display().to_string()),
        "the notice must name the stylesheet in use: {output:?}"
    );
    let formatted = fs::read_to_string(legacy.join("l.tsx")).expect("formatted");
    assert!(
        formatted.contains("className=\"p-2 p-10\""),
        "the v4 table is used: {formatted}"
    );
}

/// The control: a stylesheet inside the source package keeps the current
/// behaviour and adds no notice.
#[test]
fn a_stylesheet_inside_the_source_package_adds_no_conflict_notice() {
    let root = tempfile::tempdir().expect("monorepo");
    let legacy = sibling_stylesheet_project(root.path(), true);

    let output = dotfmt(root.path()).args(["packages/legacy/l.tsx"]).run();
    assert!(output.success(), "{output:?}");
    assert!(
        !output.stderr.contains("Tailwind version conflict"),
        "the owning package decides: {output:?}"
    );
    assert!(
        !output.stderr.contains("Tailwind"),
        "no project notice at all: {output:?}"
    );
    let formatted = fs::read_to_string(legacy.join("l.tsx")).expect("formatted");
    assert!(formatted.contains("className=\"p-2 p-10\""), "{formatted}");
}
