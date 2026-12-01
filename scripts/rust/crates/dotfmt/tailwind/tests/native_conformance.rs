//! Independent native Tailwind sorter conformance.
//!
//! Expected orders come from the official Tailwind CSS 4 design system
//! (`__unstable__loadDesignSystem`/`getClassOrder`) and are checked in as
//! `tests/fixtures/tailwind/order-oracle-v4.json` with generator provenance.
//! The normal test run never invokes Node, npm, or the network.
//!
//! Run: `cargo test -p dotfmt-tailwind --test native_conformance`
//!
//! Dev-only live parity (requires Node and a local tailwindcss install):
//! `DOTFMT_NODE_ORACLE=1 DOTFMT_TAILWIND_MODULE=/path/to/node_modules/tailwindcss \
//!  cargo test -p dotfmt-tailwind --test native_conformance`

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dotfmt_tailwind::engine::{EngineOptions, NativeEngine};
use dotfmt_tailwind::project::{CustomVariant, ThemeModel, ThemeVariable, UtilityDefinition};
use dotfmt_tailwind::{Config, OrderSource, Sorter};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Corpus {
    provenance: Provenance,
    default_cases: Vec<Case>,
    custom_cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Provenance {
    generator: String,
    tailwindcss: String,
    license: String,
    custom_stylesheet: String,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    input: String,
    expected: String,
}

fn corpus() -> Corpus {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/order-oracle-v4.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

/// Hand-written mirror of `provenance.custom_stylesheet`; keeping the model
/// literal makes the sorter test independent of the stylesheet parser.
fn custom_theme() -> ThemeModel {
    ThemeModel {
        version: Some(4),
        theme: vec![
            ThemeVariable {
                name: "--color-brand-500".to_owned(),
                value: "oklch(0.62 0.19 259)".to_owned(),
                options: Vec::new(),
            },
            ThemeVariable {
                name: "--font-display".to_owned(),
                value: "\"Inter\", sans-serif".to_owned(),
                options: Vec::new(),
            },
            ThemeVariable {
                name: "--radius-card".to_owned(),
                value: "1.25rem".to_owned(),
                options: Vec::new(),
            },
        ],
        utilities: vec![
            UtilityDefinition {
                name: "content-auto".to_owned(),
                declarations: vec![("content-visibility".to_owned(), "auto".to_owned())],
                body: "content-visibility: auto;".to_owned(),
            },
            UtilityDefinition {
                name: "tab-*".to_owned(),
                declarations: vec![("tab-size".to_owned(), "--value(integer)".to_owned())],
                body: "tab-size: --value(integer);".to_owned(),
            },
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

fn custom_engine() -> NativeEngine {
    NativeEngine::from_theme(&custom_theme(), EngineOptions::default())
        .expect("custom theme must build a native engine")
}

fn assert_cases(label: &str, sort: impl Fn(&str) -> String, cases: &[Case]) {
    let mut failures = Vec::new();
    for case in cases {
        let actual = sort(&case.input);
        if actual != case.expected {
            failures.push(format!(
                "{} ({}):\n  input    {:?}\n  expected {:?}\n  actual   {:?}",
                case.name, label, case.input, case.expected, actual
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} oracle failures ({}):\n{}",
        label,
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn oracle_provenance_names_the_official_tailwind_generator() {
    let corpus = corpus();
    assert!(
        corpus.provenance.generator.contains("getClassOrder"),
        "{:?}",
        corpus.provenance.generator
    );
    assert_eq!(corpus.provenance.tailwindcss, "4.3.5");
    assert!(corpus.provenance.license.contains("MIT"));
    assert!(
        corpus
            .provenance
            .custom_stylesheet
            .contains("@utility content-auto")
    );
}

#[test]
fn default_v4_order_matches_the_official_tailwind_oracle() {
    let corpus = corpus();
    let engine = NativeEngine::default_v4();
    assert_cases(
        "default-v4",
        |input| engine.sort_list(input, true),
        &corpus.default_cases,
    );
}

#[test]
fn custom_theme_utility_and_variant_order_matches_the_official_oracle() {
    let corpus = corpus();
    let engine = custom_engine();
    assert_cases(
        "custom-theme",
        |input| engine.sort_list(input, true),
        &corpus.custom_cases,
    );
}

#[derive(Debug, Deserialize)]
struct PrefixCorpus {
    provenance: PrefixProvenance,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct PrefixProvenance {
    generator: String,
    tailwindcss: String,
    license: String,
    stylesheet: String,
}

fn prefix_corpus() -> PrefixCorpus {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/prefix-oracle-v4.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

fn prefix_theme() -> ThemeModel {
    let mut theme = custom_theme();
    theme.prefix = Some("tw".to_owned());
    theme.theme = vec![
        ThemeVariable {
            name: "--color-brand-500".to_owned(),
            value: "oklch(0.62 0.19 259)".to_owned(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--color-brand-600".to_owned(),
            value: "oklch(0.55 0.19 259)".to_owned(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--spacing".to_owned(),
            value: "0.25rem".to_owned(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--font-display".to_owned(),
            value: "\"Inter\", sans-serif".to_owned(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--radius-card".to_owned(),
            value: "1.25rem".to_owned(),
            options: Vec::new(),
        },
        ThemeVariable {
            name: "--breakpoint-3xl".to_owned(),
            value: "120rem".to_owned(),
            options: Vec::new(),
        },
    ];
    theme
}

fn prefix_engine() -> NativeEngine {
    let theme = prefix_theme();
    NativeEngine::from_theme(
        &theme,
        EngineOptions {
            prefix: theme.prefix.clone(),
            important: false,
            version: theme.version,
        },
    )
    .expect("prefixed custom theme must build a native engine")
}

#[test]
fn prefix_project_matches_the_official_tailwind_oracle() {
    let corpus = prefix_corpus();
    assert!(
        corpus.provenance.generator.contains("getClassOrder"),
        "{}",
        corpus.provenance.generator
    );
    assert_eq!(corpus.provenance.tailwindcss, "4.3.5");
    assert!(corpus.provenance.license.contains("MIT"));
    assert!(
        corpus
            .provenance
            .stylesheet
            .contains("@import \"tailwindcss\" prefix(tw)"),
        "{}",
        corpus.provenance.stylesheet
    );
    let engine = prefix_engine();
    assert_cases(
        "prefix-tw",
        |input| engine.sort_list(input, true),
        &corpus.cases,
    );
}

#[test]
fn known_classes_dedupe_but_unknown_duplicates_and_order_are_preserved() {
    let engine = NativeEngine::default_v4();
    assert_eq!(
        engine.sort_list("custom p-4 custom p-4 zzz p-4", true),
        "custom custom zzz p-4"
    );
    assert_eq!(
        engine.sort_list("custom p-4 custom p-4 zzz p-4", false),
        "custom custom zzz p-4 p-4 p-4"
    );
    assert_eq!(
        engine.sort_list("custom-a custom-b custom-a", true),
        "custom-a custom-b custom-a"
    );
}

#[test]
fn spread_markers_stay_last_and_sorting_is_idempotent() {
    let engine = NativeEngine::default_v4();
    for (input, expected) in [
        ("... p-4 m-2", "m-2 p-4 ..."),
        ("… p-4 m-2 ...", "m-2 p-4 … ..."),
        ("p-4 flex ... custom", "custom flex p-4 ..."),
        ("...", "..."),
    ] {
        let actual = engine.sort_list(input, true);
        assert_eq!(actual, expected, "{input}");
        assert_eq!(engine.sort_list(&actual, true), actual, "not idempotent");
    }
}

/// ARCH.md: `OrderSource::Auto` without a project design system must not hoist
/// unknown/project classes; `OrderSource::Rust` opts into Tailwind's official
/// unknown-first behavior.
#[test]
fn conservative_fallback_keeps_unknown_classes_in_place_under_auto() {
    let engine = Arc::new(NativeEngine::default_v4());
    let auto = Sorter::native(
        engine.clone(),
        Config {
            order: OrderSource::Auto,
            ..Config::default()
        },
    );
    let rust = Sorter::native(
        engine,
        Config {
            order: OrderSource::Rust,
            ..Config::default()
        },
    );

    let input = "z-project p-4 custom flex";
    assert_eq!(
        auto.sort_list(input),
        input,
        "Auto without project order must return the list unchanged"
    );
    assert_eq!(
        rust.sort_list(input),
        "z-project custom flex p-4",
        "Rust order keeps the official unknown-first behavior"
    );
    // A fully known list still sorts under Auto.
    assert_eq!(auto.sort_list("p-4 flex m-2"), "m-2 flex p-4");
}

#[test]
fn canonicalization_is_opt_in_and_a_subset_without_losing_unknowns() {
    let engine = Arc::new(NativeEngine::default_v4());
    let plain = Sorter::native(
        engine.clone(),
        Config {
            order: OrderSource::Rust,
            ..Config::default()
        },
    );
    let canonical = Sorter::native(
        engine,
        Config {
            order: OrderSource::Rust,
            canonicalize: true,
            ..Config::default()
        },
    );

    let input = "!p-4 p-[16px] bg-[#ffffff] custom-keep";
    let unchanged = plain.sort_list(input);
    assert!(
        unchanged.contains("bg-[#ffffff]") && unchanged.contains("!p-4"),
        "canonicalize=false must not rewrite values: {unchanged:?}"
    );
    assert_eq!(
        canonical.sort_list(input),
        "custom-keep bg-[#fff] p-4 p-4!",
        "canonicalize should rewrite the safe subset, keep unknown text, dedupe p-4 and sort"
    );
    assert_eq!(
        canonical.sort_list(&canonical.sort_list(input)),
        canonical.sort_list(input),
        "canonicalize+sort must be idempotent"
    );
}

/// The pure-Rust runtime must not spawn Node or any other process. `bridge.rs`
/// is the legacy implementation that may remain in the tree until it is
/// removed; the native path and its callers are checked here.
#[test]
fn native_runtime_sources_contain_no_process_spawning() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(&root).expect("tailwind src") {
        let path = entry.expect("dir entry").path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            let name = path.file_name().and_then(|name| name.to_str());
            if name != Some("bridge.rs") {
                sources.push(path);
            }
        }
    }
    for subdirectory in ["engine", "project", "canonicalize"] {
        for entry in std::fs::read_dir(root.join(subdirectory)).expect("native subdirectory") {
            let path = entry.expect("dir entry").path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                sources.push(path);
            }
        }
    }
    assert!(
        !sources.is_empty(),
        "no native sources found under {}",
        root.display()
    );

    let mut offenders = Vec::new();
    for path in sources {
        let text = std::fs::read_to_string(&path).expect("read source");
        for needle in [
            "std::process::Command",
            "process::Command::new",
            "Command::new(\"node\"",
        ] {
            if text.contains(needle) {
                offenders.push(format!("{} contains {needle}", path.display()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "native Tailwind runtime must not spawn processes:\n{}",
        offenders.join("\n")
    );
}

/// Development-only live comparison against the official Tailwind engine.
/// Skips silently unless `DOTFMT_NODE_ORACLE=1`; no Node is required by the
/// normal test suite. The module path is explicit so tests never reach into a
/// user's home directory or install packages from the network.
#[test]
fn optional_live_node_oracle_parity() {
    if std::env::var("DOTFMT_NODE_ORACLE").as_deref() != Ok("1") {
        return;
    }
    let module = match std::env::var_os("DOTFMT_TAILWIND_MODULE") {
        Some(module) => PathBuf::from(module),
        None => {
            eprintln!("skipping live oracle: DOTFMT_NODE_ORACLE=1 requires DOTFMT_TAILWIND_MODULE");
            return;
        }
    };
    let Some(node) = find_node() else {
        eprintln!("skipping live oracle: node is not installed");
        return;
    };
    let package = module.join("package.json");
    let package: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&package)
            .unwrap_or_else(|error| panic!("read {}: {error}", package.display())),
    )
    .expect("tailwindcss package.json");
    let version = package["version"]
        .as_str()
        .expect("tailwindcss version")
        .trim_start_matches('^');
    let corpus = corpus();
    if version != corpus.provenance.tailwindcss {
        eprintln!(
            "skipping live oracle: local tailwindcss {version} != oracle {}",
            corpus.provenance.tailwindcss
        );
        return;
    }

    let script = live_oracle_script(&corpus);
    let output = std::process::Command::new(node)
        .arg("-e")
        .arg(&script)
        .env("DOTFMT_TAILWIND_MODULE", &module)
        .output()
        .expect("run node oracle");
    assert!(
        output.status.success(),
        "node oracle failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let live: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("parse node oracle output");
    let engine = NativeEngine::default_v4();
    let custom = custom_engine();
    let mut failures = Vec::new();
    for case in &corpus.default_cases {
        let expected = live["default"][&case.name].as_str().unwrap_or_default();
        let actual = engine.sort_list(&case.input, true);
        if actual != expected {
            failures.push(format!(
                "{}: expected {expected:?} actual {actual:?}",
                case.name
            ));
        }
    }
    for case in &corpus.custom_cases {
        let expected = live["custom"][&case.name].as_str().unwrap_or_default();
        let actual = custom.sort_list(&case.input, true);
        if actual != expected {
            failures.push(format!(
                "{}: expected {expected:?} actual {actual:?}",
                case.name
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "live Tailwind {version} parity failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn live_oracle_script(corpus: &Corpus) -> String {
    let default_inputs: Vec<&str> = corpus
        .default_cases
        .iter()
        .map(|case| case.input.as_str())
        .collect();
    let custom_inputs: Vec<&str> = corpus
        .custom_cases
        .iter()
        .map(|case| case.input.as_str())
        .collect();
    let default_names: Vec<&str> = corpus
        .default_cases
        .iter()
        .map(|case| case.name.as_str())
        .collect();
    let custom_names: Vec<&str> = corpus
        .custom_cases
        .iter()
        .map(|case| case.name.as_str())
        .collect();
    format!(
        r#"
const path = require('node:path');
const fs = require('node:fs/promises');
const modulePath = process.env.DOTFMT_TAILWIND_MODULE;
const tw = require(path.join(modulePath, 'dist/lib.js'));
const root = path.dirname(modulePath);
const loadStylesheet = async (id, base) => {{
  let file;
  if (id === 'tailwindcss') file = require.resolve('tailwindcss/index.css', {{ paths: [root] }});
  else if (id.startsWith('tailwindcss/')) file = require.resolve('tailwindcss/' + id.slice('tailwindcss/'.length), {{ paths: [root] }});
  else file = path.resolve(base, id);
  return {{ path: file, base: path.dirname(file), content: await fs.readFile(file, 'utf8') }};
}};
function sort(design, input) {{
  const entries = design.getClassOrder(input.trim().split(/\s+/));
  const ordered = entries.map(([name, order], index) => ({{ name, order, index }}))
    .filter((e) => e.name !== '...' && e.name !== '…')
    .sort((a, b) => {{
      if (a.order === null && b.order === null) return a.index - b.index;
      if (a.order === null) return -1;
      if (b.order === null) return 1;
      if (a.order < b.order) return -1;
      if (a.order > b.order) return 1;
      return a.index - b.index;
    }});
  const out = []; const seen = new Set();
  for (const e of ordered) {{
    if (e.order !== null) {{ if (seen.has(e.name)) continue; seen.add(e.name); }}
    out.push(e.name);
  }}
  for (const [name] of entries) if (name === '...' || name === '…') out.push(name);
  return out.join(' ');
}}
(async () => {{
  const defaultDesign = await tw.__unstable__loadDesignSystem('@import "tailwindcss";', {{ base: root, loadStylesheet }});
  const customDesign = await tw.__unstable__loadDesignSystem({custom_css}, {{ base: root, loadStylesheet }});
  const defaultOut = {{}};
  for (const [name, input] of {default_pairs}) defaultOut[name] = sort(defaultDesign, input);
  const customOut = {{}};
  for (const [name, input] of {custom_pairs}) customOut[name] = sort(customDesign, input);
  process.stdout.write(JSON.stringify({{ default: defaultOut, custom: customOut }}));
}})().catch((error) => {{ console.error(error); process.exit(1); }});
"#,
        custom_css = serde_json::to_string(&corpus.provenance.custom_stylesheet).expect("CSS JSON"),
        default_pairs = serde_json::to_string(
            &default_names
                .iter()
                .copied()
                .zip(default_inputs.iter().copied())
                .collect::<Vec<_>>()
        )
        .expect("default pairs"),
        custom_pairs = serde_json::to_string(
            &custom_names
                .iter()
                .copied()
                .zip(custom_inputs.iter().copied())
                .collect::<Vec<_>>()
        )
        .expect("custom pairs"),
    )
}

fn find_node() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join("node");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn discovery_prefers_a_root_globals_entry_and_parses_custom_theme() {
    let project = tempfile::tempdir().expect("project");
    let root = project.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","devDependencies":{"tailwindcss":"^4.0.0"}}"#,
    )
    .expect("package.json");
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(root.join("src/a.tsx"), "export const A = 1;\n").expect("source");
    let globals = root.join("globals.css");
    std::fs::write(
        &globals,
        "@import \"tailwindcss\";\n@theme { --color-brand-500: red; }\n",
    )
    .expect("globals.css");

    let source = root.join("src/a.tsx");
    let theme = dotfmt_tailwind::project::discover(root, Some(&source), &Config::default())
        .expect("discovery")
        .expect("project theme");
    let expected = globals.canonicalize().expect("canonical globals");
    assert_eq!(theme.stylesheet.as_deref(), Some(expected.as_path()));
    assert_eq!(theme.model.version, Some(4));
    assert!(
        theme
            .model
            .theme
            .iter()
            .any(|variable| variable.name == "--color-brand-500")
    );
}

#[test]
fn discovery_resolves_a_monorepo_package_stylesheet() {
    let project = tempfile::tempdir().expect("monorepo");
    let root = project.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"workspace","private":true,"workspaces":["packages/*"]}"#,
    )
    .expect("root package.json");
    std::fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages:\n  - packages/*\n",
    )
    .expect("workspace file");
    let app = root.join("packages/app");
    std::fs::create_dir_all(app.join("src")).expect("app src");
    std::fs::write(
        app.join("package.json"),
        r#"{"name":"app","devDependencies":{"tailwindcss":"^4.0.0"}}"#,
    )
    .expect("app package.json");
    std::fs::write(app.join("src/a.tsx"), "export const A = 1;\n").expect("source");
    let globals = app.join("globals.css");
    std::fs::write(&globals, "@import \"tailwindcss\";\n").expect("app globals.css");

    let source = app.join("src/a.tsx");
    let theme = dotfmt_tailwind::project::discover(root, Some(&source), &Config::default())
        .expect("discovery")
        .expect("project theme");
    let expected = globals.canonicalize().expect("canonical globals");
    assert_eq!(theme.stylesheet.as_deref(), Some(expected.as_path()));
    assert_eq!(theme.model.version, Some(4));
}

#[test]
fn discovery_warns_for_ambiguous_entries_but_is_deterministic() {
    let project = tempfile::tempdir().expect("ambiguous project");
    let root = project.path();
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"fixture","devDependencies":{"tailwindcss":"^4.0.0"}}"#,
    )
    .expect("package.json");
    std::fs::create_dir_all(root.join("src")).expect("src");
    std::fs::write(root.join("src/a.tsx"), "export const A = 1;\n").expect("source");
    std::fs::write(root.join("globals.css"), "@import \"tailwindcss\";\n").expect("globals.css");
    std::fs::write(root.join("app.css"), "@import \"tailwindcss\";\n").expect("app.css");

    let source = root.join("src/a.tsx");
    let first = dotfmt_tailwind::project::discover(root, Some(&source), &Config::default())
        .expect("first discovery")
        .expect("project theme");
    let second = dotfmt_tailwind::project::discover(root, Some(&source), &Config::default())
        .expect("second discovery")
        .expect("project theme");
    assert_eq!(
        first.stylesheet, second.stylesheet,
        "non-deterministic entry"
    );
    assert!(
        first
            .warnings
            .iter()
            .any(|warning| warning.contains("multiple Tailwind stylesheet")),
        "ambiguity must be reported: {:?}",
        first.warnings
    );
}

#[derive(Debug, Deserialize)]
struct BroadCorpus {
    provenance: BroadProvenance,
    coverage: serde_json::Value,
    default_cases: Vec<Case>,
    #[serde(default)]
    known_gaps: Vec<serde_json::Value>,
    #[serde(default)]
    fixed_gaps: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct BroadProvenance {
    generator: String,
    tailwindcss: String,
    license: String,
    note: String,
}

fn broad_corpus() -> BroadCorpus {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tailwind/parity_v4_3_5.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {}: {error}", path.display()))
}

/// The broad official audit fixture owned by the preset/data workstream. Its
/// 142 passing cases guard the generated order against rank/root/variant and
/// branch-signature regressions. Formerly documented gaps were fixed and moved
/// into `default_cases`; the `fixed_gaps` history (and any older `known_gaps`
/// backlog) is asserted explicitly too when present.
#[test]
fn broad_official_probe_corpus_stays_green() {
    let corpus = broad_corpus();
    assert!(
        corpus.provenance.generator.contains("official")
            || corpus.provenance.generator.contains("getClassOrder"),
        "{}",
        corpus.provenance.generator
    );
    assert_eq!(corpus.provenance.tailwindcss, "4.3.5");
    assert!(corpus.provenance.license.contains("MIT"));
    assert!(!corpus.provenance.note.is_empty());
    assert_eq!(corpus.coverage["officialClasses"], 23_286);
    assert_eq!(corpus.coverage["officialVariants"], 88);
    assert_eq!(
        corpus.coverage["passingCases"].as_u64(),
        Some(corpus.default_cases.len() as u64)
    );
    if let Some(documented) = corpus.coverage["knownGapCases"].as_u64() {
        assert_eq!(documented, corpus.known_gaps.len() as u64);
    }
    if let Some(fixed) = corpus.coverage["fixedGapCases"].as_u64() {
        assert_eq!(fixed, corpus.fixed_gaps.len() as u64);
    }

    let engine = NativeEngine::default_v4();
    assert_cases(
        "broad-official",
        |input| engine.sort_list(input, true),
        &corpus.default_cases,
    );

    let mut gap_failures = Vec::new();
    for gap in corpus.known_gaps.iter().chain(corpus.fixed_gaps.iter()) {
        let name = gap["name"].as_str().unwrap_or("known-gap");
        let input = gap["input"].as_str().expect("known gap input");
        let expected = gap["expected"].as_str().expect("known gap expected");
        let actual = engine.sort_list(input, true);
        if actual != expected {
            gap_failures.push(format!(
                "{name}: input {input:?}\n  expected {expected:?}\n  actual   {actual:?}"
            ));
        }
    }
    assert!(
        gap_failures.is_empty(),
        "documented official gaps regressed ({}):\n{}",
        gap_failures.len(),
        gap_failures.join("\n")
    );
}
