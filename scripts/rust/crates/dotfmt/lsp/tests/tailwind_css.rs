//! Independent LSP conformance for the `tailwindcss` language id.
//!
//! Drives the real `dotfmt-lsp` binary over JSON-RPC. The workspace contains a
//! v4 entry stylesheet with a deliberate missing import; all commands must
//! succeed without Node. Runs without Node, npm, or network access.
//!
//! Run: `cargo test -p dotfmt-lsp --test tailwind_css`

#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{Value, json};

const GLOBALS: &str = include_str!("fixtures/tailwind/globals.css");

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    next_id: u64,
    edits: Vec<Value>,
}

impl Lsp {
    fn start(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_dotfmt-lsp"))
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn dotfmt-lsp");
        let stdin = child.stdin.take().expect("lsp stdin");
        let stdout = child.stdout.take().expect("lsp stdout");
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || read_loop(stdout, sender));
        let root_uri = format!("file://{}", root.display());
        let mut lsp = Self {
            child,
            stdin,
            messages,
            next_id: 1,
            edits: Vec::new(),
        };
        let response = lsp.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": root_uri,
                "capabilities": {},
                "initializationOptions": { "trusted": true }
            }),
        );
        let capabilities = response
            .get("capabilities")
            .expect("initialize capabilities");
        let commands = capabilities["executeCommandProvider"]["commands"]
            .as_array()
            .unwrap_or_else(|| panic!("missing executeCommandProvider: {capabilities}"));
        assert!(
            commands
                .iter()
                .any(|command| command == "dotfmt.sortTailwind"),
            "dotfmt.sortTailwind is not advertised: {commands:?}"
        );
        lsp.notify("initialized", json!({}));
        lsp
    }

    fn send(&mut self, value: Value) {
        let body = serde_json::to_vec(&value).expect("serialize JSON-RPC");
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len()).expect("write header");
        self.stdin.write_all(&body).expect("write body");
        self.stdin.flush().expect("flush");
    }

    fn recv(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(20))
            .expect("timed out waiting for LSP message")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.recv();
            if let (Some(request_id), Some(server_method)) = (
                message.get("id").cloned(),
                message.get("method").and_then(Value::as_str),
            ) {
                if server_method == "workspace/applyEdit" {
                    if let Some(edit) = message.pointer("/params/edit").cloned() {
                        self.edits.push(edit);
                    }
                    self.send(json!({
                        "jsonrpc": "2.0",
                        "id": request_id,
                        "result": { "applied": true }
                    }));
                } else {
                    // Capability registration and progress requests are not
                    // under test; acknowledge them so the server can continue.
                    self.send(json!({ "jsonrpc": "2.0", "id": request_id, "result": null }));
                }
                continue;
            }
            if message.get("id").and_then(Value::as_u64) == Some(id)
                && message.get("method").is_none()
            {
                if let Some(error) = message.get("error") {
                    panic!("{method} failed: {error}");
                }
                return message.get("result").cloned().unwrap_or(Value::Null);
            }
            // Notifications (logs, diagnostics, progress) are ignored.
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn open(&mut self, uri: &str, language_id: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": 1,
                    "text": text
                }
            }),
        );
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_loop(stdout: ChildStdout, sender: mpsc::Sender<Value>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut content_length = None;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length:") {
                content_length = value.trim().parse::<usize>().ok();
            }
        }
        let Some(length) = content_length else {
            return;
        };
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let Ok(value) = serde_json::from_slice(&body) else {
            return;
        };
        if sender.send(value).is_err() {
            return;
        }
    }
}

fn project() -> (tempfile::TempDir, std::path::PathBuf, String) {
    let root = tempfile::tempdir().expect("temp project");
    std::fs::write(
        root.path().join("dotfmt.dotfile"),
        "css {\n  tailwind_order = rust\n}\n",
    )
    .expect("dotfmt.dotfile");
    let globals = root.path().join("globals.css");
    std::fs::write(&globals, GLOBALS).expect("globals.css");
    let uri = format!("file://{}", globals.display());
    (root, globals, uri)
}

fn apply_line(text: &str) -> &str {
    text.split("@apply ")
        .nth(1)
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
}

fn assert_apply_set(text: &str, classes: &[&str]) {
    let apply = apply_line(text);
    for &class in classes {
        assert!(
            apply.split_ascii_whitespace().any(|token| token == class),
            "missing {class:?} in @apply {apply:?}"
        );
    }
    assert_eq!(
        apply.split_ascii_whitespace().count(),
        classes.len(),
        "{apply:?}"
    );
}

#[test]
fn format_text_accepts_the_tailwindcss_language_id_and_alias() {
    let (root, _globals, _uri) = project();
    let mut lsp = Lsp::start(root.path());
    let formatted = lsp.request(
        "dotfmt/formatText",
        json!({ "text": GLOBALS, "languageId": "tailwindcss" }),
    );
    let formatted = formatted.as_str().expect("formatText string");
    for marker in [
        "@import \"tailwindcss\";",
        "@import \"tailwindcss/theme.css\" layer(theme) supports(display: flex) screen prefix(tw);",
        "@import \"./missing-theme.css\";",
        "@custom-variant dark (&:where(.dark, .dark *));",
        "@theme inline {",
        "@utility content-auto {",
        ".card {",
    ] {
        assert!(
            formatted.contains(marker),
            "missing {marker:?} in:\n{formatted}"
        );
    }
    assert_apply_set(
        formatted,
        &[
            "p-4",
            "m-2",
            "flex",
            "items-center",
            "bg-brand-500",
            "text-white",
        ],
    );

    let alias = lsp.request(
        "dotfmt/formatText",
        json!({ "text": GLOBALS, "languageId": "tailwind" }),
    );
    assert_eq!(alias.as_str(), Some(formatted));
}

#[test]
fn explain_and_status_report_the_tailwindcss_dialect() {
    let (root, _globals, uri) = project();
    let mut lsp = Lsp::start(root.path());
    lsp.open(&uri, "tailwindcss", GLOBALS);
    let explanation = lsp.request(
        "dotfmt/explain",
        json!({
            "textDocument": { "uri": uri },
            "languageId": "tailwindcss"
        }),
    );
    assert_eq!(explanation["language"], json!("css"), "{explanation:?}");
    assert_eq!(
        explanation["dialect"],
        json!("tailwindcss"),
        "{explanation:?}"
    );
    assert!(
        explanation["configs"]
            .as_array()
            .is_some_and(|configs| !configs.is_empty()),
        "{explanation:?}"
    );

    // `dotfmt.doctor` is the status payload the VS Code status item and doctor
    // command consume. It must stay healthy and include this workspace.
    let status = lsp.request("dotfmt/doctor", json!({}));
    assert_eq!(status["server"]["name"], json!("dotfmt-lsp"), "{status:?}");
    assert_eq!(status["trusted"], json!(true), "{status:?}");
    assert!(
        status["roots"]
            .as_array()
            .is_some_and(|roots| !roots.is_empty()),
        "{status:?}"
    );
}

#[test]
fn sort_tailwind_command_emits_a_sorted_workspace_edit() {
    let (root, _globals, uri) = project();
    let mut lsp = Lsp::start(root.path());
    let text = "@import \"tailwindcss\";\n.card { @apply p-4 m-2 flex; }\n";
    lsp.open(&uri, "tailwindcss", text);
    let response = lsp.request(
        "workspace/executeCommand",
        json!({
            "command": "dotfmt.sortTailwind",
            "arguments": [uri]
        }),
    );
    assert!(response.is_null() || response.is_object(), "{response:?}");
    assert!(!lsp.edits.is_empty(), "sortTailwind applied no edit");

    let new_text = lsp
        .edits
        .iter()
        .find_map(|edit| {
            edit.pointer("/changes").and_then(|changes| {
                changes
                    .as_object()
                    .and_then(|changes| changes.values().next())
                    .and_then(Value::as_array)
                    .and_then(|edits| edits.first())
                    .and_then(|edit| edit.get("newText"))
                    .and_then(Value::as_str)
            })
        })
        .or_else(|| {
            lsp.edits.iter().find_map(|edit| {
                edit.pointer("/documentChanges/0/edits/0/newText")
                    .and_then(Value::as_str)
            })
        })
        .expect("workspace edit newText");
    assert!(new_text.contains("@apply "), "{new_text}");
    assert_apply_set(new_text, &["p-4", "m-2", "flex"]);
    let m = apply_line(new_text).find("m-2").expect("m-2");
    let p = apply_line(new_text).find("p-4").expect("p-4");
    assert!(m < p, "m-2 must sort before p-4: {new_text}");
}
