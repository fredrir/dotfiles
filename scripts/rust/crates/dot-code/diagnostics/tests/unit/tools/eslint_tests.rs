use std::path::Path;

use dot_code_workspace::snippet::Severity;
use serde_json::json;

use super::{adjust, parse};
use crate::settings::Settings;
use crate::tools::Context;
use crate::vscode::{Environment, Extensions};

const OUTPUT: &str = r#"{
  "results": [{ "messages": [
    { "ruleId": "no-unused-vars", "severity": 2, "message": "unused", "line": 3, "column": 7, "endLine": 3, "endColumn": 10 },
    { "ruleId": "eqeqeq", "severity": 1, "message": "use ===", "line": 4, "column": 1 },
    { "ruleId": null, "severity": 1, "message": "File ignored because of a matching ignore pattern." },
    { "ruleId": null, "severity": 2, "message": "Parsing error", "line": 9, "column": 2, "fatal": true }
  ]}],
  "metadata": { "rulesMeta": { "no-unused-vars": { "docs": { "url": "https://eslint.org/docs/latest/rules/no-unused-vars" } } } }
}"#;

#[test]
fn messages_become_zero_based_diagnostics_with_rule_links() {
    let diagnostics = parse(OUTPUT.as_bytes()).unwrap();
    assert_eq!(diagnostics.len(), 3);
    let unused = &diagnostics[0];
    assert_eq!(unused.severity, Severity::Error);
    assert_eq!(
        (unused.range.start.line, unused.range.start.character),
        (2, 6)
    );
    assert_eq!(unused.range.end.character, 9);
    assert_eq!(
        unused.href.as_deref(),
        Some("https://eslint.org/docs/latest/rules/no-unused-vars")
    );
    assert_eq!(diagnostics[1].range.end, diagnostics[1].range.start);
    assert_eq!(diagnostics[2].code, None);
}

#[test]
fn customizations_and_quiet_follow_the_extension_rules() {
    let mut settings = Settings::default();
    settings.layer(
        json!({
            "eslint.quiet": true,
            "eslint.rules.customizations": [
                { "rule": "eq*", "severity": "error" },
                { "rule": "!eq*", "severity": "downgrade" },
            ],
        })
        .as_object()
        .unwrap(),
    );
    let environment = Environment {
        home: "/h".into(),
        user: "/h/u".into(),
        machine: None,
        extensions: Vec::new(),
        runtime: "/h/r".into(),
        path: None,
    };
    let context = Context {
        path: Path::new("/r/a.js"),
        language: "javascript",
        root: Path::new("/r"),
        settings: &settings,
        extensions: &Extensions::default(),
        environment: &environment,
    };
    let adjusted: Vec<_> = parse(OUTPUT.as_bytes())
        .unwrap()
        .into_iter()
        .filter_map(adjust(&context))
        .map(|diagnostic| (diagnostic.code, diagnostic.severity))
        .collect();
    assert_eq!(adjusted, [(Some("eqeqeq".to_owned()), Severity::Error)]);
}
