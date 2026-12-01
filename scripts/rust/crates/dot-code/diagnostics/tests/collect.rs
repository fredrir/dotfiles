#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dot_code_diagnostics::{Environment, collect};
use dot_code_workspace::snippet::Severity;
use serde_json::{Value, json};
use tempfile::TempDir;

const TIMEOUT: Duration = Duration::from_secs(5);

fn environment(home: &Path) -> Environment {
    Environment {
        home: home.to_path_buf(),
        user: home.join("user"),
        machine: None,
        extensions: Vec::new(),
        runtime: home.join("run"),
        path: None,
    }
}

fn socket(home: &Path, name: &str) -> PathBuf {
    let directory = home.join("run/dot-code");
    fs::create_dir_all(&directory).unwrap();
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
    directory.join(format!("{name}.sock"))
}

fn window(socket: &Path, replies: Vec<(&'static str, Value)>) -> JoinHandle<Vec<Value>> {
    let listener = UnixListener::bind(socket).unwrap();
    thread::spawn(move || {
        let mut requests = Vec::new();
        for (method, reply) in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], method);
            requests.push(request);
            writeln!(&stream, "{reply}").unwrap();
        }
        requests
    })
}

fn file(home: &Path) -> PathBuf {
    let file = home.join("repo/src/a.ts");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::create_dir_all(home.join("repo/.git")).unwrap();
    fs::write(&file, "let a = 1;\n").unwrap();
    file
}

#[test]
fn the_window_showing_the_file_answers_with_its_diagnostics() {
    let home = TempDir::new().unwrap();
    let file = file(home.path());
    let elsewhere = window(
        &socket(home.path(), "1"),
        vec![("owner", json!({ "root": "/", "open": false }))],
    );
    let showing = window(
        &socket(home.path(), "2"),
        vec![
            ("owner", json!({ "root": "/repo", "open": true })),
            (
                "diagnostics",
                json!({
                    "root": "/repo",
                    "text": "unsaved\n",
                    "diagnostics": [{
                        "severity": "error",
                        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                        "message": "bad",
                        "hover": ["```ts\nlet a\n```"],
                    }],
                }),
            ),
        ],
    );
    let report = collect(&file, &environment(home.path()), TIMEOUT).unwrap();
    assert_eq!(report.text, "unsaved\n");
    assert_eq!(report.root.as_deref(), Some(Path::new("/repo")));
    assert_eq!(report.diagnostics[0].severity, Severity::Error);
    assert_eq!(report.diagnostics[0].hover, ["```ts\nlet a\n```"]);
    assert!(report.warnings.is_empty());
    assert_eq!(elsewhere.join().unwrap().len(), 1);
    assert_eq!(showing.join().unwrap()[1]["path"], json!(file));
}

#[test]
fn without_an_owning_window_the_file_is_read_headless() {
    let home = TempDir::new().unwrap();
    let file = file(home.path());
    let stale = socket(home.path(), "3");
    drop(UnixListener::bind(&stale).unwrap());
    let unrelated = window(
        &socket(home.path(), "4"),
        vec![("owner", json!({ "root": null, "open": false }))],
    );
    let report = collect(&file, &environment(home.path()), TIMEOUT).unwrap();
    assert_eq!(report.text, "let a = 1;\n");
    assert_eq!(report.root, Some(home.path().join("repo")));
    assert!(report.diagnostics.is_empty());
    assert!(!stale.exists());
    unrelated.join().unwrap();
}

#[test]
fn a_window_error_is_reported_and_headless_takes_over() {
    let home = TempDir::new().unwrap();
    let file = file(home.path());
    let failing = window(
        &socket(home.path(), "5"),
        vec![
            ("owner", json!({ "root": "/repo", "open": false })),
            ("diagnostics", json!({ "error": "boom" })),
        ],
    );
    let report = collect(&file, &environment(home.path()), TIMEOUT).unwrap();
    assert_eq!(report.warnings, ["vscode: boom"]);
    assert_eq!(report.text, "let a = 1;\n");
    failing.join().unwrap();
}

#[test]
fn sockets_in_a_directory_others_can_reach_are_ignored() {
    let home = TempDir::new().unwrap();
    let file = file(home.path());
    let shared = socket(home.path(), "6");
    fs::set_permissions(shared.parent().unwrap(), fs::Permissions::from_mode(0o777)).unwrap();
    let _listener = UnixListener::bind(&shared).unwrap();
    let report = collect(&file, &environment(home.path()), TIMEOUT).unwrap();
    assert_eq!(report.text, "let a = 1;\n");
    assert!(report.warnings.is_empty());
}
