//! Independent CLI conformance for the Tailwind CSS language/dialect.
//!
//! Fixtures: `tests/fixtures/tailwind/`. Projects are created in temp dirs and
//! the binary runs with an empty PATH except where a test explicitly checks
//! that no external process is spawned. No Node, npm, or network is used.
//!
//! Run: `cargo test -p dotfmt --test tailwind_css`

#![forbid(unsafe_code)]

mod common;

use common::dotfmt;
use std::fs;
use std::path::Path;

use testkit::tree_pairs;

const GLOBALS: &str = include_str!("fixtures/tailwind/globals.css");
const IMPORTS: &str = include_str!("fixtures/tailwind/v4-imports.css");
const STYLE_HTML: &str = include_str!("fixtures/tailwind/style.html");
const PREFIX_STYLESHEET: &str = include_str!("fixtures/tailwind/prefix-stylesheet.css");
const PREFIX_CSS: &str = include_str!("fixtures/tailwind/prefix-app.css");
const PREFIX_PAGE: &str = include_str!("fixtures/tailwind/prefix-page.html");
const PREFIX_TSX: &str = include_str!("fixtures/tailwind/prefix-app.tsx");
const PREFIX_VUE: &str = include_str!("fixtures/tailwind/prefix-component.vue");
const PREFIX_SVELTE: &str = include_str!("fixtures/tailwind/prefix-component.svelte");
const PREFIX_ASTRO: &str = include_str!("fixtures/tailwind/prefix-component.astro");
const CONFIG: &str = "css {\n  tailwind_order = rust\n}\nhtml {\n  tailwind_order = rust\n}\n";

fn apply_line(text: &str) -> &str {
    text.split("@apply ")
        .nth(1)
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
}

fn assert_apply_contains(text: &str, classes: &[&str]) {
    let apply = apply_line(text);
    let tokens: Vec<&str> = apply.split_ascii_whitespace().collect();
    for class in classes {
        assert!(
            tokens.iter().any(|token| token == class),
            "missing {class:?} in @apply {apply:?}"
        );
    }
}

#[test]
fn lang_tailwindcss_and_alias_format_valid_imports_in_editor_mode() {
    let root = tree_pairs(&[("dotfmt.dotfile", CONFIG)]);
    let output = dotfmt(root.path())
        .args(["--editor", "-l", "tailwindcss"])
        .stdin(IMPORTS)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");

    for import in IMPORTS
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("@import"))
    {
        assert!(
            output.stdout.contains(import.trim_end_matches(';')),
            "import {import:?} missing from:\n{}",
            output.stdout
        );
    }
    for marker in [
        "@custom-variant dark (&:where(.dark, .dark *));",
        "@theme {",
        "--color-brand-500: oklch(0.62 0.19 259);",
        "--radius-card: 1.25rem;",
        "@utility tab-* {",
        "tab-size: --value(integer);",
        ".card {",
    ] {
        assert!(
            output.stdout.contains(marker),
            "missing {marker:?} in:\n{}",
            output.stdout
        );
    }
    assert_apply_contains(
        &output.stdout,
        &[
            "rounded-card",
            "bg-brand-500",
            "m-2",
            "flex",
            "items-center",
            "p-4",
            "text-white",
        ],
    );
    let m = output.stdout.find("m-2").expect("m-2");
    let p = output.stdout.find("p-4").expect("p-4");
    assert!(m < p, "m-2 must sort before p-4:\n{}", output.stdout);

    let alias = dotfmt(root.path())
        .args(["--editor", "-l", "tailwind"])
        .stdin(IMPORTS)
        .run();
    assert!(alias.success(), "{alias:?}");
    assert_eq!(alias.stdout, output.stdout);

    let second = dotfmt(root.path())
        .args(["--editor", "-l", "tailwindcss"])
        .stdin(&output.stdout)
        .run();
    assert!(second.success(), "{second:?}");
    assert_eq!(
        second.stdout, output.stdout,
        "editor formatting is not idempotent"
    );
}

#[test]
fn explain_auto_detects_tailwindcss_from_a_globals_stylesheet() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", "css {}\n"),
        ("globals.css", GLOBALS),
        ("plain.css", "a { color: red; }\n"),
        (
            "markers.css",
            "/* @tailwind base; */\na { content: \"@import \\\"tailwindcss\\\"\"; }\n",
        ),
    ]);
    let output = dotfmt(root.path()).args(["--explain", "globals.css"]).run();
    assert!(output.success(), "{output:?}");
    assert!(
        output
            .stdout
            .starts_with("language css\ndialect  tailwindcss\n"),
        "{output:?}"
    );
    assert!(output.stderr.is_empty(), "{output:?}");

    for plain in ["plain.css", "markers.css"] {
        let output = dotfmt(root.path()).args(["--explain", plain]).run();
        assert!(output.success(), "{plain}: {output:?}");
        assert!(
            output.stdout.starts_with("language css\ndialect  css\n"),
            "{plain}: {output:?}"
        );
    }
}

#[test]
fn missing_plugin_and_import_warn_only_with_verbose_and_never_fail() {
    let root = tree_pairs(&[
        (
            "package.json",
            "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        ),
        ("dotfmt.dotfile", "css {}\n"),
    ]);
    let file = root.path().join("globals.css");
    fs::write(&file, GLOBALS).expect("write globals.css");

    let quiet = dotfmt(root.path()).arg("globals.css").run();
    assert!(
        quiet.success(),
        "missing imports/plugins must not be a hard error: {quiet:?}"
    );
    assert!(
        !quiet.stderr.contains("missing-theme.css")
            && !quiet.stderr.contains("@tailwindcss/typography")
            && !quiet.stderr.contains("tailwind.config.js"),
        "warnings must be quiet without --verbose: {quiet:?}"
    );
    let formatted = fs::read_to_string(&file).expect("read formatted CSS");
    for marker in [
        "@import \"tailwindcss\";",
        "@import \"./missing-theme.css\";",
        "@plugin \"@tailwindcss/typography\";",
        "@config \"./tailwind.config.js\";",
        "@reference \"./theme.css\";",
        "@theme inline {",
        "@apply ",
    ] {
        assert!(
            formatted.contains(marker),
            "missing {marker:?} in:\n{formatted}"
        );
    }

    fs::write(&file, GLOBALS).expect("reset globals.css");
    let verbose = dotfmt(root.path()).args(["--verbose", "globals.css"]).run();
    assert!(verbose.success(), "{verbose:?}");
    for needle in [
        "missing-theme.css",
        "@tailwindcss/typography",
        "tailwind.config.js",
    ] {
        assert!(
            verbose.stderr.contains(needle),
            "expected a verbose warning mentioning {needle:?}:\n{}",
            verbose.stderr
        );
    }
    assert!(
        !verbose.stderr.contains("error") && !verbose.stderr.contains("panicked"),
        "{verbose:?}"
    );
}

#[cfg(unix)]
#[test]
fn auto_order_never_spawns_node_npm_npx_or_bun() {
    use std::os::unix::fs::PermissionsExt;

    let root = tree_pairs(&[("dotfmt.dotfile", "css {}\n")]);
    let bin = root.path().join("fake-bin");
    fs::create_dir(&bin).expect("fake bin dir");
    let sentinel = root.path().join("process-spawned");
    for program in ["node", "npm", "npx", "bun", "pnpm", "yarn"] {
        let path = bin.join(program);
        fs::write(
            &path,
            format!(
                "#!/bin/sh\n/usr/bin/touch '{}'\nexit 127\n",
                sentinel.display()
            ),
        )
        .expect("fake executable");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    let input = "@import \"tailwindcss\";\n@theme { --color-brand: red; }\n.card { @apply p-4 m-2 flex; }\n";
    let output = dotfmt(root.path())
        .env("PATH", &bin)
        .args(["--editor", "--stdin", "globals.css"])
        .stdin(input)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        !sentinel.exists(),
        "formatting spawned an external process via PATH={}:\n{}",
        bin.display(),
        output.stderr
    );
}

#[test]
fn html_style_tailwindcss_block_and_class_attributes_format() {
    let root = tree_pairs(&[("dotfmt.dotfile", CONFIG)]);
    let output = dotfmt(root.path())
        .args(["--editor", "--stdin", "style.html"])
        .stdin(STYLE_HTML)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let formatted = &output.stdout;
    assert!(
        formatted.contains("<style type=\"text/tailwindcss\">"),
        "{formatted}"
    );
    assert!(
        formatted.contains("@import \"tailwindcss\";"),
        "{formatted}"
    );
    assert!(formatted.contains("@theme inline {"), "{formatted}");
    assert!(formatted.contains("@apply "), "{formatted}");
    assert_apply_contains(formatted, &["p-4", "m-2", "flex", "items-center"]);
    assert!(
        formatted.contains("className=\""),
        "missing className: {formatted}"
    );
    let react = formatted
        .split("className=\"")
        .nth(1)
        .and_then(|value| value.split('"').next())
        .unwrap_or_default();
    let mut react_classes: Vec<&str> = react.split_ascii_whitespace().collect();
    react_classes.sort_unstable();
    assert_eq!(
        react_classes,
        ["flex", "items-center", "m-2", "p-4"],
        "className classes changed: {react:?}"
    );
    assert!(
        formatted.contains(":class="),
        "missing :class in:\n{formatted}"
    );
    let vue = formatted
        .split(":class=\"")
        .nth(1)
        .and_then(|value| value.split('"').next())
        .unwrap_or_default();
    for class in ["m-2", "flex", "p-4", "active"] {
        assert!(
            vue.contains(class),
            "vue expression lost {class:?}: {vue:?}"
        );
    }
    assert!(
        formatted.contains("<div class=\"p-4   m-2 flex\">"),
        "prettier-ignore attribute changed:\n{formatted}"
    );

    let second = dotfmt(root.path())
        .args(["--editor", "--stdin", "style.html"])
        .stdin(formatted)
        .run();
    assert!(second.success(), "{second:?}");
    assert_eq!(
        second.stdout, output.stdout,
        "HTML formatting is not idempotent"
    );
}

fn prefix_project() -> tempfile::TempDir {
    tree_pairs(&[
        (
            "package.json",
            "{\"name\":\"prefix-fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        ),
        (
            "dotfmt.dotfile",
            "css {\n  tailwind = on\n}\nhtml {\n  tailwind = on\n}\ntypescript {\n  tailwind = on\n  type_aware = false\n}\n",
        ),
        ("globals.css", PREFIX_STYLESHEET),
    ])
}

fn prefix_stdin(name: &str, content: &str) -> testkit::Ran {
    let root = prefix_project();
    let output = dotfmt(root.path())
        .args(["--editor", "--stdin", name])
        .stdin(content)
        .run();
    assert!(output.success(), "{name}: {output:?}");
    assert!(output.stderr.is_empty(), "{name}: {output:?}");
    output
}

#[test]
fn prefixed_css_apply_uses_the_project_prefix_and_dedupes() {
    let root = prefix_project();
    fs::write(root.path().join("app.css"), PREFIX_CSS).expect("app.css");
    let output = dotfmt(root.path()).arg("app.css").run();
    assert!(output.success(), "{output:?}");
    assert!(!output.stderr.contains("failed"), "{output:?}");

    let formatted = fs::read_to_string(root.path().join("app.css")).expect("formatted app.css");
    for exact in [
        "@apply tw:m-2 tw:flex tw:p-4;",
        "@apply tw:flex tw:hover:flex tw:md:flex tw:dark:flex;",
        "@apply tw:-inset-1/2 tw:-mt-2 tw:!p-4 tw:p-4!;",
        "@apply custom unprefixed-legacy tw:flex tw:p-4;",
    ] {
        assert!(
            formatted.contains(exact),
            "missing {exact:?} in:\n{formatted}"
        );
    }
    assert!(
        formatted.contains(".dedupe {\n  @apply tw:flex tw:p-4;\n}"),
        "known prefixed duplicates must dedupe:\n{formatted}"
    );
    assert!(
        !formatted.contains("tw:flex tw:flex"),
        "duplicate prefixed class survived:\n{formatted}"
    );

    let again = dotfmt(root.path()).arg("app.css").run();
    assert!(again.success(), "{again:?}");
    assert_eq!(
        fs::read_to_string(root.path().join("app.css")).expect("idempotent app.css"),
        formatted,
        "prefixed @apply formatting is not idempotent"
    );
}

#[test]
fn prefixed_html_jsx_vue_svelte_and_astro_class_lists_sort() {
    for (name, content, markers) in [
        (
            "prefix-page.html",
            PREFIX_PAGE,
            &[
                "tw:m-2 tw:flex tw:p-4",
                "custom unprefixed-legacy tw:flex tw:p-4",
            ][..],
        ),
        ("prefix-app.tsx", PREFIX_TSX, &["tw:m-2 tw:flex tw:p-4"][..]),
        (
            "prefix-component.vue",
            PREFIX_VUE,
            &["tw:m-2 tw:flex tw:p-4", "tw:dark:flex"][..],
        ),
        (
            "prefix-component.svelte",
            PREFIX_SVELTE,
            &["tw:m-2 tw:flex tw:p-4", "tw:dark:flex"][..],
        ),
        (
            "prefix-component.astro",
            PREFIX_ASTRO,
            &["tw:m-2 tw:flex tw:p-4", "tw:dark:flex"][..],
        ),
    ] {
        let output = prefix_stdin(name, content);
        for marker in markers {
            assert!(
                output.stdout.contains(marker),
                "{name}: missing {marker:?} in:\n{}",
                output.stdout
            );
        }
        let second = prefix_stdin(name, &output.stdout);
        assert_eq!(second.stdout, output.stdout, "{name}: not idempotent");
    }
}

#[test]
fn fixture_provenance_is_recorded_next_to_the_tests() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tailwind");
    let mut files = Vec::new();
    for entry in fs::read_dir(&dir).expect("fixture dir") {
        let path = entry.expect("fixture entry").path();
        if path.extension().is_some_and(|extension| {
            matches!(
                extension.to_str(),
                Some("css" | "html" | "tsx" | "vue" | "svelte" | "astro")
            )
        }) {
            let text = fs::read_to_string(&path).expect("read fixture");
            assert!(
                text.contains("Provenance:"),
                "{} has no provenance header",
                path.display()
            );
            files.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    files.sort();
    assert_eq!(
        files,
        [
            "globals.css",
            "prefix-app.css",
            "prefix-app.tsx",
            "prefix-component.astro",
            "prefix-component.svelte",
            "prefix-component.vue",
            "prefix-page.html",
            "prefix-stylesheet.css",
            "style.html",
            "v4-imports.css",
        ],
        "unexpected CLI fixture set"
    );
}
