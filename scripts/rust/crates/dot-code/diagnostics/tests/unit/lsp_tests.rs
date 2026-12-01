use dot_code_workspace::snippet::Severity;
use serde_json::json;

use super::{convert, hover_blocks};

#[test]
fn errors_and_warnings_convert_and_lesser_severities_are_dropped() {
    let range =
        json!({ "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 5 } });
    let error = convert(&json!({
        "range": range,
        "message": "bad",
        "source": "ts",
        "code": 2322,
        "codeDescription": { "href": "https://example.com/2322" },
    }))
    .unwrap();
    assert_eq!(error.severity, Severity::Error);
    assert_eq!((error.range.start.line, error.range.end.character), (1, 5));
    assert_eq!(error.code.as_deref(), Some("2322"));
    assert_eq!(error.href.as_deref(), Some("https://example.com/2322"));
    let warning = convert(&json!({ "range": range, "message": "meh", "severity": 2 })).unwrap();
    assert_eq!(warning.severity, Severity::Warning);
    assert!(convert(&json!({ "range": range, "message": "hint", "severity": 4 })).is_none());
}

#[test]
fn every_hover_content_shape_becomes_markdown() {
    assert_eq!(
        hover_blocks(&json!({ "contents": { "kind": "markdown", "value": "**bold**" } })),
        ["**bold**"]
    );
    assert_eq!(
        hover_blocks(
            &json!({ "contents": ["plain", { "language": "rust", "value": "fn a()" }, " "] })
        ),
        ["plain", "```rust\nfn a()\n```"]
    );
    assert!(hover_blocks(&json!({ "contents": null })).is_empty());
}
