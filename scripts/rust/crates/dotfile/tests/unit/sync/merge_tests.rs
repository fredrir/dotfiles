use super::*;
use serde_json::json;

#[test]
fn merge_directives_union_layers_and_reject_invalid_lines() {
    let temp = tempfile::tempdir().unwrap();
    let directories = [temp.path().join("shared"), temp.path().join("macos")];
    for path in &directories {
        fs::create_dir(path).unwrap();
    }
    assert!(load_ignores(&directories).unwrap().is_empty());
    fs::write(
        directories[0].join("merge.dotfile"),
        "# note\nignore cSpell.*\nignore [lua]/*\n",
    )
    .unwrap();
    fs::write(
        directories[1].join("merge.dotfile"),
        "ignore cSpell.*\nignore shellformat.path\n",
    )
    .unwrap();
    assert_eq!(
        load_ignores(&directories).unwrap(),
        ["cSpell.*", "[lua]/*", "shellformat.path"]
    );
    for invalid in ["keep workbench.colorTheme\n", "ignore\n"] {
        fs::write(directories[0].join("merge.dotfile"), invalid).unwrap();
        assert!(load_ignores(&directories).is_err());
    }
}

#[test]
fn jsonc_comments_and_trailing_commas_preserve_string_contents() {
    let text = r#"{
        // comment before a multibyte key
        "føø": {"url": "https://example.org/*path*/",},
        "items": [1, /* middle */ 2,],
    }"#;
    assert_eq!(
        parse_jsonc(text).unwrap(),
        json!({"føø": {"url": "https://example.org/*path*/"}, "items": [1, 2]})
    );
    let path = ["føø".to_owned(), "url".to_owned()];
    let (start, end) = json_value_span(text, &path).unwrap().unwrap();
    assert_eq!(&text[start..end], r#""https://example.org/*path*/""#);
    let (start, end) = json_key_span(text, &path).unwrap().unwrap();
    assert_eq!(&text[start..end], r#""url": "https://example.org/*path*/""#);
}

#[test]
fn jsonc_spans_handle_empty_paths_and_reject_unclosed_containers() {
    for lookup in [json_value_span, json_key_span, json_container_span] {
        assert_eq!(lookup("{}", &[]).unwrap(), None);
        assert!(lookup(r#"{"key": [1, 2]"#, &["key".into()]).is_err());
    }
    assert_eq!(json_value_span("{}", &["missing".into()]).unwrap(), None);
}

#[test]
fn overlays_merge_objects_and_replace_arrays_and_scalars() {
    assert_eq!(
        deep_merge(
            json!({"nested": {"keep": 1, "replace": 2}, "array": [1], "scalar": false}),
            json!({"nested": {"replace": 3}, "array": [2, 3], "scalar": {"new": true}}),
        ),
        json!({"nested": {"keep": 1, "replace": 3}, "array": [2, 3], "scalar": {"new": true}})
    );
}
