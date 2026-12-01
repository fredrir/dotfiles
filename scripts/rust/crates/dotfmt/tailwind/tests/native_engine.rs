//! Expanded native-engine conformance for the Tailwind v4 sorter.
//!
//! Expected values were generated at development time with
//! `prettier-plugin-tailwindcss 0.8.1` and Tailwind CSS 4.3.4/4.3.5 using
//! `createSorter().sortClassAttributes` (custom section: the checked-in
//! `tests/fixtures/parity-theme.css`). Runtime tests never invoke Node,
//! never read the filesystem fixture through a process, and do not require a
//! Node installation.
//!
//! Run: `cargo test -p dotfmt-tailwind --test native_engine`

#![forbid(unsafe_code)]

use dotfmt_tailwind::engine::{EngineOptions, NativeEngine};
use dotfmt_tailwind::project::{CustomVariant, ThemeModel, ThemeVariable, UtilityDefinition};

fn var(name: &str, value: &str) -> ThemeVariable {
    ThemeVariable {
        name: name.to_owned(),
        value: value.to_owned(),
        options: Vec::new(),
    }
}

fn utility(name: &str, declarations: &[(&str, &str)], body: &str) -> UtilityDefinition {
    UtilityDefinition {
        name: name.to_owned(),
        declarations: declarations
            .iter()
            .map(|(property, value)| ((*property).to_owned(), (*value).to_owned()))
            .collect(),
        body: body.to_owned(),
    }
}

/// Mirror of `tests/fixtures/parity-theme.css`; keep the two in sync.
fn parity_theme() -> ThemeModel {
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

fn assert_cases(engine: &NativeEngine, cases: &[(&str, &str, &str)]) {
    let mut failures = Vec::new();
    for (name, input, expected) in cases {
        let actual = engine.sort_list(input, true);
        if actual != *expected {
            failures.push(format!(
                "{name}: input {input:?}\n  expected {expected:?}\n  actual   {actual:?}"
            ));
        }
        let twice = engine.sort_list(&actual, true);
        if twice != actual {
            failures.push(format!(
                "{name}: not idempotent\n  once  {actual:?}\n  twice {twice:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} failure(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn default_v4_arbitrary_values_variants_and_modifiers() {
    assert_cases(
        &NativeEngine::default_v4(),
        &[
            (
                "arbitrary-type-disambiguation",
                "text-[14px] text-[#fff] text-[color:var(--x)] text-[length:var(--x)]",
                "text-[14px] text-[length:var(--x)] text-[#fff] text-[color:var(--x)]",
            ),
            (
                "arbitrary-type-hints-css-variables",
                "text-[14px] text-(length:--x) text-[#fff] text-(color:--x)",
                "text-(length:--x) text-[14px] text-(color:--x) text-[#fff]",
            ),
            (
                "arbitrary-type-hints-background",
                "bg-[color:var(--x)] bg-[url:var(--x)] bg-[image:var(--x)] bg-[length:var(--x)]",
                "bg-[color:var(--x)] bg-[image:var(--x)] bg-[url:var(--x)] bg-[length:var(--x)]",
            ),
            (
                "arbitrary-type-hints-border-and-font",
                "border-[color:var(--x)] border-[length:var(--x)] border-[line-width:var(--x)] border-[foo:var(--x)] font-[family-name:var(--x)] font-[number:var(--x)]",
                "border-[length:var(--x)] border-[line-width:var(--x)] border-[color:var(--x)] border-[foo:var(--x)] font-[family-name:var(--x)] font-[number:var(--x)]",
            ),
            (
                "arbitrary-type-hints-unknown-fall-back",
                "rotate-[geometry:var(--x)] rotate-[angle:var(--x)] rotate-[foo:var(--x)]",
                "rotate-[angle:var(--x)] rotate-[foo:var(--x)] rotate-[geometry:var(--x)]",
            ),
            (
                "arbitrary-properties",
                "[mask-type:luminance] [--my-var:10px] [color:red] p-4",
                "[mask-type:luminance] p-4 [color:red] [--my-var:10px]",
            ),
            (
                "arbitrary-variants",
                "[&>svg]:size-4 [@supports(display:grid)]:grid [@media(min-width:600px)]:p-4 p-4",
                "p-4 [&>svg]:size-4 [@media(min-width:600px)]:p-4 [@supports(display:grid)]:grid",
            ),
            (
                "breakpoints",
                "2xl:p-4 xl:p-4 lg:p-4 md:p-4 sm:p-4 p-4",
                "p-4 sm:p-4 md:p-4 lg:p-4 xl:p-4 2xl:p-4",
            ),
            (
                "max-breakpoints",
                "max-sm:p-4 max-md:p-4 max-lg:p-4 max-xl:p-4 max-2xl:p-4",
                "max-2xl:p-4 max-xl:p-4 max-lg:p-4 max-md:p-4 max-sm:p-4",
            ),
            (
                "containers",
                "@lg:p-4 @md:p-4 @sm:p-4 @container p-4",
                "@container p-4 @sm:p-4 @md:p-4 @lg:p-4",
            ),
            (
                "important-negative",
                "!-mt-2 -mt-2! !p-4 p-4! -m-2 m-2",
                "-m-2 m-2 !-mt-2 -mt-2! !p-4 p-4!",
            ),
            (
                "modifiers",
                "p-4/50 w-1/2 bg-red-500/50 -inset-1/2 text-sm/6",
                "p-4/50 -inset-1/2 w-1/2 bg-red-500/50 text-sm/6",
            ),
            (
                "stacked-variants",
                "md:hover:focus:p-4 hover:md:p-4 focus:hover:p-4 md:focus:hover:p-4",
                "focus:hover:p-4 hover:md:p-4 md:focus:hover:p-4 md:hover:focus:p-4",
            ),
            (
                "states",
                "disabled:opacity-50 aria-disabled:opacity-50 data-[state=open]:bg-red-500 open:bg-red-500",
                "open:bg-red-500 disabled:opacity-50 aria-disabled:opacity-50 data-[state=open]:bg-red-500",
            ),
            (
                "arbitrary-values",
                "w-[calc(100%-2rem)] h-[10vh] bg-[url(/a.png)] bg-[linear-gradient(red,blue)] rotate-[17deg] duration-[1s]",
                "h-[10vh] w-[calc(100%-2rem)] rotate-[17deg] bg-[linear-gradient(red,blue)] bg-[url(/a.png)] duration-[1s]",
            ),
            (
                "grid-and-size",
                "grid-cols-[repeat(2,minmax(0,1fr))] col-span-2 row-span-2 size-4 min-h-screen max-w-7xl",
                "col-span-2 row-span-2 size-4 min-h-screen max-w-7xl grid-cols-[repeat(2,minmax(0,1fr))]",
            ),
            (
                "typography",
                "text-balance text-wrap truncate line-clamp-2 font-sans font-[550] tracking-[0.02em] leading-[1.5]",
                "line-clamp-2 truncate font-sans leading-[1.5] font-[550] tracking-[0.02em] text-balance text-wrap",
            ),
            ("dedupe-known", "p-4 m-2 p-4 flex m-2 p-4", "m-2 flex p-4"),
            (
                "dedupe-unknown",
                "zzz custom zzz p-4 p-4 custom",
                "zzz custom zzz custom p-4",
            ),
            ("ellipsis", "custom ... p-4 …", "custom p-4 ... …"),
            (
                "all-known",
                "container mx-auto flex min-h-screen items-center justify-center p-4 text-sm text-gray-500",
                "container mx-auto flex min-h-screen items-center justify-center p-4 text-sm text-gray-500",
            ),
        ],
    );
}

#[test]
fn custom_theme_utilities_and_variants() {
    let engine = NativeEngine::from_theme(&parity_theme(), EngineOptions::default())
        .expect("build project engine");
    assert!(!engine.is_builtin());
    assert_cases(
        &engine,
        &[
            (
                "custom-theme-colors",
                "bg-brand-50 bg-brand-500 text-brand-600 border-brand-600 hover:bg-brand-500",
                "border-brand-600 bg-brand-50 bg-brand-500 text-brand-600 hover:bg-brand-500",
            ),
            (
                "custom-theme-scale",
                "p-4 p-8 gap-2 font-display text-display rounded-card shadow-card",
                "gap-2 rounded-card p-4 p-8 font-display text-display shadow-card",
            ),
            (
                "custom-utilities",
                "tab-4 tab-8 content-auto marker-brand-500 tab-0",
                "tab-0 tab-4 tab-8 marker-brand-500 content-auto",
            ),
            (
                "custom-variant",
                "dark:bg-brand-600 dark:hover:bg-brand-500 hover:bg-brand-500 3xl:p-8",
                "hover:bg-brand-500 3xl:p-8 dark:bg-brand-600 dark:hover:bg-brand-500",
            ),
            (
                "custom-breakpoint",
                "3xl:flex 2xl:flex lg:flex flex",
                "flex lg:flex 2xl:flex 3xl:flex",
            ),
            (
                "custom-mixed",
                "rounded-card bg-brand-500 p-4 font-display tab-4 text-brand-600 content-auto 3xl:flex dark:bg-brand-600",
                "rounded-card bg-brand-500 p-4 font-display tab-4 text-brand-600 content-auto 3xl:flex dark:bg-brand-600",
            ),
        ],
    );
}

/// Official Tailwind compares widened modifier property arrays before the
/// unmodified signature, so `/50` and `/25` shadow variants sort ahead of
/// their base utilities. `text-shadow-sm` etc. cover each shadow family.
#[test]
fn shadow_and_container_modifier_ordering_matches_official() {
    let engine = NativeEngine::default_v4();
    for (input, expected) in [
        ("shadow-sm shadow-sm/50", "shadow-sm/50 shadow-sm"),
        (
            "shadow-sm shadow-sm/50 shadow-lg shadow-lg/50",
            "shadow-lg/50 shadow-sm/50 shadow-lg shadow-sm",
        ),
        (
            "shadow-sm/25 shadow-sm shadow-sm/50 shadow-lg shadow-lg/25 shadow-lg/50",
            "shadow-lg/25 shadow-lg/50 shadow-sm/25 shadow-sm/50 shadow-lg shadow-sm",
        ),
        (
            "text-shadow-sm text-shadow-sm/50 text-shadow-lg text-shadow-lg/50",
            "text-shadow-lg/50 text-shadow-sm/50 text-shadow-lg text-shadow-sm",
        ),
        (
            "drop-shadow-sm drop-shadow-sm/50 drop-shadow-lg drop-shadow-lg/50",
            "drop-shadow-lg/50 drop-shadow-sm/50 drop-shadow-lg drop-shadow-sm",
        ),
        (
            "inset-shadow-sm inset-shadow-sm/50",
            "inset-shadow-sm/50 inset-shadow-sm",
        ),
        (
            "shadow-sm shadow-sm/25 shadow-sm/50",
            "shadow-sm/25 shadow-sm/50 shadow-sm",
        ),
        (
            "text-shadow-sm text-shadow-sm/25 text-shadow-sm/50",
            "text-shadow-sm/25 text-shadow-sm/50 text-shadow-sm",
        ),
        (
            "drop-shadow-sm drop-shadow-sm/25 drop-shadow-sm/50",
            "drop-shadow-sm/25 drop-shadow-sm/50 drop-shadow-sm",
        ),
        (
            "inset-shadow-sm inset-shadow-sm/25 inset-shadow-sm/50",
            "inset-shadow-sm/25 inset-shadow-sm/50 inset-shadow-sm",
        ),
        (
            "@container @container/main @container-normal",
            "@container/main @container @container-normal",
        ),
        (
            "text-sm text-sm/6 text-lg text-lg/7",
            "text-lg text-lg/7 text-sm text-sm/6",
        ),
        (
            "shadow-red-500 shadow-red-500/50",
            "shadow-red-500 shadow-red-500/50",
        ),
    ] {
        assert_eq!(engine.sort_list(input, true), expected, "{input}");
    }
}

fn prefixed_theme() -> ThemeModel {
    ThemeModel {
        prefix: Some("tw".to_owned()),
        ..parity_theme()
    }
}

/// Official Tailwind v4 prefix syntax: the prefix is the first token segment,
/// before variants. Unprefixed classes stay unknown even when their stripped
/// form is a valid utility. Expected orders come from official 4.3.5
/// `getClassOrder` through the dev-only plugin; see
/// `tests/fixtures/tailwind/prefix-oracle-v4.json`.
#[test]
fn prefix_project_matches_official_tailwind() {
    let engine = NativeEngine::from_theme(&prefixed_theme(), EngineOptions::default())
        .expect("prefix engine");
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/prefix-oracle-v4.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let json: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));
    assert!(json["provenance"]["generator"].as_str().is_some());
    assert_eq!(json["provenance"]["tailwindcss"].as_str(), Some("4.3.5"));
    let cases = json["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let input = case["input"].as_str().expect("input");
        let expected = case["expected"].as_str().expect("expected");
        assert_eq!(engine.sort_list(input, true), expected, "{name}: {input}");
    }

    assert!(engine.is_known("tw:flex"));
    assert!(engine.is_known("tw:hover:flex"));
    assert!(engine.is_known("tw:bg-brand-500"));
    assert!(!engine.is_known("flex"));
    assert!(!engine.is_known("hover:tw:flex"));
    assert!(!engine.is_known("-tw:mt-2"));
    assert!(!engine.is_known("!tw:p-4"));
    assert!(!engine.is_known("bg-brand-500"));
}

#[test]
fn prefix_project_canonicalizes_and_preserves_whitespace() {
    let engine = std::sync::Arc::new(
        NativeEngine::from_theme(&prefixed_theme(), EngineOptions::default()).unwrap(),
    );
    let canonical = dotfmt_tailwind::Sorter::native(
        engine.clone(),
        dotfmt_tailwind::Config {
            canonicalize: true,
            ..dotfmt_tailwind::Config::default()
        },
    );
    assert_eq!(
        canonical.sort_list("tw:p-[16px] tw:!flex"),
        "tw:flex! tw:p-4"
    );
    assert_eq!(
        canonical.sort_list("p-[16px] !p-4 tw:p-[16px] tw:!flex"),
        "p-[16px] !p-4 tw:flex! tw:p-4",
        "unprefixed tokens stay byte-for-byte unchanged"
    );

    let preserve = dotfmt_tailwind::Sorter::native(
        engine,
        dotfmt_tailwind::Config {
            preserve_whitespace: true,
            ..dotfmt_tailwind::Config::default()
        },
    );
    assert_eq!(
        preserve.sort_list("tw:p-4\tcustom  tw:flex"),
        "custom\ttw:flex  tw:p-4"
    );
}

#[test]
fn engine_options_prefix_and_important_are_accepted() {
    let engine = NativeEngine::from_theme(
        &parity_theme(),
        EngineOptions {
            prefix: Some("tw".to_owned()),
            important: true,
            version: None,
        },
    )
    .expect("project engine with options");
    assert_eq!(engine.options().prefix.as_deref(), Some("tw"));
    assert!(engine.options().important);
    assert_eq!(
        engine.sort_list("tw:p-4 tw:flex tw:m-2", true),
        "tw:m-2 tw:flex tw:p-4"
    );
    assert!(engine.is_known("tw:flex"));
    assert!(!engine.is_known("flex"));
    assert!(!engine.is_builtin());
}

/// Every documented official-4.3.5 gap in
/// `tests/fixtures/tailwind/parity_v4_3_5.json` must stay fixed. The fixture
/// names the fixed set `fixed_gaps`; `known_gaps` is accepted as a fallback
/// for older copies of the generated file.
#[test]
fn documented_official_gaps_are_fixed() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/parity_v4_3_5.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let json: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));
    let engine = NativeEngine::default_v4();
    let gaps = json
        .get("fixed_gaps")
        .or_else(|| json.get("known_gaps"))
        .and_then(serde_json::Value::as_array)
        .expect("fixed_gaps (or known_gaps fallback)");
    assert!(!gaps.is_empty(), "the gap corpus must not be empty");
    let mut failures = Vec::new();
    for gap in gaps {
        let name = gap["name"].as_str().expect("name");
        let input = gap["input"].as_str().expect("input");
        let expected = gap["expected"].as_str().expect("expected");
        let actual = engine.sort_list(input, true);
        if actual != expected {
            failures.push(format!(
                "{name}: {input:?}\n  expected {expected:?}\n  actual   {actual:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} fixed gap(s) regressed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn malformed_double_important_stays_one_unknown_token() {
    let builtin = NativeEngine::default_v4();
    assert_eq!(
        builtin.sort_list("p-4 flex!! m-2", true),
        "flex!! m-2 p-4",
        "the malformed token must not split into `! flex!`"
    );
    let prefixed = NativeEngine::from_theme(&prefixed_theme(), EngineOptions::default()).unwrap();
    assert_eq!(
        prefixed.sort_list("tw:p-4 tw:flex!! tw:m-2", true),
        "tw:flex!! tw:m-2 tw:p-4"
    );
}
