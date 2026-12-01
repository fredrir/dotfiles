#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;

use dotfmt_html::{Config, Dialect, format};
use dotfmt_tailwind::{Config as TailwindConfig, Mode, OrderTable, Sorter};

fn table() -> OrderTable {
    OrderTable::from_pairs([
        ("m-4".to_owned(), Some(1)),
        ("block".to_owned(), Some(2)),
        ("flex".to_owned(), Some(5)),
        ("p-4".to_owned(), Some(10)),
        ("bg-red-500".to_owned(), Some(20)),
    ])
}

fn tailwind_config() -> TailwindConfig {
    TailwindConfig {
        mode: Mode::On,
        attributes: ["class", "className", "tw"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        ..TailwindConfig::default()
    }
}

fn config(preserve_whitespace: bool) -> Config {
    let tailwind = TailwindConfig {
        preserve_whitespace,
        ..tailwind_config()
    };
    Config {
        tailwind: tailwind.clone(),
        tailwind_sorter: Some(Sorter::new(Arc::new(table()), tailwind)),
        ..Config::default()
    }
}

fn config_with_attributes(attributes: &[&str]) -> Config {
    let tailwind = TailwindConfig {
        attributes: attributes.iter().map(|name| (*name).to_owned()).collect(),
        ..TailwindConfig::default()
    };
    Config {
        tailwind: tailwind.clone(),
        tailwind_sorter: Some(Sorter::new(Arc::new(table()), tailwind)),
        ..Config::default()
    }
}

fn run_with(path: &str, dialect: Dialect, input: &str, config: &Config) -> String {
    let path = Path::new(path);
    let output = format(path, input, config, dialect).unwrap();
    assert_eq!(
        format(path, &output, config, dialect).unwrap(),
        output,
        "formatting must settle after one pass for {input:?}"
    );
    output
}

fn run(path: &str, dialect: Dialect, input: &str) -> String {
    run_with(path, dialect, input, &config(false))
}

fn run_preserved(path: &str, dialect: Dialect, input: &str) -> String {
    run_with(path, dialect, input, &config(true))
}

/// Formatting without the Tailwind sorter. Expression forms that must be left
/// untouched have to match this output exactly.
fn baseline(path: &str, dialect: Dialect, input: &str) -> String {
    let config = Config {
        tailwind: TailwindConfig {
            mode: Mode::Off,
            ..tailwind_config()
        },
        tailwind_sorter: None,
        ..Config::default()
    };
    run_with(path, dialect, input, &config)
}

fn vue(input: &str) -> String {
    run("component.vue", Dialect::Vue, input)
}

fn angular(input: &str) -> String {
    run("component.component.html", Dialect::Angular, input)
}

fn astro(input: &str) -> String {
    run("component.astro", Dialect::Astro, input)
}

fn svelte(input: &str) -> String {
    run("component.svelte", Dialect::Svelte, input)
}

fn assert_unchanged(path: &str, dialect: Dialect, input: &str) {
    assert_eq!(
        run(path, dialect, input),
        baseline(path, dialect, input),
        "dynamic expression must be preserved: {input}"
    );
}

#[test]
fn vue_class_expressions_sort_literals_and_preserve_dynamic_parts() {
    let output = vue(r#"<div :class="'p-4 flex'"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(!output.contains("p-4 flex"), "{output}");

    let output = vue(r#"<div v-bind:class="['p-4 flex', dynamic, 'block m-4']"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");
    assert!(output.contains("dynamic"), "{output}");

    let output = vue(r#"<div :class="{ 'p-4 flex': active, 'block m-4': shown }"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");
    assert!(output.contains("active"), "{output}");
    assert!(output.contains("shown"), "{output}");

    let output = vue(r#"<div :class="['p-4 flex', ['block m-4', { 'p-4': nested }]]"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");
    assert!(output.contains("nested"), "{output}");

    let output = vue(r#"<div :class="`p-4 flex`"></div>"#);
    assert!(output.contains("`flex p-4`"), "{output}");

    let output = vue(r#"<div :class="['p-4 flex', ...extra]"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("...extra"), "{output}");

    for input in [
        r#"<div :class="condition ? 'p-4 flex' : 'block m-4'"></div>"#,
        r#"<div :class="{ active: 'p-4 flex' }"></div>"#,
        r#"<div :class="classes"></div>"#,
        r#"<div :class="classes && 'p-4 flex'"></div>"#,
        r#"<div :class="`p-4 ${variant} flex`"></div>"#,
    ] {
        assert_unchanged("component.vue", Dialect::Vue, input);
    }
}

#[test]
fn angular_ngclass_and_class_bindings_sort_literals() {
    let output = angular(r#"<div [ngClass]="['p-4 flex', 'block m-4']"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");

    let output = angular(r#"<div [ngClass]="{ 'p-4 flex': active, 'block m-4': shown }"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");
    assert!(output.contains("active"), "{output}");
    assert!(output.contains("shown"), "{output}");

    let output = angular(r#"<div [ngClass]="'p-4 flex'"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");

    let output = angular(r#"<div ngClass="p-4 flex"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");

    let output = angular(r#"<div [class]="'p-4 flex'"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");

    let output = angular(r#"<div [class]="{ 'p-4 flex': active }"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("active"), "{output}");

    assert_unchanged(
        "component.component.html",
        Dialect::Angular,
        r#"<div [ngClass]="condition ? 'p-4 flex' : classes"></div>"#,
    );
    assert_unchanged(
        "component.component.html",
        Dialect::Angular,
        r#"<div [class]="classes"></div>"#,
    );
}

#[test]
fn svelte_and_astro_class_expression_forms_sort_literals() {
    let output = svelte(r#"<div class={['p-4 flex', { 'block m-4': active }]}></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");
    assert!(output.contains("active"), "{output}");

    let output = svelte(r#"<div class={'p-4 flex'}></div>"#);
    assert!(output.contains("flex p-4"), "{output}");

    let output = astro(r#"<div class:list={['p-4 flex', 'block m-4']}></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");

    let output = astro(r#"<div class:list="p-4 flex"></div>"#);
    assert!(output.contains("flex p-4"), "{output}");

    let output = astro(r#"<div class:list={{ 'p-4 flex': active }}></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("active"), "{output}");

    let output = astro(r#"<div class:list={['p-4 flex', condition && 'block m-4']}></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("condition &&"), "{output}");
    assert!(output.contains("block m-4"), "{output}");

    let output = astro(r#"<div class:list={['p-4 flex', ...extra]}></div>"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("...extra"), "{output}");

    for (path, dialect, input) in [
        (
            "component.svelte",
            Dialect::Svelte,
            r#"<div class={classes}></div>"#,
        ),
        (
            "component.svelte",
            Dialect::Svelte,
            r#"<div class={condition ? 'p-4 flex' : 'block m-4'}></div>"#,
        ),
        (
            "component.astro",
            Dialect::Astro,
            r#"<div class:list={classes}></div>"#,
        ),
        (
            "component.astro",
            Dialect::Astro,
            r#"<div class:list={condition ? 'p-4 flex' : ''}></div>"#,
        ),
        (
            "component.astro",
            Dialect::Astro,
            r#"<div class:list="{{ variant }}"></div>"#,
        ),
        (
            "component.vue",
            Dialect::Vue,
            r#"<div :class="{{ variant }}"></div>"#,
        ),
    ] {
        assert_unchanged(path, dialect, input);
    }
}

#[test]
fn other_framework_class_bindings_sort_literals() {
    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div classList="{ 'p-4 flex': active }"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("active"), "{output}");

    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div x-bind:class="['p-4 flex']"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");

    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div ng-class="'p-4 flex'"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");

    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div :CLASS="'p-4 flex'"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");

    let output = run(
        "component.component.html",
        Dialect::Angular,
        r#"<div [NGCLASS]="['p-4 flex']"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");
}

#[test]
fn plain_and_custom_class_attributes_keep_dynamic_interpolations() {
    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div class="p-4 flex p-4"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");
    assert_eq!(output.matches("p-4").count(), 1, "{output}");

    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div Class="p-4 flex"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");

    let output = run(
        "document.html",
        Dialect::Html,
        r#"<div tw="p-4 flex"></div>"#,
    );
    assert!(output.contains("flex p-4"), "{output}");

    for input in [
        r#"<div class="p-4 {{ variant }} flex"></div>"#,
        r#"<div class="p-4 <% variant %> flex"></div>"#,
        r#"<div class="{...classes}"></div>"#,
    ] {
        assert_unchanged("document.html", Dialect::Html, input);
    }
}

#[test]
fn regex_attribute_settings_match_attributes_end_to_end() {
    let config = config_with_attributes(&["class", "/^data-tw-/"]);

    let sorted = run_with(
        "document.html",
        Dialect::Html,
        r#"<div data-tw-card="p-4 flex"></div>"#,
        &config,
    );
    assert!(sorted.contains("flex p-4"), "{sorted}");

    // `/^data-tw-/` is a prefix, so the leading `x` disqualifies the name and
    // the value is not a class list: leave it byte-for-byte alone.
    let untouched = run_with(
        "document.html",
        Dialect::Html,
        r#"<div xdata-tw-card="p-4 flex"></div>"#,
        &config,
    );
    assert!(untouched.contains("p-4 flex"), "{untouched}");
    assert!(!untouched.contains("flex p-4"), "{untouched}");
}

#[test]
fn unanchored_regex_patterns_never_match_a_substring_of_a_name() {
    // `/class/` has no anchor of its own, so it means the whole name `class`.
    // A non-class attribute that merely contains "class" keeps its value.
    let config = config_with_attributes(&["class", "/class/"]);
    for name in ["x-class", "myClassList"] {
        let input = format!(r#"<div {name}="p-4 flex"></div>"#);
        let output = run_with("document.html", Dialect::Html, &input, &config);
        assert!(output.contains("p-4 flex"), "{name}: {output}");
        assert!(!output.contains("flex p-4"), "{name}: {output}");
    }

    // The real `class` attribute is still sorted.
    let sorted = run_with(
        "document.html",
        Dialect::Html,
        r#"<div class="p-4 flex"></div>"#,
        &config,
    );
    assert!(sorted.contains("flex p-4"), "{sorted}");
}

#[test]
fn embedded_scripts_and_styles_use_the_configured_tailwind_sorter() {
    let output = run(
        "component.vue",
        Dialect::Vue,
        r#"<script setup lang="ts">const classes = cn("p-4 flex m-4");</script>"#,
    );
    assert!(output.contains(r#""m-4 flex p-4""#), "{output}");

    let output = run(
        "document.html",
        Dialect::Html,
        r#"<style>@apply p-4 flex m-4;</style>"#,
    );
    assert!(output.contains("@apply m-4 flex p-4;"), "{output}");
}

#[test]
fn preserve_whitespace_keeps_attribute_boundaries_in_expressions() {
    let output = run_preserved(
        "component.vue",
        Dialect::Vue,
        r#"<div :class="'  p-4 flex  '"></div>"#,
    );
    assert!(
        output.contains("  flex p-4  "),
        "preserve whitespace: {output}"
    );
}

#[test]
fn preserve_whitespace_keeps_internal_separator_runs() {
    let output = run_preserved(
        "document.html",
        Dialect::Html,
        "<div class=\"p-4  flex\tm-4\"></div>",
    );
    assert!(output.contains("m-4  flex\tp-4"), "{output:?}");

    let output = run_preserved(
        "document.html",
        Dialect::Html,
        "<div className=\"\tp-4   flex\t\"></div>",
    );
    assert!(output.contains("\tflex   p-4\t"), "{output:?}");

    let output = run_preserved(
        "document.html",
        Dialect::Html,
        "<div tw=\"p-4   flex\"></div>",
    );
    assert!(output.contains("flex   p-4"), "{output:?}");

    let output = run_preserved(
        "component.vue",
        Dialect::Vue,
        "<div :class=\"'p-4  flex\tm-4'\"></div>",
    );
    assert!(output.contains("m-4  flex\tp-4"), "{output:?}");

    let output = run_preserved(
        "component.astro",
        Dialect::Astro,
        "<div class:list={['p-4  flex\tm-4']}></div>",
    );
    assert!(output.contains("m-4  flex\tp-4"), "{output:?}");

    let output = run_preserved(
        "document.html",
        Dialect::Html,
        "<div class=\"p-4  flex\tp-4\"></div>",
    );
    assert!(output.contains("flex  p-4"), "{output:?}");
    assert_eq!(
        output.matches("p-4").count(),
        1,
        "duplicate known class: {output:?}"
    );
}
