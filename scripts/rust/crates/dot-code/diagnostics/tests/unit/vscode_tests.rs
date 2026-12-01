use std::fs;
use std::path::Path;

use serde_json::json;
use tempfile::TempDir;

use super::{Environment, Extensions, Workspace, local_path};

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn environment(home: &Path) -> Environment {
    Environment {
        home: home.to_path_buf(),
        user: home.join("user"),
        machine: None,
        extensions: vec![home.join("extensions")],
        runtime: home.join("runtime"),
        path: None,
    }
}

#[test]
fn the_nearest_folder_with_vscode_settings_is_the_root() {
    let home = TempDir::new().unwrap();
    let repo = home.path().join("repo");
    write(&repo.join(".git/HEAD"), "");
    write(&repo.join("web/.vscode/settings.json"), "{}");
    let file = repo.join("web/src/a.ts");
    write(&file, "");
    let workspace = Workspace::guess(&file, &environment(home.path()), &Default::default());
    assert_eq!(workspace.root, repo.join("web"));
}

#[test]
fn the_git_root_is_used_without_vscode_settings() {
    let home = TempDir::new().unwrap();
    let repo = home.path().join("repo");
    write(&repo.join(".git/HEAD"), "");
    write(&home.path().join(".vscode/settings.json"), "{}");
    let file = repo.join("src/a.rs");
    write(&file, "");
    let workspace = Workspace::guess(&file, &environment(home.path()), &Default::default());
    assert_eq!(workspace.root, repo);
}

#[test]
fn the_deepest_opened_folder_is_the_root_outside_git() {
    let home = TempDir::new().unwrap();
    let folder = home.path().join("notes/lua");
    let file = folder.join("deep/a.lua");
    write(&file, "");
    let opened = |path: &Path| url::Url::from_file_path(path).unwrap().to_string();
    write(
        &home.path().join("user/globalStorage/storage.json"),
        &json!({ "profileAssociations": { "workspaces": {
            opened(&home.path().join("notes")): "__default__profile__",
            opened(&folder): "__default__profile__",
        }}})
        .to_string(),
    );
    let workspace = Workspace::guess(&file, &environment(home.path()), &Default::default());
    assert_eq!(workspace.root, folder);
}

#[test]
fn settings_layer_defaults_user_workspace_file_and_folder() {
    let home = TempDir::new().unwrap();
    let repo = home.path().join("repo");
    let file = repo.join("a.py");
    write(&file, "");
    write(&repo.join(".git/HEAD"), "");
    write(
        &home.path().join("user/settings.json"),
        r#"{ "ruff.enable": false, "ruff.lineLength": 80, // comment
        }"#,
    );
    write(
        &repo.join(".vscode/settings.json"),
        r#"{ "ruff.enable": true }"#,
    );
    let workspace_file = home.path().join("all.code-workspace");
    write(
        &workspace_file,
        &json!({ "folders": [{ "path": "repo" }], "settings": { "ruff.lineLength": 90 } })
            .to_string(),
    );
    let uri = url::Url::from_file_path(&workspace_file)
        .unwrap()
        .to_string();
    write(
        &home.path().join("user/globalStorage/storage.json"),
        &json!({ "profileAssociations": { "workspaces": { uri: "__default__profile__" } } })
            .to_string(),
    );
    let defaults = json!({ "ruff.enable": true, "ruff.lint.enable": true });
    let workspace = Workspace::guess(
        &file,
        &environment(home.path()),
        defaults.as_object().unwrap(),
    );
    assert_eq!(workspace.settings.bool("ruff.enable", "python"), Some(true));
    assert_eq!(
        workspace.settings.bool("ruff.lint.enable", "python"),
        Some(true)
    );
    assert_eq!(
        workspace.settings.get("ruff.lineLength", "python"),
        Some(&json!(90))
    );
}

#[test]
fn profiles_with_their_own_settings_replace_the_default_user_settings() {
    let home = TempDir::new().unwrap();
    let repo = home.path().join("repo");
    let file = repo.join("a.go");
    write(&file, "");
    write(&repo.join(".git/HEAD"), "");
    write(
        &home.path().join("user/settings.json"),
        r#"{ "go.useLanguageServer": true }"#,
    );
    write(
        &home.path().join("user/profiles/work/settings.json"),
        r#"{ "go.useLanguageServer": false }"#,
    );
    let uri = url::Url::from_file_path(&repo).unwrap().to_string();
    write(
        &home.path().join("user/globalStorage/storage.json"),
        &json!({
            "profileAssociations": { "workspaces": { uri: "work" } },
            "userDataProfiles": [{ "location": "work", "name": "Work" }],
        })
        .to_string(),
    );
    let workspace = Workspace::guess(&file, &environment(home.path()), &Default::default());
    assert_eq!(
        workspace.settings.bool("go.useLanguageServer", "go"),
        Some(false)
    );
}

#[test]
fn extensions_resolve_to_their_newest_install_and_contribute_defaults() {
    let home = TempDir::new().unwrap();
    let root = home.path().join("extensions");
    for version in ["1.9.0", "1.10.0"] {
        write(
            &root.join(format!("acme.tool-{version}/package.json")),
            &json!({ "contributes": { "configuration": [{ "properties": {
                "tool.enable": { "default": version == "1.10.0" },
                "tool.path": { "type": "string" },
            }}]}})
            .to_string(),
        );
    }
    write(
        &root.join("extensions.json"),
        &json!([
            { "identifier": { "id": "Acme.Tool" }, "version": "1.9.0", "relativeLocation": "acme.tool-1.9.0" },
            { "identifier": { "id": "acme.tool" }, "version": "1.10.0", "relativeLocation": "acme.tool-1.10.0" },
            { "identifier": { "id": "gone.tool" }, "version": "1.0.0", "relativeLocation": "gone.tool-1.0.0" },
        ])
        .to_string(),
    );
    let extensions = Extensions::load(std::slice::from_ref(&root));
    assert_eq!(
        extensions.get("ACME.tool").unwrap().path,
        root.join("acme.tool-1.10.0")
    );
    assert!(extensions.get("gone.tool").is_none());
    assert_eq!(
        serde_json::Value::Object(extensions.defaults(&["acme.tool"])),
        json!({ "tool.enable": true })
    );
}

#[test]
fn only_file_uris_become_local_paths() {
    assert_eq!(local_path("file:///a%20b/c").unwrap(), Path::new("/a b/c"));
    assert_eq!(local_path("vscode-remote://ssh-remote%2Bhost/a"), None);
}
