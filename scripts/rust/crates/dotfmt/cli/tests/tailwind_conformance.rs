//! End-to-end CLI conformance for Tailwind CSS recognition and formatting.
//!
//! Run: `cargo test -p dotfmt --test tailwind_conformance`
//!
//! Pending: `--explain` auto-detection depends on `Dialect::detect` (CSS
//! workstream). Formatting tests use `tailwind_order = rust` so they never
//! touch Node, npm, or a project Tailwind install.

#![forbid(unsafe_code)]

mod common;

use common::dotfmt;
use std::collections::BTreeMap;
use std::fs;
use testkit::tree_pairs;

const CONFIG: &str = "css {\n  tailwind_order = rust\n}\nhtml {\n  tailwind_order = rust\n}\n";

fn multiset(classes: &str) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for class in classes.split_ascii_whitespace() {
        *counts.entry(class).or_insert(0) += 1;
    }
    counts
}

fn class_values<'a>(html: &'a str, attribute: &str) -> Vec<&'a str> {
    // Require the attribute to start a token, so `class` does not also match
    // `:class`/`v-bind:class` framework expressions.
    let needle = format!(" {attribute}=\"");
    let mut values = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(&needle) {
        let value_start = start + needle.len();
        let Some(end) = rest[value_start..].find('"') else {
            break;
        };
        values.push(&rest[value_start..value_start + end]);
        rest = &rest[value_start + end + 1..];
    }
    values
}

#[test]
fn lang_tailwindcss_formats_css_and_apply() {
    let root = tree_pairs(&[("dotfmt.dotfile", CONFIG)]);
    let input = "@import \"tailwindcss\";\n@theme{--color-brand:oklch(0.62 0.19 259)}\n.card{@apply p-4 m-2 flex;}\n";
    let output = dotfmt(root.path())
        .args(["--editor", "-l", "tailwindcss"])
        .stdin(input)
        .run();
    assert!(output.success(), "{output:?}");
    assert!(
        output.stdout.contains("@import \"tailwindcss\";"),
        "{output:?}"
    );
    assert!(
        output
            .stdout
            .contains("@theme {\n  --color-brand: oklch(0.62 0.19 259);\n}"),
        "{output:?}"
    );
    assert!(output.stdout.contains(".card {"), "{output:?}");
    let apply = output.stdout.split("@apply ").nth(1).unwrap_or_default();
    let apply = apply.split(';').next().unwrap_or_default();
    for class in ["p-4", "m-2", "flex"] {
        assert!(
            apply.split_ascii_whitespace().any(|item| item == class),
            "{apply:?}"
        );
    }
    assert_eq!(apply.split_ascii_whitespace().count(), 3, "{apply:?}");
    assert!(output.stderr.is_empty(), "{output:?}");

    let alias = dotfmt(root.path())
        .args(["--editor", "-l", "tailwind"])
        .stdin(input)
        .run();
    assert!(alias.success(), "{alias:?}");
    assert_eq!(alias.stdout, output.stdout);
}

#[test]
fn explain_detects_tailwindcss_from_a_globals_file() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        (
            "globals.css",
            "@import \"tailwindcss\";\n@theme { --color-brand: red; }\n",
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
}

#[test]
fn explain_keeps_ordinary_css_as_css() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        ("plain.css", "a { color: red; }\n"),
        (
            "markers.css",
            "/* @tailwind base; */\na { content: \"@import \\\"tailwindcss\\\"\"; }\n",
        ),
    ]);
    for path in ["plain.css", "markers.css"] {
        let output = dotfmt(root.path()).args(["--explain", path]).run();
        assert!(output.success(), "{path}: {output:?}");
        assert!(
            output.stdout.starts_with("language css\ndialect  css\n"),
            "{path}: {output:?}"
        );
    }
}

#[test]
fn stdin_tailwind_stylesheet_roundtrips_and_is_idempotent() {
    let root = tree_pairs(&[("dotfmt.dotfile", CONFIG)]);
    let input = "@import \"tailwindcss\";\n@custom-variant dark (&:where(.dark, .dark *));\n.card{color:red}\n";
    let first = dotfmt(root.path())
        .args(["--stdin", "styles/globals.css"])
        .stdin(input)
        .run();
    assert!(first.success(), "{first:?}");
    assert_eq!(
        first.stdout,
        "@import \"tailwindcss\";\n@custom-variant dark (&:where(.dark, .dark *));\n.card {\n  color: red;\n}\n"
    );
    let second = dotfmt(root.path())
        .args(["--stdin", "styles/globals.css"])
        .stdin(&first.stdout)
        .run();
    assert!(second.success(), "{second:?}");
    assert_eq!(second.stdout, first.stdout);
}

#[test]
fn v3_project_entry_is_detected_without_executing_the_js_config() {
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../languages/css/tests/fixtures/tailwind/v3-project"
    );
    let package = fs::read_to_string(format!("{fixture}/package.json")).unwrap();
    let config = fs::read_to_string(format!("{fixture}/tailwind.config.js")).unwrap();
    let css = fs::read_to_string(format!("{fixture}/src/app.css")).unwrap();
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        ("package.json", &package),
        ("tailwind.config.js", &config),
        ("src/app.css", &css),
    ]);
    let output = dotfmt(root.path()).args(["--explain", "src/app.css"]).run();
    assert!(output.success(), "{output:?}");
    assert!(
        output
            .stdout
            .starts_with("language css\ndialect  tailwindcss\n"),
        "{output:?}"
    );
    // The unexecuted config stays byte-identical; formatting the CSS also works.
    let formatted = dotfmt(root.path()).arg("src/app.css").run();
    assert!(formatted.success(), "{formatted:?}");
    let css = fs::read_to_string(root.path().join("src/app.css")).unwrap();
    assert!(css.contains("@tailwind base;"), "{css}");
    assert!(css.contains("@apply "), "{css}");
    for class in ["p-4", "m-2", "flex", "items-center"] {
        assert!(css.contains(class), "{css}");
    }
    assert_eq!(
        fs::read_to_string(root.path().join("tailwind.config.js")).unwrap(),
        config
    );
}

#[test]
fn html_class_attributes_and_tailwindcss_style_block_keep_their_classes() {
    let root = tree_pairs(&[("dotfmt.dotfile", CONFIG)]);
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../languages/css/tests/fixtures/tailwind/page.html"
    );
    let input = fs::read_to_string(fixture).unwrap();
    let output = dotfmt(root.path())
        .args(["--editor", "--stdin", "page.html"])
        .stdin(&input)
        .run();
    assert!(output.success(), "{output:?}");
    let formatted = &output.stdout;
    assert!(
        formatted.contains("<style type=\"text/tailwindcss\">"),
        "{formatted}"
    );
    assert!(formatted.contains("@theme {"), "{formatted}");
    let apply = formatted.split("@apply ").nth(1).unwrap_or_default();
    let apply = apply.split(';').next().unwrap_or_default();
    for class in ["p-4", "m-2", "flex", "items-center"] {
        assert!(
            apply.split_ascii_whitespace().any(|item| item == class),
            "{apply:?}"
        );
    }
    for attribute in ["class", "className"] {
        let before = class_values(&input, attribute);
        let after = class_values(formatted, attribute);
        assert_eq!(before.len(), after.len(), "{attribute}: {formatted}");
        for (before, after) in before.iter().zip(after.iter()) {
            assert_eq!(
                multiset(before),
                multiset(after),
                "{attribute}: {formatted}"
            );
        }
    }
    // Framework expressions are preserved, not rewritten as plain classes.
    let vue = formatted
        .split(":class=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    for token in ["p-4", "m-2", "flex", "active"] {
        assert!(vue.contains(token), "vue expression lost {token}: {vue:?}");
    }
    let vue_bind = formatted
        .split("v-bind:class=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    for token in ["p-4", "m-2", "flex"] {
        assert!(
            vue_bind.contains(token),
            "v-bind expression lost {token}: {vue_bind:?}"
        );
    }
}
