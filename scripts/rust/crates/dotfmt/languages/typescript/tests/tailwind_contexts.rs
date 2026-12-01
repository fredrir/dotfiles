#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::Arc;

use dotfmt_tailwind::{Config as TailwindConfig, Mode, OrderTable, Sorter};
use dotfmt_typescript::{Config, Dialect, format};

fn table() -> OrderTable {
    OrderTable::from_pairs([
        ("m-4".to_owned(), Some(1)),
        ("block".to_owned(), Some(2)),
        ("flex".to_owned(), Some(5)),
        ("p-4".to_owned(), Some(10)),
        ("p-2".to_owned(), Some(15)),
        ("bg-red-500".to_owned(), Some(20)),
    ])
}

fn tailwind() -> TailwindConfig {
    TailwindConfig {
        mode: Mode::On,
        ..TailwindConfig::default()
    }
}

fn config_with(tailwind: TailwindConfig) -> Config {
    Config {
        tailwind: tailwind.clone(),
        tailwind_sorter: Some(Sorter::new(Arc::new(table()), tailwind)),
        ..Config::default()
    }
}

fn config() -> Config {
    config_with(tailwind())
}

/// A sorter that can really merge. A table sorter has no property or rank
/// model, so `tailwind_merge` is a deliberate no-op there; merging needs the
/// built-in design system.
fn native_config_with(tailwind: TailwindConfig) -> Config {
    Config {
        tailwind: tailwind.clone(),
        tailwind_sorter: Some(Sorter::native(
            Arc::new(dotfmt_tailwind::engine::NativeEngine::default_v4()),
            tailwind,
        )),
        ..Config::default()
    }
}

fn run_with(path: &str, input: &str, config: &Config) -> String {
    let path = Path::new(path);
    let output = format(path, input, config, Dialect::Tsx).unwrap();
    assert_eq!(
        format(path, &output, config, Dialect::Tsx).unwrap(),
        output,
        "formatting must settle after one pass for {input:?}"
    );
    output
}

fn run(input: &str) -> String {
    run_with("component.tsx", input, &config())
}

#[test]
fn jsx_class_attributes_and_expression_strings_are_sorted() {
    for (input, expected) in [
        (
            r#"const A = () => <div className="p-4 flex m-4" />;"#,
            "m-4 flex p-4",
        ),
        (
            r#"const A = () => <div class="p-4 flex m-4" />;"#,
            "m-4 flex p-4",
        ),
        (
            r#"const A = () => <div className={"p-4 flex m-4"} />;"#,
            "m-4 flex p-4",
        ),
        (
            r#"const A = () => <div className={`p-4 flex m-4`} />;"#,
            "m-4 flex p-4",
        ),
    ] {
        let output = run(input);
        assert!(output.contains(expected), "{input}: {output}");
    }
}

#[test]
fn curated_tailwind_functions_are_sorted_by_default() {
    // Iterate the real default list so this test cannot drift from
    // `default_functions()` again.
    for function in TailwindConfig::default_functions() {
        let input = format!("const value = {function}(\"p-4 flex m-4\");");
        let output = run(&input);
        assert!(output.contains("\"m-4 flex p-4\""), "{function}: {output}");
    }
}

/// Regex patterns in `tailwind_functions` / `tailwind_attributes` reach oxc only
/// as pre-expanded literals, so these tests also guard the identifier harvest.
#[test]
fn regex_function_patterns_are_expanded_against_the_source() {
    let mut tailwind = tailwind();
    tailwind.functions = vec!["/^tw[A-Z]\\w*$/".to_owned()];
    let config = config_with(tailwind);

    let output = run_with(
        "component.tsx",
        "const a = twCard(\"p-4 flex\");\nconst b = xtwCard(\"p-4 flex\");\n",
        &config,
    );
    assert!(output.contains("twCard(\"flex p-4\")"), "{output}");
    // Anchored: `xtwCard` is not the name the pattern accepts.
    assert!(output.contains("xtwCard(\"p-4 flex\")"), "{output}");
}

#[test]
fn regex_attribute_patterns_are_expanded_against_the_source() {
    let mut tailwind = tailwind();
    tailwind.attributes = ["className".to_owned(), "/^data-tw-/".to_owned()].into();
    let config = config_with(tailwind);

    let output = run_with(
        "component.tsx",
        r#"const A = () => <div data-tw-card="p-4 flex" xdata-tw-card="p-4 flex" />;"#,
        &config,
    );
    assert!(output.contains(r#"data-tw-card="flex p-4""#), "{output}");
    assert!(output.contains(r#"xdata-tw-card="p-4 flex""#), "{output}");
}

#[test]
fn case_insensitive_regex_attributes_are_expanded() {
    let mut tailwind = tailwind();
    tailwind.attributes = ["className".to_owned(), "/props$/i".to_owned()].into();
    let config = config_with(tailwind);

    let output = run_with(
        "component.tsx",
        r#"const A = () => <div classProps="p-4 flex" />;"#,
        &config,
    );
    assert!(output.contains(r#"classProps="flex p-4""#), "{output}");
}

#[test]
fn a_literal_name_and_a_regex_coexist() {
    // `cn` is a valid regex body, but without slashes it stays a literal name.
    let mut tailwind = tailwind();
    tailwind.functions = vec!["cn".to_owned(), "/^tw[A-Z]\\w*$/".to_owned()];
    let config = config_with(tailwind);

    let output = run_with(
        "component.tsx",
        "const a = cn(\"p-4 flex m-4\");\nconst b = twCard(\"p-4 flex m-4\");\n",
        &config,
    );
    assert!(output.contains("cn(\"m-4 flex p-4\")"), "{output}");
    assert!(output.contains("twCard(\"m-4 flex p-4\")"), "{output}");
    // The literal must not widen: `cnExtra` is not a configured name.
    let output = run_with(
        "component.tsx",
        "const a = cnExtra(\"p-4 flex m-4\");\n",
        &config,
    );
    assert!(output.contains("cnExtra(\"p-4 flex m-4\")"), "{output}");
}

#[test]
fn a_pattern_that_matches_nothing_changes_nothing() {
    let mut tailwind = tailwind();
    tailwind.functions = vec!["/^zzz$/".to_owned()];
    tailwind.attributes = ["className".to_owned(), "/^zzz-/".to_owned()].into();
    let config = config_with(tailwind);

    let input =
        "const a = twCard(\"p-4 flex\");\nconst B = () => <div className=\"p-4 flex\" />;\n";
    let output = run_with("component.tsx", input, &config);
    assert!(output.contains("twCard(\"p-4 flex\")"), "{output}");
    // Default attributes never depend on the configured pattern list.
    assert!(output.contains(r#"className="flex p-4""#), "{output}");
}

#[test]
fn tailwind_off_skips_pattern_expansion() {
    let mut tailwind = tailwind();
    tailwind.mode = Mode::Off;
    tailwind.functions = vec!["/^tw.*$/".to_owned()];
    let config = Config {
        tailwind,
        tailwind_sorter: None,
        ..Config::default()
    };

    let output = run_with(
        "component.tsx",
        "const a = twCard(\"p-4 flex m-4\");\nconst B = () => <div className=\"p-4 flex m-4\" />;\n",
        &config,
    );
    assert!(!output.contains("m-4 flex p-4"), "{output}");
}

#[test]
fn verify_accepts_a_regex_matched_function() {
    let mut tailwind = tailwind();
    tailwind.functions = vec!["/^tw[A-Z]\\w*$/".to_owned()];
    // Merge drops the losing side of `p-2 p-4`, which is exactly what `verify`
    // reports as removed code unless it recognises `twCard` as a class-list
    // function. A plain reorder is invisible to the detector, so the merge is
    // what gives this test teeth; `verify` must use the expanded name list.
    tailwind.merge = true;
    let mut config = native_config_with(tailwind);
    config.verify = true;

    let output = run_with(
        "component.tsx",
        "const value = twCard(\"p-2 p-4\");\n",
        &config,
    );
    assert!(output.contains("twCard(\"p-4\")"), "{output}");

    // A name the pattern rejects is not a class list on either side, so nothing
    // is rewritten and nothing is reported.
    let output = run_with(
        "component.tsx",
        "const value = xtwCard(\"p-2 p-4\");\n",
        &config,
    );
    assert!(output.contains("xtwCard(\"p-2 p-4\")"), "{output}");
}

#[test]
fn configured_functions_and_attributes_are_honoured() {
    let mut tailwind = tailwind();
    tailwind.functions = vec!["myTw".to_owned()];
    tailwind.attributes = ["className".to_owned(), "tw".to_owned()].into();
    let config = config_with(tailwind);

    let output = run_with(
        "component.tsx",
        r#"const value = myTw("p-4 flex m-4");"#,
        &config,
    );
    assert!(output.contains("\"m-4 flex p-4\""), "{output}");

    let output = run_with(
        "component.tsx",
        r#"const A = () => <div tw="p-4 flex m-4" />;"#,
        &config,
    );
    assert!(output.contains("\"m-4 flex p-4\""), "{output}");

    let output = run_with(
        "component.tsx",
        r#"const value = cn("p-4 flex m-4");"#,
        &config,
    );
    assert!(output.contains("\"p-4 flex m-4\""), "{output}");
}

#[test]
fn tagged_template_class_functions_are_sorted() {
    let output = run("const styles = cn`p-4 flex m-4`;");
    assert!(output.contains("m-4 flex p-4"), "{output}");
}

#[test]
fn duplicate_known_classes_are_removed() {
    let output = run(r#"const value = cn("p-4 flex m-4 p-4");"#);
    assert_eq!(output.matches("p-4").count(), 1, "{output}");
    assert!(output.contains("m-4 flex p-4"), "{output}");
}

#[test]
fn dynamic_arguments_and_expressions_are_preserved() {
    let output = run(r#"const value = cn("p-4 flex", condition && "block m-4");"#);
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("condition &&"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");

    let output = run(r#"const value = cn(classes);"#);
    assert!(output.contains("cn(classes)"), "{output}");

    let output = run(r#"const A = () => <div className={classes} />;"#);
    assert!(output.contains("className={classes}"), "{output}");

    let output =
        run(r#"const A = () => <div className={condition ? "p-4 flex" : "block m-4"} />;"#);
    assert!(output.contains("condition ?"), "{output}");
    assert!(output.contains("flex p-4"), "{output}");
    assert!(output.contains("m-4 block"), "{output}");
}

#[test]
fn embedded_css_apply_is_sorted_with_the_configured_sorter() {
    let output = run("const Button = styled.button`\n  color: red;\n  @apply p-4 flex m-4;\n`;");
    assert!(output.contains("@apply m-4 flex p-4;"), "{output}");

    let output = run("const styles = css`\n  @apply   p-4   flex   m-4 ;\n`;");
    assert!(output.contains("@apply m-4 flex p-4;"), "{output}");
}

#[test]
fn embedded_css_apply_respects_tailwind_apply_and_interpolations() {
    let mut tailwind = tailwind();
    tailwind.apply = false;
    let config = config_with(tailwind);
    let output = run_with(
        "component.tsx",
        "const Button = styled.button`\n  @apply p-4 flex m-4;\n`;",
        &config,
    );
    assert!(output.contains("@apply p-4 flex m-4;"), "{output}");

    let output =
        run("const Button = styled.button`\n  @apply p-4 flex m-4;\n  color: ${color};\n`;");
    assert!(output.contains("@apply m-4 flex p-4;"), "{output}");
    assert!(output.contains("${color}"), "{output}");
}

#[test]
fn tailwind_off_keeps_class_lists_and_apply_untouched() {
    let mut tailwind = tailwind();
    tailwind.mode = Mode::Off;
    let config = Config {
        tailwind,
        tailwind_sorter: None,
        ..Config::default()
    };
    for input in [
        r#"const value = cn("p-4 flex m-4");"#,
        r#"const A = () => <div className="p-4 flex m-4" />;"#,
        "const Button = styled.button`\n  @apply p-4 flex m-4;\n`;",
    ] {
        let output = run_with("component.tsx", input, &config);
        assert!(output.contains("p-4 flex m-4"), "{input}: {output}");
    }
}

#[test]
fn verify_accepts_tailwind_sorting() {
    let mut config = config();
    config.verify = true;
    let input = r#"const A = () => <div className="p-4 flex m-4" />;
const Button = styled.button`
  @apply p-4 flex m-4;
`;
const value = cn("p-4 flex m-4");
"#;
    let output = run_with("component.tsx", input, &config);
    assert!(output.contains("m-4 flex p-4"), "{output}");
}

#[test]
fn preserve_whitespace_is_forwarded_to_jsx_attributes() {
    let mut tailwind = tailwind();
    tailwind.preserve_whitespace = true;
    let config = config_with(tailwind);
    let output = run_with(
        "component.tsx",
        r#"const A = () => <div className="  p-4 flex  " />;"#,
        &config,
    );
    assert!(output.contains(r#"className="  flex p-4  ""#), "{output}");
}

#[test]
fn preserve_whitespace_keeps_internal_separator_runs() {
    let mut tailwind = tailwind();
    tailwind.preserve_whitespace = true;
    let config = config_with(tailwind);

    let output = run_with(
        "component.tsx",
        "<div className=\"p-4  flex\tm-4\" />;",
        &config,
    );
    assert!(output.contains("m-4  flex\tp-4"), "{output:?}");

    let output = run_with(
        "component.tsx",
        "<div className=\"\tp-4   flex\t\" />;",
        &config,
    );
    assert!(output.contains("\tflex   p-4\t"), "{output:?}");

    let output = run_with(
        "component.tsx",
        "const value = cn(\"p-4  flex\tm-4\");",
        &config,
    );
    assert!(output.contains("m-4  flex\tp-4"), "{output:?}");

    let output = run_with(
        "component.tsx",
        "const value = cn(\"p-4  flex\tp-4\");",
        &config,
    );
    assert!(output.contains("flex  p-4"), "{output:?}");
    assert_eq!(output.matches("p-4").count(), 1, "{output:?}");
}
