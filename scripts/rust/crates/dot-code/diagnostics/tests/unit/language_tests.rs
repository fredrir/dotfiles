use std::path::Path;

use serde_json::json;

use super::detect;
use crate::settings::Settings;

fn settings(associations: serde_json::Value) -> Settings {
    let mut settings = Settings::default();
    settings.layer(
        json!({ "files.associations": associations })
            .as_object()
            .unwrap(),
    );
    settings
}

#[test]
fn extensions_and_names_map_to_vscode_languages() {
    let none = Settings::default();
    assert_eq!(
        detect(Path::new("/a/b.tsx"), &none).as_deref(),
        Some("typescriptreact")
    );
    assert_eq!(
        detect(Path::new("/a/b.yml"), &none).as_deref(),
        Some("yaml")
    );
    assert_eq!(
        detect(Path::new("/a/Cargo.lock"), &none).as_deref(),
        Some("toml")
    );
    assert_eq!(detect(Path::new("/a/README.md"), &none), None);
}

#[test]
fn associations_override_the_builtin_language() {
    let settings = settings(json!({ "*.hujson": "jsonc", "*.ts": "plaintext" }));
    assert_eq!(
        detect(Path::new("/a/b.hujson"), &settings).as_deref(),
        Some("jsonc")
    );
    assert_eq!(
        detect(Path::new("/a/b.ts"), &settings).as_deref(),
        Some("plaintext")
    );
}

#[test]
fn path_patterns_match_the_full_path_and_the_longest_wins() {
    let settings = settings(json!({ "*.conf": "ini", "config/*.conf": "toml" }));
    assert_eq!(
        detect(Path::new("/repo/config/a.conf"), &settings).as_deref(),
        Some("toml")
    );
    assert_eq!(
        detect(Path::new("/repo/other/a.conf"), &settings).as_deref(),
        Some("ini")
    );
}
