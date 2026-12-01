//! Independent Tailwind CSS (`tailwindcss` dialect) formatting conformance.
//!
//! Fixtures live in `tests/fixtures/tailwind/` with provenance headers. The
//! corpus is real-world (shadcn/ui v4) plus synthetic and byte-level cases.
//! These tests never invoke Node, npm, or the network.
//!
//! Run: `cargo test -p dotfmt-css --test tailwind_css`

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dotfmt_css::config::{Config, LineEndings};
use dotfmt_css::dialect::Dialect;
use dotfmt_css::format;
use dotfmt_tailwind::{OrderTable, Sorter};

const FIXTURE_DIR: &str = "tests/fixtures/tailwind";

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(FIXTURE_DIR)
        .join(name)
}

fn fixture(name: &str) -> String {
    let path = fixture_path(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn sorter() -> Sorter {
    Sorter::new(
        Arc::new(OrderTable::from_pairs([
            ("bg-brand-500".to_owned(), Some(1)),
            ("bg-brand-600".to_owned(), Some(2)),
            ("rounded-card".to_owned(), Some(3)),
            ("m-2".to_owned(), Some(10)),
            ("mx-2".to_owned(), Some(11)),
            ("flex".to_owned(), Some(20)),
            ("items-center".to_owned(), Some(21)),
            ("p-4".to_owned(), Some(30)),
            ("p-4!".to_owned(), Some(31)),
            ("text-white".to_owned(), Some(40)),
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
    config.tailwind.dedupe = false;
    config
}

fn run(input: &str, config: &Config, dialect: Dialect) -> String {
    format(Path::new("globals.css"), input, config, dialect)
        .unwrap_or_else(|error| panic!("format failed: {error}\ninput:\n{input}",))
}

fn run_tailwind(input: &str) -> String {
    run(input, &config(), Dialect::Tailwind)
}

fn assert_idempotent(input: &str, config: &Config, dialect: Dialect) -> String {
    let once = run(input, config, dialect);
    let twice = run(&once, config, dialect);
    assert_eq!(once, twice, "not idempotent for dialect {dialect:?}");
    once
}

#[test]
fn import_matrix_golden_preserves_parameter_order_and_normalizes_layout() {
    let input = fixture("imports-matrix.css");
    let expected = fixture("imports-matrix.expected.css");
    let actual = run_tailwind(&input);
    assert_eq!(actual, expected);
    assert_idempotent(&input, &config(), Dialect::Tailwind);
}

#[test]
fn import_matrix_covers_every_documented_option() {
    let input = fixture("imports-matrix.css");
    for option in [
        "source(none)",
        "source(\"../src\")",
        "theme(static)",
        "theme(inline)",
        "theme(reference)",
        "theme(default)",
        "prefix(tw)",
        "important",
        "layer(theme)",
        "layer(base)",
        "layer(utilities)",
        "layer(components)",
        "supports(display: flex)",
        "supports(selector(:has(*)))",
        "screen",
        "print",
    ] {
        assert!(input.contains(option), "fixture lost option {option:?}");
    }
    let output = run_tailwind(&input);
    let input_imports: Vec<String> = input
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("@import"))
        .map(collapse_whitespace)
        .collect();
    let output_imports: Vec<String> = output
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("@import"))
        .map(collapse_whitespace)
        .collect();
    assert_eq!(
        input_imports, output_imports,
        "import order or text changed"
    );
}

#[test]
fn theme_option_matrix_preserves_each_option_and_multi_option_forms() {
    let input = fixture("theme-options.css");
    let output = run_tailwind(&input);
    for exact in [
        "@theme inline reference {",
        "@theme static prefix(tw) {",
        "@theme default {",
        "@theme reference {",
        "@theme prefix(tw) {",
        "@theme inline {",
        "@theme {",
        "--color-*: initial;",
        "--color-inline-reference: oklch(0.72 0.19 149.58);",
        "--color-static-prefixed: oklch(0.62 0.19 259);",
        "--radius-default: 0.5rem;",
        "--font-reference: ui-monospace, monospace;",
        "--text-display--line-height: 1;",
    ] {
        assert!(output.contains(exact), "missing {exact:?} in:\n{output}");
    }
    assert_idempotent(input.as_str(), &config(), Dialect::Tailwind);
}

#[test]
fn sensitive_preludes_strings_and_option_order_survive() {
    let input = r#"@import "tailwindcss" layer(theme) supports(display: flex) screen prefix(tw);
@source inline("{hover:,focus:,}bg-red-{50,{100..900..100},950}");
@source not inline("bg-debug-*");
@source not "../src/legacy/**";
@plugin "@tailwindcss/typography" { prose: true; prefix: "tw"; }
@config "./tailwind.config.js";
@reference "./app.css";
@custom-variant dark (&:where(.dark, .dark *));
@custom-variant pointer-coarse (@media (pointer: coarse));
@custom-variant print {
  @media print {
    @slot;
  }
}
@theme {
  --font-display: "Inter", ui-sans-serif, system-ui, sans-serif;
  --color-brand-500: oklch(0.62 0.19 259);
}
"#;
    let output = run_tailwind(input);
    for exact in [
        "@import \"tailwindcss\" layer(theme) supports(display: flex) screen prefix(tw);",
        "@source inline(\"{hover:,focus:,}bg-red-{50,{100..900..100},950}\");",
        "@source not inline(\"bg-debug-*\");",
        "@source not \"../src/legacy/**\";",
        "@plugin \"@tailwindcss/typography\" {\n  prose: true;\n  prefix: \"tw\";\n}",
        "@config \"./tailwind.config.js\";",
        "@reference \"./app.css\";",
        "@custom-variant dark (&:where(.dark, .dark *));",
        "@custom-variant pointer-coarse (@media (pointer: coarse));",
        "@custom-variant print {\n  @media print {\n    @slot;\n  }\n}",
        "--font-display: \"Inter\", ui-sans-serif, system-ui, sans-serif;",
    ] {
        assert!(output.contains(exact), "missing {exact:?} in:\n{output}");
    }
    assert_idempotent(input, &config(), Dialect::Tailwind);
}

#[test]
fn apply_comments_important_mixins_and_tilde_strings_match_prettier_semantics() {
    let cases = [
        (
            ".a{@apply p-4 /* keep */ m-2 flex;}",
            ".a {\n  @apply /* keep */ m-2 flex p-4;\n}\n",
        ),
        (
            ".a{@apply p-4 m-2 !important;}",
            ".a {\n  @apply m-2 p-4 !important;\n}\n",
        ),
        (".a{@apply p-4! m-2;}", ".a {\n  @apply m-2 p-4!;\n}\n"),
        (
            ".a{@apply ~\"p-4 m-2\";}",
            ".a {\n  @apply ~\"m-2 p-4\";\n}\n",
        ),
        (
            ".a{@apply --button-base;}",
            ".a {\n  @apply --button-base;\n}\n",
        ),
        (
            ".a{@apply --button-base p-4 m-2;}",
            ".a {\n  @apply --button-base m-2 p-4;\n}\n",
        ),
        (
            ".a{@apply p-4 m-2 flex items-center;}",
            ".a {\n  @apply m-2 flex items-center p-4;\n}\n",
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(run_tailwind(input), expected, "input {input:?}");
        assert_idempotent(input, &config(), Dialect::Tailwind);
    }
}

#[test]
fn every_tailwind_css_fixture_formats_idempotently_and_keeps_sensitive_text() {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(fixture_path("")).expect("fixture dir") {
        let path = entry.expect("fixture entry").path();
        if path.extension().is_some_and(|extension| extension == "css")
            && path
                .file_name()
                .is_some_and(|name| name != "imports-matrix.expected.css")
        {
            names.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    names.sort();
    assert!(
        names.iter().any(|name| name == "shadcn-v4-globals.css"),
        "real-world shadcn fixture missing: {names:?}"
    );
    assert!(
        names.iter().any(|name| name == "v3-legacy.css"),
        "v3 fixture missing: {names:?}"
    );

    for name in names {
        let input = fixture(&name);
        let output = assert_idempotent(&input, &config(), Dialect::Tailwind);
        assert_eq!(
            collect_comments(&input),
            collect_comments(&output),
            "{name}: comments changed"
        );
        assert_eq!(
            collect_apply_candidates(&input),
            collect_apply_candidates(&output),
            "{name}: @apply class multiset changed"
        );
        for string in collect_strings(&input) {
            if !string.is_empty() {
                assert!(
                    output.contains(&string),
                    "{name}: string content {string:?} disappeared"
                );
            }
        }
        for import in input
            .lines()
            .map(str::trim_start)
            .filter(|line| line.starts_with("@import"))
        {
            let normalized = normalize_import_line(import);
            assert!(
                output
                    .lines()
                    .any(|line| normalize_import_line(line.trim()) == normalized),
                "{name}: import {normalized:?} disappeared"
            );
        }
    }
}

#[test]
fn prettier_ignore_nodes_stay_byte_for_byte() {
    let input = fixture("prettier-ignore.css");
    let output = run_tailwind(&input);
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
    assert!(output.contains(".card-formatted {\n  @apply m-2 p-4;\n}"));
}

#[test]
fn bom_crlf_and_windows_line_endings_are_preserved() {
    let path = fixture_path("bom-crlf.css");
    let bytes = std::fs::read(&path).expect("read bom fixture");
    let input = String::from_utf8(bytes).expect("fixture is UTF-8");
    let output = run_tailwind(&input);
    assert!(output.starts_with('\u{feff}'), "{output:?}");
    assert!(!output.contains('\r'), "default output must be LF");
    assert!(output.contains("content: \"→ ✓ 🚀\";"), "{output}");
    assert!(output.contains("/* keep */"), "{output}");

    let windows = Config {
        line_endings: LineEndings::Windows,
        ..config()
    };
    let crlf = run(&input, &windows, Dialect::Tailwind);
    assert!(crlf.starts_with('\u{feff}'), "{crlf:?}");
    assert!(crlf.ends_with("\r\n"), "{crlf:?}");
    assert!(
        crlf.split("\r\n")
            .all(|line| !line.contains('\n') && !line.contains('\r')),
        "{crlf:?}"
    );
    assert_eq!(run(&crlf, &windows, Dialect::Tailwind), crlf);
}

#[test]
fn auto_detection_ignores_tailwind_looking_comments_strings_and_mixins() {
    let input = fixture("not-tailwind-markers.css");
    let output = assert_idempotent(&input, &config(), Dialect::Auto);
    assert!(output.contains("@import \\\"tailwindcss\\\""));
    assert!(
        output.contains("/* @tailwind base; @theme { --color-nope: red; } @utility fake {} */")
    );

    let mixin = ".a{@apply --mixin;}";
    assert_eq!(
        run(mixin, &Config::default(), Dialect::Auto),
        ".a {\n  @apply --mixin;\n}\n"
    );

    let detected = run(
        "@import \"tailwindcss\";\n.card{@apply p-4 m-2;}",
        &config(),
        Dialect::Auto,
    );
    assert!(detected.contains("@apply m-2 p-4;"), "{detected}");
}

#[test]
fn every_strong_marker_selects_the_tailwind_dialect() {
    for text in [
        "@import \"tailwindcss\";",
        "@import 'tailwindcss/theme.css' layer(theme);",
        "@tailwind base;",
        "@theme {}",
        "@theme inline {}",
        "@utility tab-* {}",
        "@custom-variant dark (&:where(.dark, .dark *));",
        "@source inline(\"bg-red-500\");",
        "@plugin \"@tailwindcss/typography\";",
        "@config \"./tailwind.config.js\";",
        "@reference \"./app.css\";",
        "@variant hover {}",
        ".a { @apply p-4 m-2; }",
    ] {
        assert_eq!(
            Dialect::detect(text),
            Some(Dialect::Tailwind),
            "marker not detected: {text}"
        );
    }
    for text in [
        "/* @tailwind base; */",
        ".a { content: \"@import \\\"tailwindcss\\\"\"; }",
        ".a { @apply --mixin; }",
    ] {
        assert_eq!(Dialect::detect(text), None, "false positive: {text}");
    }
}

fn collapse_whitespace(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_import_line(value: &str) -> String {
    collapse_whitespace(value).replace('\'', "\"")
}

/// End offset of a `/* ... */` comment starting at `index`, if any.
fn block_comment_end(text: &str, index: usize) -> Option<usize> {
    let rest = text.get(index..)?.strip_prefix("/*")?;
    rest.find("*/").map(|offset| index + 2 + offset + 2)
}

fn collect_comments(text: &str) -> Vec<String> {
    let mut comments = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(end) = block_comment_end(text, index) {
            let inner = &text[index + 2..end - 2];
            comments.push(collapse_whitespace(inner));
            index = end;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            index = string_end(text, index);
            continue;
        }
        index += 1;
    }
    comments.sort();
    comments
}

fn collect_strings(text: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(end) = block_comment_end(text, index) {
            index = end;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            let end = string_end(text, index);
            // `@apply ~"p-4 m-2"` is a sortable class list, not a literal.
            if index > 0 && bytes[index - 1] == b'~' {
                index = end.max(index + 1);
                continue;
            }
            let raw = text
                .get(index + 1..end.saturating_sub(1))
                .unwrap_or_default();
            strings.push(raw.to_owned());
            index = end.max(index + 1);
            continue;
        }
        index += 1;
    }
    strings
}

fn string_end(text: &str, start: usize) -> usize {
    let quote = text[start..].chars().next().expect("quote");
    let mut index = start + quote.len_utf8();
    let mut escaped = false;
    while index < text.len() {
        let character = text[index..].chars().next().expect("char");
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            return index + character.len_utf8();
        }
        index += character.len_utf8();
    }
    text.len()
}

fn collect_apply_candidates(text: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(end) = block_comment_end(text, index) {
            index = end;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            index = string_end(text, index);
            continue;
        }
        if bytes[index..].starts_with(b"@apply")
            && bytes
                .get(index + 6)
                .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'-')
        {
            let start = index + 6;
            let end = find_apply_end(text, start);
            let statement = strip_comments(&text[start..end]);
            for token in dotfmt_tailwind::split_classes(&statement) {
                if token.is_empty() || token == "!important" || token == "!" {
                    continue;
                }
                if let Some(inner) = token
                    .strip_prefix("~\"")
                    .and_then(|inner| inner.strip_suffix('"'))
                {
                    for inner in dotfmt_tailwind::split_classes(inner) {
                        *counts.entry(inner.to_owned()).or_insert(0) += 1;
                    }
                } else {
                    *counts.entry(token.to_owned()).or_insert(0) += 1;
                }
            }
            index = end;
            continue;
        }
        index += 1;
    }
    counts
}

fn find_apply_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = start;
    let mut depth = 0usize;
    while index < bytes.len() {
        if let Some(end) = block_comment_end(text, index) {
            index = end;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            index = string_end(text, index);
            continue;
        }
        match bytes[index] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return index,
            _ => {}
        }
        index += 1;
    }
    text.len()
}

fn strip_comments(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if let Some(end) = block_comment_end(text, index) {
            output.push(' ');
            index = end;
            continue;
        }
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            let end = string_end(text, index);
            output.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let character = text[index..].chars().next().expect("character");
        output.push(character);
        index += character.len_utf8();
    }
    output
}
