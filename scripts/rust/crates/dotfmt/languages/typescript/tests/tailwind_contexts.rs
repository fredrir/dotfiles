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
    for function in ["clsx", "cn", "cva", "twMerge", "twJoin", "tv"] {
        let input = format!("const value = {function}(\"p-4 flex m-4\");");
        let output = run(&input);
        assert!(output.contains("\"m-4 flex p-4\""), "{function}: {output}");
    }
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
