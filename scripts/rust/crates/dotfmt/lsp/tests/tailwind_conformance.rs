//! LSP conformance for the `tailwindcss` language id.
//!
//! The existing server test module is private, so this new integration test
//! drives the real `dotfmt-lsp` binary over JSON-RPC (no Node at runtime).
//!
//! Run: `cargo test -p dotfmt-lsp --test tailwind_conformance`
//!
//! Covers the editor-facing contract: the `tailwindcss` language id, its
//! forced dialect, paste/formatText, and the native project status returned by
//! `dotfmt/explain`. No Node is involved.

#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{Value, json};

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    next_id: u64,
}

impl Lsp {
    fn start(root: &std::path::Path) -> Self {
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
        assert!(response.get("capabilities").is_some(), "{response:?}");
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
            .recv_timeout(Duration::from_secs(10))
            .expect("timed out waiting for LSP message")
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.recv();
            if message.get("id").and_then(Value::as_u64) == Some(id)
                && message.get("method").is_none()
            {
                if let Some(error) = message.get("error") {
                    panic!("{method} failed: {error}");
                }
                return message.get("result").cloned().unwrap_or(Value::Null);
            }
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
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

fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().expect("temp project");
    std::fs::write(
        root.path().join("dotfmt.dotfile"),
        "css {\n  tailwind_order = rust\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join("package.json"),
        "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
    )
    .unwrap();
    let globals = root.path().join("globals.css");
    std::fs::write(
        &globals,
        "@import \"tailwindcss\";\n@theme { --color-brand: oklch(0.62 0.19 259); }\n.card { @apply p-4 m-2 flex; }\n",
    )
    .unwrap();
    (root, globals)
}

#[test]
fn format_text_accepts_the_tailwindcss_language_id() {
    let (root, _globals) = project();
    let mut lsp = Lsp::start(root.path());
    let text = "@import \"tailwindcss\";\n@theme{--color-brand:oklch(0.62 0.19 259)}\n.card{@apply p-4 m-2 flex;}\n";
    let formatted = lsp.request(
        "dotfmt/formatText",
        json!({ "text": text, "languageId": "tailwindcss" }),
    );
    let formatted = formatted.as_str().expect("formatText string");
    assert!(
        formatted.contains("@import \"tailwindcss\";"),
        "{formatted}"
    );
    assert!(
        formatted.contains("@theme {\n  --color-brand: oklch(0.62 0.19 259);\n}"),
        "{formatted}"
    );
    assert!(formatted.contains(".card {"), "{formatted}");
    let apply = formatted.split("@apply ").nth(1).unwrap_or_default();
    let apply = apply.split(';').next().unwrap_or_default();
    for class in ["p-4", "m-2", "flex"] {
        assert!(
            apply.split_ascii_whitespace().any(|item| item == class),
            "{apply:?}"
        );
    }

    // The alias must behave identically.
    let aliased = lsp.request(
        "dotfmt/formatText",
        json!({ "text": text, "languageId": "tailwind" }),
    );
    assert_eq!(aliased.as_str(), Some(formatted));
}

#[test]
fn explain_reports_the_detected_tailwindcss_dialect() {
    let (root, globals) = project();
    let mut lsp = Lsp::start(root.path());
    let uri = format!("file://{}", globals.display());
    let text = std::fs::read_to_string(&globals).unwrap();
    lsp.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": uri,
                "languageId": "tailwindcss",
                "version": 1,
                "text": text
            }
        }),
    );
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
    assert_eq!(
        explanation["tailwind"]["stylesheet"],
        json!(globals.display().to_string()),
        "{explanation:?}"
    );
    assert_eq!(
        explanation["tailwind"]["orderSource"],
        json!("builtin"),
        "tailwind_order = rust must report the built-in order: {explanation:?}"
    );
    assert!(
        explanation["tailwind"]["version"]
            .as_str()
            .is_some_and(|version| version.contains('4')),
        "{explanation:?}"
    );
    assert!(
        explanation["configs"]
            .as_array()
            .is_some_and(|configs| !configs.is_empty()),
        "{explanation:?}"
    );
}
