//! `Dialect::detect` conformance: only strong Tailwind markers count, and
//! markers inside comments/strings (or dashed-only `@apply` CSS mixins) do not.
//!
//! Run: `cargo test -p dotfmt-css --test tailwind_detect`
//!
//! Pending: `Dialect::detect` is owned by the CSS workstream. The recognition
//! workstream already calls it from CLI/LSP, so this file is the API contract.

#![forbid(unsafe_code)]

use dotfmt_css::dialect::Dialect;

const NOT_TAILWIND: &str = include_str!("fixtures/tailwind/not-tailwind-markers.css");

fn detect(input: &str) -> Option<Dialect> {
    Dialect::detect(input)
}

#[test]
fn strong_v4_markers_are_detected() {
    for input in [
        "@import \"tailwindcss\";",
        "@import 'tailwindcss/theme.css' layer(theme);",
        "@import \"tailwindcss/utilities.css\" source(none);",
        "@theme { --color-brand: red; }",
        "@theme inline { --font-sans: var(--font-sans); }",
        "@utility content-auto { content-visibility: auto; }",
        "@utility tab-* { tab-size: --value(integer); }",
        "@custom-variant dark (&:where(.dark, .dark *));",
        "@source inline(\"bg-red-500\");",
        "@plugin \"@tailwindcss/typography\";",
        "@config \"./tailwind.config.js\";",
        "@reference \"./app.css\";",
        "@variant hover { color: red; }",
    ] {
        assert_eq!(detect(input), Some(Dialect::Tailwind), "{input:?}");
    }
}

#[test]
fn v3_markers_are_detected() {
    for input in [
        "@tailwind base;",
        "@tailwind components;",
        "@tailwind utilities;",
        "@layer base { @tailwind base; }",
    ] {
        assert_eq!(detect(input), Some(Dialect::Tailwind), "{input:?}");
    }
}

#[test]
fn apply_is_a_marker_only_with_a_real_utility() {
    for input in [
        "@apply p-4;",
        "a { @apply p-4 m-2; }",
        "a { @apply flex items-center; }",
        "a { @apply --button-base p-4; }",
        "a { @apply ~\"p-4 m-2\"; }",
    ] {
        assert_eq!(detect(input), Some(Dialect::Tailwind), "{input:?}");
    }

    for input in [
        "a { @apply --button-base; }",
        "a { @apply --css-mixin; }",
        "@apply --mixin;",
    ] {
        assert_eq!(detect(input), None, "dashed-only mixin: {input:?}");
    }
}

#[test]
fn comments_and_strings_do_not_trigger_detection() {
    for input in [
        "/* @tailwind base; */ a { color: red; }",
        "/* @theme { --color-brand: red; } */",
        "a { content: \"@import \\\"tailwindcss\\\";\"; }",
        "a { content: '@apply p-4 m-2;'; }",
        "a { --marker: \"@source inline(\\\"bg-red-500\\\")\"; }",
        "a { background: url(\"data:text/plain,@theme\") }",
    ] {
        assert_eq!(detect(input), None, "false positive: {input:?}");
    }
    assert_eq!(detect(NOT_TAILWIND), None);
}

#[test]
fn ordinary_css_and_unrelated_imports_are_not_detected() {
    for input in [
        "",
        "a { color: red; }",
        "@import \"./reset.css\";",
        "@import \"normalize.css\" layer(base);",
        "@media (min-width: 40rem) { a { color: red; } }",
        "@custom-media --narrow (width < 30rem);",
        "@application foo { color: red; }",
    ] {
        assert_eq!(detect(input), None, "{input:?}");
    }
}

#[test]
fn marker_detection_is_not_confused_by_crlf_or_bom() {
    assert_eq!(
        detect("\u{feff}@import \"tailwindcss\";\r\n@theme {\r\n  --color-brand: red;\r\n}\r\n"),
        Some(Dialect::Tailwind)
    );
}

#[test]
fn tailwind_aliases_resolve_to_the_same_dialect() {
    assert_eq!(
        Dialect::parse("tailwindcss", true).unwrap(),
        Dialect::Tailwind
    );
    assert_eq!(Dialect::parse("tailwind", true).unwrap(), Dialect::Tailwind);
    assert_eq!(Dialect::Tailwind.name(), "tailwindcss");
    assert_eq!(Dialect::Tailwind.syntax(), malva::Syntax::Css);
}
