#![forbid(unsafe_code)]

use std::thread::{self, JoinHandle};

use dot_code_server::{
    FILE_MARKDOWN, PACKAGE_MANAGER, PURGE_COMMENTS, REMOVE_UNUSED_IMPORTS, SELECT_BLOCK,
    SIBLING_FILE, TRANSFORM_CASE,
};
use dot_code_typescript::{CONVERT_TO_ARROW, CONVERT_TO_REGULAR, EXTRACT_INTERFACE, EXTRACT_TYPE};
use lsp_server::{Connection, Message, Notification, Request, RequestId};
use serde_json::{Value, json};

const URI: &str = "file:///project/test.tsx";

struct Client {
    connection: Connection,
    server: JoinHandle<()>,
    next: i32,
}

impl Client {
    fn start() -> (Self, Value) {
        let (connection, server) = Connection::memory();
        let server = thread::spawn(move || {
            dot_code_server::run(&server, dot_code_server::features()).expect("server runs");
        });
        let mut client = Self {
            connection,
            server,
            next: 0,
        };
        let initialized = client.request(
            "initialize",
            json!({ "capabilities": { "workspace": { "workspaceEdit": { "documentChanges": true } } } }),
        );
        client.notify("initialized", json!({}));
        (client, initialized)
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = RequestId::from(self.next);
        self.connection
            .sender
            .send(Request::new(id.clone(), method.into(), params).into())
            .expect("server is listening");
        for message in &self.connection.receiver {
            if let Message::Response(response) = message
                && response.id == id
            {
                return response
                    .response_result
                    .unwrap_or_else(|error| panic!("{method} failed: {error:?}"));
            }
        }
        panic!("server stopped before answering {method}");
    }

    fn notify(&self, method: &str, params: Value) {
        self.connection
            .sender
            .send(Notification::new(method.into(), params).into())
            .expect("server is listening");
    }

    fn open(&self, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": URI, "languageId": "typescriptreact", "version": 1, "text": text } }),
        );
    }

    fn code_actions(&mut self, line: u32, character: u32, only: &[&str]) -> Vec<Value> {
        let position = json!({ "line": line, "character": character });
        let actions = self.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": URI },
                "range": { "start": position, "end": position },
                "context": { "diagnostics": [], "only": only, "triggerKind": 1 },
            }),
        );
        serde_json::from_value(actions).expect("code action list")
    }

    fn stop(mut self) {
        self.request("shutdown", Value::Null);
        self.notify("exit", Value::Null);
        self.server.join().expect("server exits cleanly");
    }
}

fn edits(action: &Value) -> &Vec<Value> {
    action["edit"]["documentChanges"][0]["edits"]
        .as_array()
        .expect("versioned edits")
}

#[test]
fn initialize_advertises_incremental_sync_and_every_feature_kind() {
    let (client, initialized) = Client::start();
    let capabilities = &initialized["capabilities"];
    assert_eq!(capabilities["textDocumentSync"], 2);
    let kinds = capabilities["codeActionProvider"]["codeActionKinds"]
        .as_array()
        .expect("kinds");
    assert!(kinds.contains(&json!(EXTRACT_INTERFACE)));
    assert_eq!(initialized["serverInfo"]["name"], "dot-code-server");
    client.stop();
}

#[test]
fn edits_and_rename_positions_are_utf16_after_incremental_changes() {
    let (mut client, _) = Client::start();
    client.open("function f(v: { a: string }) {}\n");
    client.notify(
        "textDocument/didChange",
        json!({
            "textDocument": { "uri": URI, "version": 2 },
            "contentChanges": [{
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
                "text": "/* 😀 */ ",
            }],
        }),
    );
    let actions = client.code_actions(0, 9 + 20, &[EXTRACT_INTERFACE]);
    assert_eq!(actions.len(), 1);
    let action = &actions[0];
    assert_eq!(action["kind"], EXTRACT_INTERFACE);
    assert_eq!(
        action["edit"]["documentChanges"][0]["textDocument"]["version"],
        2
    );
    let edits = edits(action);
    assert_eq!(
        edits[0]["range"]["start"],
        json!({ "line": 0, "character": 0 })
    );
    assert_eq!(
        edits[1]["range"],
        json!({ "start": { "line": 0, "character": 23 }, "end": { "line": 0, "character": 36 } })
    );
    assert_eq!(edits[1]["newText"], "Props");
    assert_eq!(
        action["command"]["command"],
        dot_code_server::RENAME_COMMAND
    );
    assert_eq!(
        action["command"]["arguments"],
        json!([URI, { "line": 0, "character": 10 }])
    );
    client.stop();
}

#[test]
fn configuration_changes_reach_the_features() {
    let (mut client, _) = Client::start();
    client.notify(
        "workspace/didChangeConfiguration",
        json!({ "settings": { "dotCode": { "typescript": { "extract": { "name": "${name}Props", "rename": false } } } } }),
    );
    client.open("function Card(v: { a: string }) {}\n");
    let actions = client.code_actions(0, 20, &[EXTRACT_TYPE]);
    assert_eq!(actions.len(), 1);
    assert!(
        edits(&actions[0])[0]["newText"]
            .as_str()
            .is_some_and(|text| text.starts_with("type CardProps = "))
    );
    assert_eq!(actions[0].get("command"), None);
    client.stop();
}

#[test]
fn the_function_toggle_kind_reaches_both_conversions() {
    let toggle = "refactor.rewrite.function.dotCode";
    let (mut client, _) = Client::start();
    client
        .open("const add = (a: number) => a + 1;\nfunction sub(a: number) {\n  return a - 1;\n}\n");
    let regular = client.code_actions(0, 8, &[toggle]);
    assert_eq!(regular.len(), 1);
    assert_eq!(regular[0]["kind"], CONVERT_TO_REGULAR);
    let replaced = edits(&regular[0]);
    assert_eq!(
        replaced[0]["range"],
        json!({ "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 33 } })
    );
    assert_eq!(
        replaced[0]["newText"],
        "function add(a: number) {\n  return a + 1;\n}"
    );
    let arrow = client.code_actions(2, 4, &[toggle]);
    assert_eq!(arrow.len(), 1);
    assert_eq!(arrow[0]["kind"], CONVERT_TO_ARROW);
    assert_eq!(
        edits(&arrow[0])[0]["newText"],
        "const sub = (a: number) => a - 1;"
    );
    client.stop();
}

#[test]
fn unrelated_kinds_and_languages_get_nothing() {
    let (mut client, _) = Client::start();
    client.open("function f(v: { a: string }) {}\n");
    assert!(client.code_actions(0, 20, &["quickfix"]).is_empty());
    client.notify(
        "textDocument/didOpen",
        json!({ "textDocument": { "uri": "file:///project/notes.md", "languageId": "markdown", "version": 1, "text": "{ a: string }" } }),
    );
    let position = json!({ "line": 0, "character": 3 });
    let actions = client.request(
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": "file:///project/notes.md" },
            "range": { "start": position, "end": position },
            "context": { "diagnostics": [] },
        }),
    );
    assert_eq!(actions, json!([]));
    client.stop();
}

#[test]
fn workspace_requests_resolve_siblings_and_package_managers() {
    let root = testkit::tree(&["bun.lock", "package.json={}", "src/a.ts", "src/b.ts"]);
    let at = |path: &str| root.path().join(path).display().to_string();
    let project = root.path().display().to_string();
    let (mut client, _) = Client::start();
    let next = client.request(
        SIBLING_FILE,
        json!({ "path": at("src/b.ts"), "offset": 1, "root": project, "locale": "en" }),
    );
    assert_eq!(next, json!(at("src/a.ts")));
    let plan = client.request(PACKAGE_MANAGER, json!({ "path": at("src") }));
    assert_eq!(
        plan,
        json!({ "cwd": project, "command": ["bun", "install"] })
    );
    client.stop();
}

#[test]
fn transform_case_remembers_words_between_requests() {
    let (mut client, _) = Client::start();
    let lowered = client.request(
        TRANSFORM_CASE,
        json!({ "case": "lower", "targets": [{ "scope": "cursor", "before": "rename someThing", "after": ".ts" }] }),
    );
    assert_eq!(
        lowered,
        json!([{ "text": "something", "before": 9, "after": 0 }])
    );
    let pascal = client.request(
        TRANSFORM_CASE,
        json!({ "case": "pascal", "targets": [{ "scope": "selection", "text": "something" }] }),
    );
    assert_eq!(
        pascal,
        json!([{ "text": "SomeThing", "before": 0, "after": 0 }])
    );
    client.stop();
}

#[test]
fn file_markdown_renders_the_text_under_its_workspace_path() {
    let (mut client, _) = Client::start();
    let markdown = client.request(
        FILE_MARKDOWN,
        json!({ "path": "/project/src/a.ts", "root": "/project", "text": "let a = 1;\n" }),
    );
    assert_eq!(
        markdown,
        json!("---\n## **src/a.ts:**\n```ts\nlet a = 1;\n```\n---\n\n")
    );
    client.stop();
}

#[test]
fn purge_comments_returns_utf16_edits_or_why_it_skipped() {
    let (mut client, _) = Client::start();
    let purged = client.request(
        PURGE_COMMENTS,
        json!({ "path": "/project/a.rs", "text": "// gone\nlet å = 1; // gone\nlet b = 2;\n" }),
    );
    let range = |start: [u32; 2], end: [u32; 2]| {
        json!({
            "start": { "line": start[0], "character": start[1] },
            "end": { "line": end[0], "character": end[1] },
        })
    };
    assert_eq!(
        purged,
        json!({ "edits": [
            { "range": range([0, 0], [1, 0]), "newText": "" },
            { "range": range([1, 10], [1, 18]), "newText": "" },
        ] })
    );
    let skipped = client.request(
        PURGE_COMMENTS,
        json!({ "path": "/project/notes.txt", "text": "# title\n" }),
    );
    assert_eq!(
        skipped,
        json!({ "edits": [], "skipped": "not a file type doc-purge reads" })
    );
    client.stop();
}

#[test]
fn remove_unused_imports_returns_utf16_edits_or_why_it_skipped() {
    let (mut client, _) = Client::start();
    let range = |start: [u32; 2], end: [u32; 2]| {
        json!({
            "start": { "line": start[0], "character": start[1] },
            "end": { "line": end[0], "character": end[1] },
        })
    };
    let removed = client.request(
        REMOVE_UNUSED_IMPORTS,
        json!({
            "path": "/project/a.tsx",
            "language": "typescriptreact",
            "text": "import { å, b } from \"x\";\nimport c from \"c\";\nb();\n",
        }),
    );
    assert_eq!(
        removed,
        json!({ "edits": [
            { "range": range([0, 9], [0, 12]), "newText": "" },
            { "range": range([1, 0], [2, 0]), "newText": "" },
        ] })
    );
    let lua = client.request(
        REMOVE_UNUSED_IMPORTS,
        json!({ "path": "/project/a.lua", "language": "lua", "text": "local a = require \"a\"\n" }),
    );
    assert_eq!(
        lua,
        json!({ "edits": [{ "range": range([0, 0], [1, 0]), "newText": "" }] })
    );
    for (language, text, reason) in [
        ("python", "import os\n", "unsupported language"),
        ("lua", "local a = (\n", "syntax error"),
    ] {
        let skipped = client.request(
            REMOVE_UNUSED_IMPORTS,
            json!({ "path": "/project/a", "language": language, "text": text }),
        );
        assert_eq!(skipped, json!({ "edits": [], "skipped": reason }));
    }
    client.stop();
}

#[test]
fn select_block_returns_one_utf16_range_per_selection() {
    let (mut client, _) = Client::start();
    let position = |line: u32, character: u32| json!({ "line": line, "character": character });
    let cursor = |line: u32, character: u32| json!({ "start": position(line, character), "end": position(line, character) });
    let range = |start: [u32; 2], end: [u32; 2]| json!({ "start": position(start[0], start[1]), "end": position(end[0], end[1]) });
    let script = client.request(
        SELECT_BLOCK,
        json!({
            "path": "/project/a.tsx",
            "language": "typescriptreact",
            "text": "const å = (\n  <b>{c}</b>\n);\nd;\n",
            "selections": [cursor(1, 6), cursor(1, 3), cursor(3, 1), cursor(1, 8), cursor(1, 12)],
        }),
    );
    assert_eq!(
        script,
        json!({ "ranges": [
            range([1, 5], [1, 8]),
            range([1, 2], [1, 12]),
            null,
            range([1, 5], [1, 8]),
            range([1, 2], [1, 12]),
        ] })
    );
    let grown = client.request(
        SELECT_BLOCK,
        json!({
            "path": "/project/a.tsx",
            "language": "typescriptreact",
            "text": "const å = (\n  <b>{c}</b>\n);\nd;\n",
            "selections": [range([1, 2], [1, 12])],
        }),
    );
    assert_eq!(grown, json!({ "ranges": [range([0, 0], [2, 2])] }));
    client.stop();
}

#[test]
fn select_block_matches_plain_brackets_outside_script_languages() {
    let (mut client, _) = Client::start();
    let position = |line: u32, character: u32| json!({ "line": line, "character": character });
    let cursor = |line: u32, character: u32| json!({ "start": position(line, character), "end": position(line, character) });
    let range = |start: [u32; 2], end: [u32; 2]| json!({ "start": position(start[0], start[1]), "end": position(end[0], end[1]) });
    let mut select = |path: &str, language: &str, text: &str, selections: Value| {
        client.request(
            SELECT_BLOCK,
            json!({ "path": path, "language": language, "text": text, "selections": selections }),
        )
    };
    let rust = "fn å() {\n    // )\n    g(\"(\", [1]);\n}\n";
    assert_eq!(
        select(
            "/project/a.rs",
            "rust",
            rust,
            json!([
                cursor(2, 8),
                cursor(2, 13),
                cursor(1, 8),
                cursor(0, 2),
                cursor(2, 14),
                cursor(2, 11),
                cursor(2, 16),
            ])
        ),
        json!({ "ranges": [
            range([2, 5], [2, 15]),
            range([2, 11], [2, 14]),
            range([0, 7], [3, 1]),
            null,
            range([2, 11], [2, 14]),
            range([2, 5], [2, 15]),
            range([0, 7], [3, 1]),
        ] })
    );
    assert_eq!(
        select(
            "/project/a.rs",
            "rust",
            rust,
            json!([range([2, 5], [2, 15])])
        ),
        json!({ "ranges": [range([0, 7], [3, 1])] })
    );
    assert_eq!(
        select(
            "Untitled-1",
            "python",
            "a = [  # ]\n    1,\n]\n",
            json!([cursor(1, 4)])
        ),
        json!({ "ranges": [range([0, 4], [2, 1])] })
    );
    assert_eq!(
        select(
            "/project/notes.txt",
            "plaintext",
            "a (b) c\n",
            json!([cursor(0, 4)])
        ),
        json!({ "ranges": [range([0, 2], [0, 5])] })
    );
    assert_eq!(
        select(
            "/project/a.ts",
            "typescript",
            "if (a) {\n  f([b]\n",
            json!([cursor(1, 6)])
        ),
        json!({ "ranges": [range([1, 4], [1, 7])] })
    );
    assert_eq!(
        select("/project/a.rs", "rust", "f(a)\n", json!([cursor(9, 0)])),
        json!({ "ranges": [] })
    );
    client.stop();
}
