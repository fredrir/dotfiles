use dot_code_workspace::snippet::Severity;

use super::parse;

#[test]
fn rdjson_diagnostics_keep_codes_links_and_severities() {
    let output = r#"{ "diagnostics": [
      { "code": { "url": "https://biomejs.dev/linter/rules/use-const", "value": "lint/style/useConst" },
        "location": { "range": { "start": { "line": 2, "column": 1 }, "end": { "line": 2, "column": 4 } } },
        "message": "use const", "severity": "WARNING" },
      { "code": { "value": "parse" },
        "location": { "range": { "start": { "line": 1, "column": 7 } } },
        "message": "unexpected", "severity": "ERROR" },
      { "location": { "range": { "start": { "line": 1, "column": 1 } } }, "message": "fyi", "severity": "INFO" }
    ]}"#;
    let diagnostics = parse(output.as_bytes()).unwrap();
    assert_eq!(diagnostics.len(), 2);
    assert_eq!(diagnostics[0].severity, Severity::Warning);
    assert_eq!(diagnostics[0].range.start.line, 1);
    assert_eq!(
        diagnostics[0].href.as_deref(),
        Some("https://biomejs.dev/linter/rules/use-const")
    );
    assert_eq!(diagnostics[1].code.as_deref(), Some("parse"));
    assert_eq!(diagnostics[1].range.end, diagnostics[1].range.start);
}

#[test]
fn no_output_means_no_diagnostics() {
    assert!(parse(b"\n").unwrap().is_empty());
}
