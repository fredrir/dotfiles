use serde_json::{Value, json};

use super::Settings;

fn layered(layers: &[Value]) -> Settings {
    let mut settings = Settings::default();
    for layer in layers {
        settings.layer(layer.as_object().unwrap());
    }
    settings
}

#[test]
fn dotted_and_nested_keys_build_one_section() {
    let settings = layered(&[json!({ "yaml.validate": true, "yaml": { "hover": false } })]);
    assert_eq!(
        settings.section("yaml", ""),
        json!({ "validate": true, "hover": false })
    );
    assert_eq!(settings.bool("yaml.hover", ""), Some(false));
}

#[test]
fn later_layers_replace_leaves_and_keep_siblings() {
    let settings = layered(&[
        json!({ "files.exclude": { "a": true, "b": true }, "editor.tabSize": 2 }),
        json!({ "files.exclude": { "b": false }, "editor.tabSize": 4 }),
    ]);
    assert_eq!(
        settings.section("files.exclude", ""),
        json!({ "a": true, "b": false })
    );
    assert_eq!(settings.get("editor.tabSize", ""), Some(&json!(4)));
}

#[test]
fn language_overrides_win_over_later_global_values() {
    let settings = layered(&[
        json!({ "[lua][toml]": { "editor.tabSize": 3 } }),
        json!({ "editor.tabSize": 8 }),
    ]);
    assert_eq!(settings.get("editor.tabSize", "lua"), Some(&json!(3)));
    assert_eq!(settings.get("editor.tabSize", "toml"), Some(&json!(3)));
    assert_eq!(settings.get("editor.tabSize", "rust"), Some(&json!(8)));
    assert_eq!(settings.whole("lua")["editor"]["tabSize"], json!(3));
}

#[test]
fn language_sections_keep_their_dotted_keys() {
    let settings = layered(&[json!({ "[yaml]": { "yaml.validate": false } })]);
    assert_eq!(
        settings.language_flat("yaml"),
        json!({ "yaml.validate": false })
    );
    assert_eq!(settings.language_flat("lua"), json!({}));
}

#[test]
fn empty_strings_count_as_unset() {
    let settings = layered(&[json!({ "ruff.path": "" })]);
    assert_eq!(settings.string("ruff.path", ""), None);
}
