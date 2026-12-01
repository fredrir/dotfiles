use std::path::Path;

use serde_json::json;

use super::{substitute, substitute_text};

#[test]
fn workspace_and_environment_variables_expand() {
    let root = Path::new("/repo/app");
    let home = std::env::var("HOME").unwrap();
    assert_eq!(
        substitute_text(
            "${workspaceFolder}/x:${workspaceFolderBasename}:${env:HOME}",
            root
        ),
        format!("/repo/app/x:app:{home}")
    );
    assert_eq!(
        substitute_text("${unknown} and ${", root),
        "${unknown} and ${"
    );
}

#[test]
fn substitution_reaches_nested_values() {
    let mut value =
        json!({ "paths": ["${workspaceFolder}/a"], "nested": { "b": "${workspaceRoot}" }, "n": 1 });
    substitute(&mut value, Path::new("/r"));
    assert_eq!(
        value,
        json!({ "paths": ["/r/a"], "nested": { "b": "/r" }, "n": 1 })
    );
}
