//! Tailwind CSS shield/import/directive/apply conformance goldens.
//!
//! Fixtures: `tests/fixtures/tailwind/`. These tests are deliberately scoped to
//! `dotfmt-css`; they use an explicit tiny order table so they do not depend on
//! the native engine or on Node/project discovery.
//!
//! Run: `cargo test -p dotfmt-css --test tailwind_shield`
//!
//! Pending: the shield and `@apply` fixes are being implemented by the CSS
//! workstream. Until then the exact goldens/corpus checks here are the intended
//! acceptance tests.

#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;

use dotfmt_css::config::{Config, LineEndings};
use dotfmt_css::dialect::Dialect;
use dotfmt_css::format;
use dotfmt_tailwind::{OrderTable, Sorter};

const FEATURES: &str = include_str!("fixtures/tailwind/v4-features.css");
const SHADCN: &str = include_str!("fixtures/tailwind/shadcn-v4-globals.css");
const V3: &str = include_str!("fixtures/tailwind/v3-legacy.css");
const MODULE: &str = include_str!("fixtures/tailwind/module.css");
const TRICKY: &str = include_str!("fixtures/tailwind/tricky.css");
const IGNORE: &str = include_str!("fixtures/tailwind/prettier-ignore.css");
const BOM_CRLF: &[u8] = include_bytes!("fixtures/tailwind/bom-crlf.css");

fn sorter() -> Sorter {
    Sorter::new(
        Arc::new(OrderTable::from_pairs([
            ("bg-blue-500".to_owned(), Some(1)),
            ("bg-brand-500".to_owned(), Some(2)),
            ("rounded-card".to_owned(), Some(3)),
            ("px-4".to_owned(), Some(10)),
            ("py-2".to_owned(), Some(11)),
            ("m-2".to_owned(), Some(20)),
            ("flex".to_owned(), Some(30)),
            ("items-center".to_owned(), Some(31)),
            ("font-bold".to_owned(), Some(40)),
            ("p-4".to_owned(), Some(50)),
            ("p-4!".to_owned(), Some(51)),
            ("text-white".to_owned(), Some(60)),
            ("hover:bg-blue-700".to_owned(), Some(70)),
            ("focus:ring-2".to_owned(), Some(80)),
        ])),
        dotfmt_tailwind::Config::default(),
    )
}

fn config() -> Config {
    let mut config = Config {
        tailwind_sorter: Some(sorter()),
        ..Config::default()
    };
    config.tailwind.mode = dotfmt_tailwind::Mode::On;
    config
}

fn run(input: &str, config: &Config, dialect: Dialect) -> String {
    format(Path::new("globals.css"), input, config, dialect)
        .unwrap_or_else(|error| panic!("format failed: {error}\ninput:\n{input}"))
}

fn run_tailwind(input: &str) -> String {
    run(input, &config(), Dialect::Tailwind)
}

fn assert_idempotent(input: &str, config: &Config, dialect: Dialect) {
    let once = run(input, config, dialect);
    let twice = run(&once, config, dialect);
    assert_eq!(once, twice, "not idempotent for dialect {dialect:?}");
}

#[test]
fn import_options_are_shielded_and_whitespace_is_normalized() {
    let input = r#"@import   "tailwindcss"   source(none)   layer(theme);
@import "tailwindcss/theme.css" layer(theme) supports(display: flex) screen prefix(tw);
@import "tailwindcss/utilities.css" source(none) theme(inline) prefix(tw) layer(utilities);
@import "./local.css" layer(components) supports(selector(:has(*)));
@import url("https://fonts.example.invalid/css2?family=Inter");
"#;
    let expected = r#"@import "tailwindcss" source(none) layer(theme);
@import "tailwindcss/theme.css" layer(theme) supports(display: flex) screen prefix(tw);
@import "tailwindcss/utilities.css" source(none) theme(inline) prefix(tw) layer(utilities);
@import "./local.css" layer(components) supports(selector(:has(*)));
@import url("https://fonts.example.invalid/css2?family=Inter");
"#;
    let output = run_tailwind(input);
    assert_eq!(output, expected);
    assert_idempotent(input, &config(), Dialect::Tailwind);
}

#[test]
fn theme_utility_and_variant_goldens() {
    let input = r#"@theme inline{--font-sans:var(--font-sans);--color-background:var(--background)}
@theme reference{--color-reference-only:oklch(0.72 0.19 149.58)}
@theme prefix(tw){--color-brand-500:oklch(0.62 0.19 259)}
@utility content-auto{content-visibility:auto}
@utility tab-*{tab-size:--value(integer)}
@utility -inset-*{inset:calc(var(--spacing)*-1*--value(integer))}
@utility scrollbar-hidden{&::-webkit-scrollbar{display:none}.child{@apply p-4 m-2;}}
@custom-variant dark (&:where(.dark,.dark *));
@custom-variant any-hover{@media (any-hover:hover){&:hover{@slot;}}}
@source inline("{hover:,focus:,}bg-red-{50,{100..900..100},950}");
"#;
    let expected = r#"@theme inline {
  --font-sans: var(--font-sans);
  --color-background: var(--background);
}
@theme reference {
  --color-reference-only: oklch(0.72 0.19 149.58);
}
@theme prefix(tw) {
  --color-brand-500: oklch(0.62 0.19 259);
}
@utility content-auto {
  content-visibility: auto;
}
@utility tab-* {
  tab-size: --value(integer);
}
@utility -inset-* {
  inset: calc(var(--spacing) * -1 * --value(integer));
}
@utility scrollbar-hidden {
  &::-webkit-scrollbar {
    display: none;
  }
  .child {
    @apply m-2 p-4;
  }
}
@custom-variant dark (&:where(.dark,.dark *));
@custom-variant any-hover {
  @media (any-hover: hover) {
    &:hover {
      @slot;
    }
  }
}
@source inline("{hover:,focus:,}bg-red-{50,{100..900..100},950}");
"#;
    let output = run_tailwind(input);
    assert_eq!(output, expected);
    assert_idempotent(input, &config(), Dialect::Tailwind);
}

#[test]
fn apply_comments_important_tilde_and_dashed_mixins_match_prettier() {
    assert_eq!(
        run_tailwind("a{@apply p-4 /* keep */ m-2 flex items-center;}"),
        "a {\n  @apply /* keep */ m-2 flex items-center p-4;\n}\n"
    );
    assert_eq!(
        run_tailwind("a{@apply p-4 m-2 !important;}"),
        "a {\n  @apply m-2 p-4 !important;\n}\n"
    );
    assert_eq!(
        run_tailwind("a{@apply p-4! m-2;}"),
        "a {\n  @apply m-2 p-4!;\n}\n"
    );
    assert_eq!(
        run_tailwind("a{@apply ~\"p-4 m-2\";}"),
        "a {\n  @apply ~\"m-2 p-4\";\n}\n"
    );
    assert_eq!(
        run_tailwind("a{@apply --button-base;}"),
        "a {\n  @apply --button-base;\n}\n"
    );
    assert_eq!(
        run_tailwind("a{@apply --button-base p-4 m-2;}"),
        "a {\n  @apply --button-base m-2 p-4;\n}\n"
    );
}

#[test]
fn full_v4_feature_fixture_is_preserved_and_idempotent() {
    let output = run_tailwind(FEATURES);

    for marker in [
        "@import \"tailwindcss\"",
        "theme(inline)",
        "source(none)",
        "prefix(tw)",
        "layer(utilities)",
        "@custom-variant dark",
        "@custom-variant any-hover",
        "@utility content-auto",
        "@utility tab-*",
        "@utility -inset-*",
        "@utility scrollbar-hidden",
        "@source inline(\"{hover:,focus:,}bg-red-{50,{100..900..100},950}\")",
        "@plugin \"@tailwindcss/typography\"",
        "@config \"../tailwind.config.js\"",
        "@reference \"./app.css\"",
        "@variant hover",
        "@apply /* keep */ m-2 flex items-center p-4;",
    ] {
        assert!(output.contains(marker), "missing {marker:?} in:\n{output}");
    }
    // Ignored nodes stay byte-for-byte even inside a large fixture.
    assert!(
        output.contains("@theme{--color-ignored:oklch(0.5  0.1 200);}"),
        "{output}"
    );
    assert!(output.contains(".ignored{@apply p-4   m-2;}"), "{output}");
    // Strings/comments that merely look like directives are untouched.
    assert!(output.contains("content: \"@apply p-4 m-2;\";"), "{output}");
    assert!(
        output.contains("data:image/svg+xml;charset=utf-8,<svg"),
        "{output}"
    );
    assert_idempotent(FEATURES, &config(), Dialect::Tailwind);
}

#[test]
fn real_shadcn_v4_stylesheet_is_preserved_and_idempotent() {
    let output = run_tailwind(SHADCN);
    for marker in [
        "@import \"tailwindcss\";",
        "@import \"tw-animate-css\";",
        "@source \"../node_modules/streamdown/dist/*.js\";",
        "@custom-variant dark (&:is(.dark *));",
        "@theme inline {",
        "@layer base {",
        "@apply border-border outline-ring/50;",
    ] {
        assert!(output.contains(marker), "missing {marker:?}");
    }
    assert_idempotent(SHADCN, &config(), Dialect::Tailwind);
}

#[test]
fn v3_legacy_fixture_keeps_directives_and_sorts_apply() {
    let output = run_tailwind(V3);
    for marker in [
        "@tailwind base;",
        "@tailwind components;",
        "@tailwind utilities;",
        "@layer components {",
        "@screen md {",
        "@variants hover, focus {",
        "@responsive {",
        "@config \"./tailwind.config.js\";",
    ] {
        assert!(output.contains(marker), "missing {marker:?} in:\n{output}");
    }
    assert!(
        output.contains("@apply m-2 p-4; /* keep */")
            || output.contains("@apply /* keep */ m-2 p-4;")
    );
    assert!(output.contains(".legacy-ignored{@apply p-4   m-2;}"));
    assert_idempotent(V3, &config(), Dialect::Tailwind);
}

#[test]
fn css_module_reference_and_apply_are_preserved() {
    let output = run_tailwind(MODULE);
    assert!(
        output.contains("@reference \"./v4-features.css\";"),
        "{output}"
    );
    assert!(
        output.contains("@apply bg-brand-500 rounded-card m-2 flex items-center p-4 text-white;"),
        "{output}"
    );
    assert!(output.contains("@apply --card-base;"), "{output}");
    assert_idempotent(MODULE, &config(), Dialect::Tailwind);
}

#[test]
fn prettier_ignore_nodes_stay_byte_for_byte() {
    let output = run_tailwind(IGNORE);
    for ignored in [
        "@import \"tailwindcss\"   source(none)    layer(theme);",
        "@theme{--color-raw:oklch(0.5  0.1 200);--spacing:0.25rem;}",
        "@utility tab-*{tab-size:--value(integer);}",
        ".card{@apply p-4   m-2;}",
    ] {
        assert!(
            output.contains(ignored),
            "ignored node changed: {ignored:?}\n{output}"
        );
    }
    assert!(
        output.contains(".card-formatted {\n  @apply m-2 p-4;\n}"),
        "{output}"
    );
    assert_idempotent(IGNORE, &config(), Dialect::Tailwind);
}

#[test]
fn bom_crlf_and_unicode_are_preserved_without_corruption() {
    let input = String::from_utf8_lossy(BOM_CRLF);
    let output = run_tailwind(&input);
    assert!(output.starts_with('\u{feff}'), "{output:?}");
    assert!(!output.contains('\r'), "{output:?}");
    assert!(output.contains("content: \"→ ✓ 🚀\";"), "{output}");
    assert!(output.contains("/* keep */ m-2 p-4"), "{output}");
    assert!(output.contains("@theme {\n  --color-brand-500: oklch(0.62 0.19 259);\n}"));
    let twice = run(&output, &config(), Dialect::Tailwind);
    assert_eq!(output, twice);

    let windows = Config {
        line_endings: LineEndings::Windows,
        ..config()
    };
    let crlf = run(&input, &windows, Dialect::Tailwind);
    assert!(crlf.starts_with('\u{feff}'), "{crlf:?}");
    assert!(crlf.ends_with("\r\n"), "{crlf:?}");
    assert!(
        crlf.split("\r\n")
            .all(|line| !line.contains('\n') && !line.contains('\r'))
    );
    assert_eq!(run(&crlf, &windows, Dialect::Tailwind), crlf);
}

#[test]
fn tricky_strings_and_arbitrary_values_survive_formatting() {
    let output = run_tailwind(TRICKY);
    for marker in [
        "unicode-クラス::after",
        "content: \"→ ✓ 🚀 \\201Cquote\\201D\";",
        "content: \"@import \\\"tailwindcss\\\"; @theme { --color-nope: red; }\";",
        "url(\"data:image/svg+xml;charset=utf-8,<svg xmlns='http://www.w3.org/2000/svg'><text>%3B%7D%7B</text></svg>\")",
        "@apply bg-[url('/a b.svg')] content-['{hello world}'] grid-cols-[repeat(2,minmax(0,1fr))] p-4;",
    ] {
        assert!(output.contains(marker), "missing {marker:?} in:\n{output}");
    }
    assert_idempotent(TRICKY, &config(), Dialect::Tailwind);
}

#[test]
fn explicit_css_dialect_can_opt_out_of_tailwind_handling() {
    // An explicit `dialect = css` stays ordinary CSS even for a Tailwind file.
    let mut css = config();
    css.dialect = Dialect::Css;
    let output = run("@theme{--color-brand:red}", &css, Dialect::Auto);
    assert_eq!(output, "@theme {\n  --color-brand: red;\n}\n");
}
