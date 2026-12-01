#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use tempfile::TempDir;
use testkit::{Bin, stderr, stdout};

fn server(args: &[&str]) -> Bin {
    Bin::new(env!("CARGO_BIN_EXE_dot-code-server"))
        .args(args)
        .plain()
}

#[test]
fn the_long_version_flag_reports_the_crate_version() {
    let output = server(&["--version"]).output();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        stdout(&output).trim(),
        format!("dot-code-server {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn the_short_version_flag_matches_the_long_one() {
    assert_eq!(
        stdout(&server(&["-v"]).output()),
        stdout(&server(&["--version"]).output())
    );
}

#[test]
fn the_completions_flag_answers_for_this_tool() {
    let output = server(&["--completions", "zsh"]).output();
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout(&output).contains("#compdef dot-code-server"),
        "{output:?}"
    );
}

#[test]
fn the_command_dump_describes_the_parser() {
    let dump: Value = serde_json::from_str(&stdout(&server(&["--command-dump"]).output())).unwrap();
    assert_eq!(dump["version"], 1);
    assert_eq!(dump["command"]["path"], json!(["dot-code-server"]));
    let params = dump["command"]["params"].as_array().unwrap();
    assert!(
        params
            .iter()
            .any(|param| param["opts"] == json!(["-v", "--version"]))
    );
}

fn frame(message: Value) -> String {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

#[test]
fn the_stdio_flag_lsp_clients_pass_serves_a_session() {
    let session: String = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }),
        json!({ "jsonrpc": "2.0", "method": "exit" }),
    ]
    .into_iter()
    .map(frame)
    .collect();
    let output = server(&["--stdio"]).stdin(&session).output();
    assert!(output.status.success(), "{output:?}");
    assert!(stdout(&output).contains("\"serverInfo\""), "{output:?}");
}

#[test]
fn an_unknown_flag_is_a_usage_error() {
    assert_eq!(server(&["--nowhere"]).output().status.code(), Some(2));
}

fn project() -> TempDir {
    let home = TempDir::new().unwrap();
    fs::create_dir_all(home.path().join("repo/.git")).unwrap();
    fs::create_dir_all(home.path().join("repo/src")).unwrap();
    fs::write(home.path().join("repo/src/a.txt"), "hello\n").unwrap();
    home
}

fn markdown(home: &Path, args: &[&str]) -> Bin {
    server(&[&["markdown"], args].concat())
        .current_dir(home.join("repo"))
        .env("HOME", home)
        .env("TMPDIR", home)
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("XDG_CONFIG_HOME")
}

#[test]
fn markdown_prints_the_file_under_its_project_path() {
    let home = project();
    let output = markdown(home.path(), &["src/a.txt"]).output();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        stdout(&output),
        "---\n## **src/a.txt:**\n```txt\nhello\n```\n---\n\n"
    );
}

#[test]
fn markdown_with_errors_and_no_tools_matches_the_plain_output() {
    let home = project();
    let plain = markdown(home.path(), &["src/a.txt"]).output();
    let errors = markdown(home.path(), &["--error", "src/a.txt"]).output();
    assert!(errors.status.success(), "{errors:?}");
    assert_eq!(stdout(&errors), stdout(&plain));
    assert_eq!(stderr(&errors), "");
}

#[test]
fn markdown_of_a_missing_file_fails() {
    let home = project();
    let output = markdown(home.path(), &["-e", "src/gone.txt"]).output();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("src/gone.txt: file not found"),
        "{output:?}"
    );
}
