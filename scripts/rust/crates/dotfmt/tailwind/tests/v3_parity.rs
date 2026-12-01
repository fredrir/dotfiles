//! Native Tailwind **v3** parity.
//!
//! Expected orders come from official `tailwindcss@3.4.17`
//! (`createContext(resolveConfig({content: []}))` + `getClassOrder`/
//! `getClassList`, ordered with prettier-plugin-tailwindcss semantics) and are
//! checked in as `tests/fixtures/tailwind/parity_v3_4_17.json`. The normal test
//! run reads the checked-in JSON only: no Node, no npm, no network.
//!
//! Run: `cargo test -p dotfmt-tailwind --test v3_parity`
//!
//! Regenerate the fixture (dev only, never in CI):
//! `DOTFMT_TAILWIND_V3_MODULE=./node_modules node \
//!  tests/fixtures/tailwind/generate_parity_v3.mjs > \
//!  tests/fixtures/tailwind/parity_v3_4_17.json`
//!
//! Opt-in live parity against a local install:
//! `DOTFMT_NODE_ORACLE=1 DOTFMT_TAILWIND_V3_MODULE=/path/to/node_modules \
//!  cargo test -p dotfmt-tailwind --test v3_parity`

#![forbid(unsafe_code)]

use std::path::PathBuf;

use dotfmt_tailwind::engine::{EngineOptions, EngineOrigin, NativeEngine, PrefixStyle};
use dotfmt_tailwind::project::ThemeModel;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Fixture {
    provenance: Provenance,
    class_count: usize,
    /// The full built-in v3 class list, in official order.
    classes: Vec<String>,
    cases: Vec<Case>,
    variants: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Provenance {
    generator: String,
    tailwindcss: String,
    script: String,
    command: String,
    date: String,
    license: String,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    input: String,
    expected: String,
}

fn fixture() -> Fixture {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/parity_v3_4_17.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn assert_cases(label: &str, engine: &NativeEngine, cases: &[Case]) -> usize {
    let mut failures = Vec::new();
    for case in cases {
        let actual = engine.sort_list(&case.input, true);
        if actual != case.expected {
            failures.push(format!(
                "{} ({}):\n  input    {:?}\n  expected {:?}\n  actual   {:?}",
                case.name, label, case.input, case.expected, actual
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} v3 parity failures ({}):\n{}",
        label,
        failures.len(),
        failures.join("\n")
    );
    cases.len()
}

#[test]
fn fixture_provenance_is_official_tailwind_3_4_17() {
    let fixture = fixture();
    assert_eq!(fixture.provenance.tailwindcss, "3.4.17");
    assert!(fixture.provenance.generator.contains("getClassOrder"));
    assert!(
        fixture
            .provenance
            .script
            .ends_with("generate_parity_v3.mjs")
    );
    assert!(
        fixture
            .provenance
            .command
            .contains("generate_parity_v3.mjs")
    );
    assert!(!fixture.provenance.date.is_empty());
    assert!(fixture.provenance.license.contains("MIT"));
    assert_eq!(fixture.class_count, 11_344);
    assert_eq!(fixture.classes.len(), fixture.class_count);
    assert_eq!(fixture.variants.len(), 165);
    assert_eq!(fixture.variants[0], "*");
    assert_eq!(fixture.variants[164], "print");
}

/// The whole built-in class list, shuffled, must come back in official order.
#[test]
fn v3_engine_sorts_the_full_default_class_list_exactly() {
    let fixture = fixture();
    let engine = NativeEngine::v3();
    assert_eq!(engine.options().version, Some(3));

    // Every built-in class is known, and none of them is unknown.
    let mut unknown: Vec<&str> = fixture
        .classes
        .iter()
        .map(String::as_str)
        .filter(|class| !engine.is_known(class))
        .collect();
    unknown.truncate(20);
    assert!(
        unknown.is_empty(),
        "unknown built-in v3 classes: {unknown:?}"
    );

    // Shuffle deterministically: reverse, then rotate by a stride.
    let mut shuffled: Vec<&str> = fixture.classes.iter().rev().map(String::as_str).collect();
    shuffled.rotate_left(1_337);
    let sorted = engine.sort_list(&shuffled.join(" "), true);
    let expected = fixture.classes.join(" ");
    if sorted != expected {
        let actual: Vec<&str> = sorted.split(' ').collect();
        let expected: Vec<&str> = expected.split(' ').collect();
        let first = actual
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        let low = first.saturating_sub(3);
        panic!(
            "v3 class order differs at position {first} of {}\n  expected {:?}\n  actual   {:?}",
            expected.len(),
            &expected[low..(first + 4).min(expected.len())],
            &actual[low..(first + 4).min(actual.len())],
        );
    }
}

#[test]
fn v3_engine_matches_every_targeted_case() {
    let fixture = fixture();
    let engine = NativeEngine::v3();
    let count = assert_cases("builtin-v3", &engine, &fixture.cases);
    assert!(count >= 200, "targeted case count regressed: {count}");
}

#[test]
fn v3_orders_differ_from_v4_for_the_measured_families() {
    let v3 = NativeEngine::v3();
    let v4 = NativeEngine::default_v4();
    // Same input, different order: the table is really v3's, not a re-labelled
    // v4 one.
    for (input, expected_v3) in [
        ("p-2 p-10", "p-10 p-2"),
        ("inset-2 inset-10", "inset-10 inset-2"),
        (
            "hidden grid flex inline-block block",
            "block inline-block flex grid hidden",
        ),
        (
            "sticky relative absolute fixed static",
            "static fixed absolute relative sticky",
        ),
        (
            "items-center items-end items-start",
            "items-start items-end items-center",
        ),
        (
            "text-right text-center text-left",
            "text-left text-center text-right",
        ),
        (
            "flex-col-reverse flex-col flex-row-reverse flex-row",
            "flex-row flex-row-reverse flex-col flex-col-reverse",
        ),
        ("collapse invisible visible", "visible invisible collapse"),
    ] {
        assert_eq!(v3.sort_list(input, true), expected_v3, "v3: {input}");
        assert_ne!(
            v3.sort_list(input, true),
            v4.sort_list(input, true),
            "v3 and v4 must disagree on {input}"
        );
    }
}

#[test]
fn families_that_agree_between_v3_and_v4_still_agree() {
    let v3 = NativeEngine::v3();
    let v4 = NativeEngine::default_v4();
    for input in [
        "p-4 m-2",
        "border border-red-500",
        "bg-blue-500 bg-red-500",
        "text-red-500 text-blue-500",
        "shadow-lg shadow-sm",
        "ring-2 ring-red-500",
        "ring-offset-2 ring-offset-red-500",
        "divide-red-500 divide-blue-500",
        "space-x-2 space-x-4",
        "grow-0 grow",
        "container",
    ] {
        assert_eq!(
            v3.sort_list(input, true),
            v4.sort_list(input, true),
            "v3 and v4 must agree on {input}"
        );
    }
}

#[test]
fn v3_recognizes_its_own_plugins() {
    let engine = NativeEngine::v3();
    let v4 = NativeEngine::default_v4();
    for class in [
        "bg-opacity-50",
        "text-opacity-75",
        "placeholder-opacity-50",
        "border-opacity-50",
        "ring-opacity-50",
        "divide-opacity-50",
        "order-first",
        "order-last",
        "order-none",
        "blur-0",
        "backdrop-blur-0",
    ] {
        assert!(engine.is_known(class), "v3 must know {class}");
    }
    for class in [
        "bg-opacity-50",
        "text-opacity-75",
        "placeholder-opacity-50",
        "border-opacity-50",
        "ring-opacity-50",
        "divide-opacity-50",
    ] {
        assert!(!v4.is_known(class), "v4 must not know {class}");
    }
    assert_eq!(
        engine.sort_list("opacity-50 bg-opacity-50 text-opacity-75", true),
        "bg-opacity-50 text-opacity-75 opacity-50"
    );
}

#[test]
fn v3_keeps_arbitrary_values_working() {
    let engine = NativeEngine::v3();
    for (input, expected) in [
        ("w-[10px] w-4 p-[3px] p-2", "w-4 w-[10px] p-2 p-[3px]"),
        ("bg-white bg-[#fff]", "bg-[#fff] bg-white"),
        ("border-[3px] border-2", "border-2 border-[3px]"),
        ("text-red-500 text-[14px]", "text-[14px] text-red-500"),
        ("w-full w-[50%] w-1/2", "w-1/2 w-[50%] w-full"),
    ] {
        assert_eq!(engine.sort_list(input, true), expected, "{input}");
    }
}

#[test]
fn v3_prefix_is_string_concatenation() {
    let engine = NativeEngine::from_theme(
        &ThemeModel::default(),
        EngineOptions {
            prefix: Some("tw-".to_owned()),
            important: false,
            version: Some(3),
        },
    )
    .expect("v3 prefixed engine");
    assert_eq!(
        engine.design().prefix_style(),
        Some((PrefixStyle::Concatenated, "tw-"))
    );
    assert_eq!(
        engine.sort_list("tw-m-2 tw-p-4 tw-flex", true),
        "tw-m-2 tw-flex tw-p-4"
    );
    // v3 puts the prefix after the variant and after the negative sign.
    assert_eq!(
        engine.sort_list("hover:tw-flex tw-flex -tw-mt-4 tw-mt-2", true),
        "-tw-mt-4 tw-mt-2 tw-flex hover:tw-flex"
    );
    assert!(engine.is_known("tw-bg-red-500/50"));
    assert!(engine.is_known("!tw-p-4"));
    assert!(!engine.is_known("tw:p-4"));
    assert!(!engine.is_known("mt-2"));
}

/// The v3 table is opt-in: nothing else in the engine can reach it.
#[test]
fn v3_table_only_loads_for_version_3() {
    let v3 = NativeEngine::v3();
    assert_eq!(v3.design().version(), Some(3));
    assert_eq!(v3.origin(), EngineOrigin::ProjectPartial);
    assert!(!v3.is_builtin());

    let v4 = NativeEngine::default_v4();
    assert_eq!(v4.design().version(), None);
    assert_eq!(v4.origin(), EngineOrigin::Builtin);
    assert!(v4.is_builtin());

    // v4 keeps its own (different) answer for the v3-only plugins.
    assert!(!v4.is_known("bg-opacity-50"));
    assert_eq!(v4.sort_list("p-2 p-10", true), "p-2 p-10");

    // A project theme without a version stays v4.
    let project = NativeEngine::from_theme(&ThemeModel::default(), EngineOptions::default())
        .expect("project theme");
    assert_eq!(project.design().version(), None);
    assert_eq!(project.sort_list("p-2 p-10", true), "p-2 p-10");

    // `version = Some(4)` on a v3-detected theme wins.
    let forced_v4 = NativeEngine::from_theme(
        &ThemeModel {
            version: Some(3),
            ..ThemeModel::default()
        },
        EngineOptions {
            version: Some(4),
            ..EngineOptions::default()
        },
    )
    .expect("forced v4");
    assert_eq!(forced_v4.design().version(), None);
    assert_eq!(forced_v4.sort_list("p-2 p-10", true), "p-2 p-10");
}

#[test]
fn v3_unknowns_hoist_and_duplicates_are_removed() {
    let engine = NativeEngine::v3();
    assert_eq!(engine.sort_list("custom p-4 flex", true), "custom flex p-4");
    let outcome = engine.sort_candidates("custom p-4 flex", true);
    assert!(outcome.had_unknown);
    let known = engine.sort_candidates("p-4 m-2 flex", true);
    assert!(!known.had_unknown);
    // Known duplicates collapse, unknown ones do not.
    assert_eq!(
        engine.sort_list("p-4 p-4 custom custom", true),
        "custom custom p-4"
    );
    assert_eq!(
        engine.sort_list("p-4 p-4 custom custom", false),
        "custom custom p-4 p-4"
    );
    // v4-only spellings stay unknown in v3 mode.
    assert!(!engine.is_known("p-4!"));
    assert!(!engine.is_known("-p-1"));
}

#[test]
fn v3_sorting_is_idempotent() {
    let fixture = fixture();
    let engine = NativeEngine::v3();
    for case in &fixture.cases {
        let once = engine.sort_list(&case.input, true);
        let twice = engine.sort_list(&once, true);
        assert_eq!(once, twice, "{}", case.name);
    }
}

/// Optional live check against a local official `tailwindcss@3`. Skipped unless
/// `DOTFMT_NODE_ORACLE=1`; the checked-in fixture is the normal oracle.
#[test]
fn live_v3_oracle_matches_the_fixture() {
    if std::env::var("DOTFMT_NODE_ORACLE").as_deref() != Ok("1") {
        return;
    }
    let Ok(module) = std::env::var("DOTFMT_TAILWIND_V3_MODULE") else {
        eprintln!(
            "skipping live v3 oracle: DOTFMT_NODE_ORACLE=1 requires DOTFMT_TAILWIND_V3_MODULE"
        );
        return;
    };
    let fixture = fixture();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/generate_parity_v3.mjs");
    let output =
        std::process::Command::new(std::env::var("NODE").unwrap_or_else(|_| "node".into()))
            .arg(&script)
            .env("DOTFMT_TAILWIND_V3_MODULE", &module)
            .output()
            .expect("run the v3 fixture generator");
    assert!(
        output.status.success(),
        "generator failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let live: Fixture = serde_json::from_slice(&output.stdout).expect("parse live fixture");
    assert_eq!(live.class_count, fixture.class_count);
    assert_eq!(live.classes, fixture.classes);
    assert_eq!(live.cases.len(), fixture.cases.len());
    for (live, recorded) in live.cases.iter().zip(&fixture.cases) {
        assert_eq!(live.expected, recorded.expected, "{}", live.name);
    }
}
