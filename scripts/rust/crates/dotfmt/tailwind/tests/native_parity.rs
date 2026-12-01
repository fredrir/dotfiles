//! Native-engine conformance against the development-time Prettier parity data.
//!
//! Data: `tests/fixtures/parity_v4.json`, generated with
//! `prettier-plugin-tailwindcss 0.8.1` + `tailwindcss 4.3.4` from
//! `tests/fixtures/parity-theme.css`. The provenance block in the JSON is the
//! source of truth. Runtime tests never invoke Node.
//!
//! Run: `cargo test -p dotfmt-tailwind --test native_parity`

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::sync::Arc;

use dotfmt_tailwind::engine::{EngineOptions, NativeEngine};
use dotfmt_tailwind::project::{CustomVariant, ThemeModel, ThemeVariable, UtilityDefinition};
use dotfmt_tailwind::{Config, Sorter};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Corpus {
    provenance: Provenance,
    default: Section,
    custom: Section,
    options: Vec<OptionSection>,
}

#[derive(Debug, Deserialize)]
struct Provenance {
    generator: String,
    tailwindcss: String,
    license: String,
}

#[derive(Debug, Deserialize)]
struct Section {
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct OptionSection {
    name: String,
    #[serde(default)]
    options: OptionFlags,
    cases: Vec<Case>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct OptionFlags {
    preserve_duplicates: bool,
    preserve_whitespace: bool,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    input: String,
    expected: String,
}

fn corpus() -> Corpus {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parity_v4.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!("read {}: {error}", path.display());
    });
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

/// A hand-written mirror of `tests/fixtures/parity-theme.css` so this test does
/// not depend on the discovery workstream. Keep the two in sync.
fn parity_theme() -> ThemeModel {
    let var = |name: &str, value: &str| ThemeVariable {
        name: name.to_owned(),
        value: value.to_owned(),
        options: Vec::new(),
    };
    let utility = |name: &str, declarations: &[(&str, &str)], body: &str| UtilityDefinition {
        name: name.to_owned(),
        declarations: declarations
            .iter()
            .map(|(property, value)| ((*property).to_owned(), (*value).to_owned()))
            .collect(),
        body: body.to_owned(),
    };
    ThemeModel {
        version: Some(4),
        theme: vec![
            var("--color-brand-50", "oklch(0.97 0.02 259)"),
            var("--color-brand-500", "oklch(0.62 0.19 259)"),
            var("--color-brand-600", "oklch(0.55 0.19 259)"),
            var("--spacing", "0.25rem"),
            var(
                "--font-display",
                "\"Inter\", ui-sans-serif, system-ui, sans-serif",
            ),
            var("--text-display", "3rem"),
            var("--text-display--line-height", "1"),
            var("--breakpoint-3xl", "120rem"),
            var("--radius-card", "1.25rem"),
            var("--shadow-card", "0 1px 2px oklch(0 0 0 / 0.08)"),
        ],
        utilities: vec![
            utility(
                "content-auto",
                &[("content-visibility", "auto")],
                "content-visibility: auto;",
            ),
            utility(
                "tab-*",
                &[("tab-size", "--value(integer)")],
                "tab-size: --value(integer);",
            ),
            utility("marker-*", &[], "&::marker { color: --value(--color-*); }"),
        ],
        variants: vec![CustomVariant {
            name: "dark".to_owned(),
            selector: Some("&:where(.dark, .dark *)".to_owned()),
            body: None,
        }],
        prefix: None,
        important: false,
    }
}

#[test]
fn provenance_is_recorded_and_licenses_are_mit() {
    let corpus = corpus();
    assert!(
        corpus
            .provenance
            .generator
            .contains("prettier-plugin-tailwindcss")
    );
    assert!(!corpus.provenance.tailwindcss.is_empty());
    assert!(corpus.provenance.license.contains("MIT"));
}

#[test]
fn default_v4_engine_matches_prettier_parity() {
    let corpus = corpus();
    let engine = NativeEngine::default_v4();
    let mut failures = Vec::new();
    for case in &corpus.default.cases {
        // The JSON was generated with the plugin default: dedupe known classes.
        let actual = engine.sort_list(&case.input, true);
        if actual != case.expected {
            failures.push(format!(
                "{}: input {:?}\n  expected {:?}\n  actual   {:?}",
                case.name, case.input, case.expected, actual
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "default-v4 parity failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn custom_theme_engine_matches_prettier_parity() {
    let corpus = corpus();
    let engine = NativeEngine::from_theme(&parity_theme(), EngineOptions::default())
        .expect("build native engine from parity theme");
    let mut failures = Vec::new();
    for case in &corpus.custom.cases {
        let actual = engine.sort_list(&case.input, true);
        if actual != case.expected {
            failures.push(format!(
                "{}: input {:?}\n  expected {:?}\n  actual   {:?}",
                case.name, case.input, case.expected, actual
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "custom-theme parity failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn preserve_duplicates_matches_prettier_parity() {
    let corpus = corpus();
    let Some(section) = corpus
        .options
        .iter()
        .find(|section| section.name == "preserve_duplicates")
    else {
        panic!("missing preserve_duplicates parity section");
    };
    assert!(section.options.preserve_duplicates);
    let engine = NativeEngine::default_v4();
    for case in &section.cases {
        let actual = engine.sort_list(&case.input, false);
        assert_eq!(actual, case.expected, "{}", case.name);
    }
}

#[test]
fn native_sorting_is_idempotent_on_every_parity_input() {
    let corpus = corpus();
    let engines = [
        NativeEngine::default_v4(),
        NativeEngine::from_theme(&parity_theme(), EngineOptions::default()).unwrap(),
    ];
    for engine in &engines {
        for case in corpus
            .default
            .cases
            .iter()
            .chain(corpus.custom.cases.iter())
        {
            let once = engine.sort_list(&case.input, true);
            let twice = engine.sort_list(&once, true);
            assert_eq!(once, twice, "{}: {:?}", case.name, case.input);
        }
    }
}

#[test]
fn preserve_whitespace_corpus_matches_the_sorter_facade() {
    let corpus = corpus();
    let Some(section) = corpus
        .options
        .iter()
        .find(|section| section.name == "preserve_whitespace")
    else {
        panic!("missing preserve_whitespace parity section");
    };
    assert!(section.options.preserve_whitespace);
    let sorter = Sorter::native(
        Arc::new(NativeEngine::default_v4()),
        Config {
            preserve_whitespace: true,
            ..Config::default()
        },
    );
    for case in &section.cases {
        let actual = sorter.sort_list(&case.input);
        assert_eq!(actual, case.expected, "{}", case.name);
        assert_eq!(sorter.sort_list(&actual), actual, "{}", case.name);
    }
}
