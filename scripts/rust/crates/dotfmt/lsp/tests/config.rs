#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use serde_json::{Value, json};

const EXAMPLE: &str = include_str!("../../../../../../shared/tools/dotfmt.example.dotfile");

struct Lsp {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    next_id: u64,
    capabilities: Value,
    backlog: VecDeque<Value>,
    registrations: Vec<Value>,
}

impl Lsp {
    fn start(root: &Path) -> Self {
        Self::start_with(root, json!({}), json!({}))
    }

    fn start_with(root: &Path, capabilities: Value, mut options: Value) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_dotfmt-lsp"))
            .current_dir(root)
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn dotfmt-lsp");
        let stdin = child.stdin.take().expect("lsp stdin");
        let stdout = child.stdout.take().expect("lsp stdout");
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || read_loop(stdout, sender));
        let mut lsp = Self {
            child,
            stdin,
            messages,
            next_id: 1,
            capabilities: Value::Null,
            backlog: VecDeque::new(),
            registrations: Vec::new(),
        };
        options["trusted"] = json!(true);
        options["globalConfig"] = json!(root.join("global").join("dotfmt.dotfile"));
        let response = lsp.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": file_uri(root),
                "capabilities": capabilities,
                "initializationOptions": options,
            }),
        );
        lsp.capabilities = response["capabilities"].clone();
        lsp.notify("initialized", json!({}));
        lsp
    }

    fn send(&mut self, value: Value) {
        let body = serde_json::to_vec(&value).expect("serialize JSON-RPC");
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len()).expect("write header");
        self.stdin.write_all(&body).expect("write body");
        self.stdin.flush().expect("flush");
    }

    fn receive(&mut self) -> Value {
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(20))
                .expect("timed out waiting for LSP message");
            let Some(method) = message.get("method").and_then(Value::as_str) else {
                return message;
            };
            let Some(id) = message.get("id").cloned() else {
                return message;
            };
            if method == "client/registerCapability" {
                let registrations = message["params"]["registrations"].as_array().cloned();
                self.registrations.extend(registrations.unwrap_or_default());
            }
            self.send(json!({ "jsonrpc": "2.0", "id": id, "result": null }));
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let message = self.receive();
            if message.get("id").and_then(Value::as_u64) != Some(id) {
                self.backlog.push_back(message);
                continue;
            }
            if let Some(error) = message.get("error") {
                panic!("{method} failed: {error}");
            }
            return message.get("result").cloned().unwrap_or(Value::Null);
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn open(&mut self, path: &Path, language_id: &str, text: &str) -> String {
        let uri = file_uri(path);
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
        uri
    }

    fn change(&mut self, uri: &str, version: i32, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }),
        );
    }

    fn diagnostics(&mut self, uri: &str, version: i32) -> Vec<Value> {
        loop {
            let message = match self.backlog.pop_front() {
                Some(message) => message,
                None => self.receive(),
            };
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == uri
                && message["params"]["version"] == version
            {
                return message["params"]["diagnostics"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
            }
        }
    }

    fn completion(&mut self, uri: &str, text: &str, marker: &str) -> Value {
        self.completion_with(uri, text, marker, json!({ "triggerKind": 1 }))
    }

    fn completion_with(&mut self, uri: &str, text: &str, marker: &str, context: Value) -> Value {
        self.request(
            "textDocument/completion",
            json!({
                "textDocument": { "uri": uri },
                "position": position(text, marker),
                "context": context,
            }),
        )
    }

    fn hover(&mut self, uri: &str, text: &str, marker: &str) -> Value {
        self.request(
            "textDocument/hover",
            json!({
                "textDocument": { "uri": uri },
                "position": position(text, marker),
            }),
        )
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

fn file_uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

fn project() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().expect("temp project");
    let path = std::fs::canonicalize(root.path()).expect("canonical root");
    (root, path)
}

fn position(text: &str, marker: &str) -> Value {
    let offset = text.find(marker).expect("marker in text") + marker.len();
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or("")
        .encode_utf16()
        .count();
    json!({ "line": line, "character": column })
}

fn range(text: &str, needle: &str) -> Value {
    head(text, needle, needle.len())
}

fn head(text: &str, needle: &str, length: usize) -> Value {
    let start = text.find(needle).expect("needle in text");
    let locate = |offset: usize| {
        let before = &text[..offset];
        json!({
            "line": before.matches('\n').count(),
            "character": before.rsplit('\n').next().unwrap_or("").encode_utf16().count(),
        })
    };
    json!({ "start": locate(start), "end": locate(start + length) })
}

fn labels(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .expect("completion items")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect()
}

fn item<'a>(items: &'a Value, label: &str) -> &'a Value {
    items
        .as_array()
        .expect("completion items")
        .iter()
        .find(|item| item["label"] == label)
        .unwrap_or_else(|| panic!("no {label} in {:?}", labels(items)))
}

fn messages(diagnostics: &[Value]) -> Vec<&str> {
    diagnostics
        .iter()
        .filter_map(|diagnostic| diagnostic["message"].as_str())
        .collect()
}

fn diagnostic<'a>(diagnostics: &'a [Value], fragment: &str) -> &'a Value {
    diagnostics
        .iter()
        .find(|diagnostic| {
            diagnostic["message"]
                .as_str()
                .is_some_and(|message| message.contains(fragment))
        })
        .unwrap_or_else(|| panic!("no {fragment:?} in {:?}", messages(diagnostics)))
}

const DYNAMIC: &str = r#"{
  "textDocument": {
    "completion": { "dynamicRegistration": true, "completionItem": { "snippetSupport": true } },
    "hover": { "dynamicRegistration": true },
    "documentSymbol": { "dynamicRegistration": true, "hierarchicalDocumentSymbolSupport": true },
    "foldingRange": { "dynamicRegistration": true }
  }
}"#;

fn editor() -> Value {
    serde_json::from_str(DYNAMIC).expect("client capabilities")
}

#[test]
fn features_register_for_config_documents_only() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    for provider in [
        "completionProvider",
        "hoverProvider",
        "documentSymbolProvider",
        "foldingRangeProvider",
    ] {
        assert!(lsp.capabilities.get(provider).is_none(), "{provider}");
    }
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", "");
    lsp.diagnostics(&uri, 1);
    let methods: Vec<&str> = lsp
        .registrations
        .iter()
        .filter(|registration| {
            registration["registerOptions"]["documentSelector"][0]["language"] == "dotfmt"
        })
        .filter_map(|registration| registration["method"].as_str())
        .collect();
    assert_eq!(
        methods,
        [
            "textDocument/completion",
            "textDocument/hover",
            "textDocument/documentSymbol",
            "textDocument/foldingRange"
        ]
    );
}

#[test]
fn features_are_static_without_dynamic_registration() {
    let (_root, path) = project();
    let mut lsp = Lsp::start(&path);
    assert_eq!(
        lsp.capabilities["completionProvider"]["triggerCharacters"],
        json!(["=", " "])
    );
    assert_eq!(lsp.capabilities["hoverProvider"], true);
    let text = "width = 1\n";
    let uri = lsp.open(&path.join("profile.dotfile"), "dotfile", text);
    assert_eq!(lsp.completion(&uri, text, "wid"), Value::Null);
    assert_eq!(lsp.hover(&uri, text, "wid"), Value::Null);
    let document = json!({ "textDocument": { "uri": uri } });
    assert_eq!(
        lsp.request("textDocument/documentSymbol", document.clone()),
        Value::Null
    );
    assert_eq!(
        lsp.request("textDocument/foldingRange", document),
        Value::Null
    );
}

#[test]
fn top_level_completes_undeclared_blocks() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    let text = "toml {\n}\n\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let items = lsp.completion(&uri, text, "}\n\n");
    let found = labels(&items);
    assert!(found.contains(&"global"), "{found:?}");
    assert!(found.contains(&"yaml"), "{found:?}");
    assert!(found.contains(&"excluded_files"), "{found:?}");
    assert!(!found.contains(&"toml"), "{found:?}");
    let yaml = item(&items, "yaml");
    assert_eq!(yaml["textEdit"]["newText"], "yaml {\n\t$0\n}");
    assert_eq!(yaml["insertTextFormat"], 2);
    assert_eq!(item(&items, "global")["textEdit"]["newText"], "{\n\t$0\n}");
}

#[test]
fn block_completes_its_own_unset_keys() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    let text = "{\n  \n}\n\ntoml {\n  width = 100\n  al\n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "properties", text);
    let items = lsp.completion(&uri, text, "  al");
    let found = labels(&items);
    assert!(found.contains(&"align_entries"), "{found:?}");
    assert!(found.contains(&"enabled"), "{found:?}");
    assert!(found.contains(&"included_files"), "{found:?}");
    assert!(!found.contains(&"width"), "{found:?}");
    assert!(!found.contains(&"call_parentheses"), "{found:?}");
    assert!(!found.contains(&"included_languages"), "{found:?}");
    let entry = item(&items, "align_entries");
    assert_eq!(
        entry["textEdit"]["newText"],
        "align_entries = ${1|true,false|}"
    );
    assert_eq!(entry["textEdit"]["range"], head(text, "al\n}", 2));
    assert!(
        entry["documentation"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("Align")),
        "{entry}"
    );
    let global = lsp.completion(&uri, text, "{\n  ");
    let found = labels(&global);
    assert!(found.contains(&"quote_style"), "{found:?}");
    assert!(found.contains(&"included_languages"), "{found:?}");
    assert!(!found.contains(&"enabled"), "{found:?}");
    assert_eq!(
        item(&global, "quote_style")["textEdit"]["newText"],
        "quote_style = ${1|double,single,auto,auto-prefer-double,auto-prefer-single|}"
    );
    assert_eq!(item(&global, "width")["textEdit"]["newText"], "width = $1");
    assert_eq!(
        item(&global, "included_languages")["textEdit"]["newText"],
        "included_languages {\n\t$0\n}"
    );
}

#[test]
fn values_complete_from_the_option() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    let text = "{\n  included_languages {\n    latex\n    ma\n  }\n}\nlua {\n  quote_style = au\n  enabled =\n  indent = \n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let items = lsp.completion(&uri, text, "quote_style = au");
    assert_eq!(
        labels(&items),
        [
            "auto-prefer-double",
            "auto",
            "auto-prefer-single",
            "force-double",
            "double",
            "force-single",
            "single"
        ]
    );
    let preferred = item(&items, "auto-prefer-double");
    assert_eq!(preferred["detail"], "default");
    assert_eq!(preferred["textEdit"]["range"], head(text, "au\n", 2));
    let trigger = json!({ "triggerKind": 2, "triggerCharacter": "=" });
    let items = lsp.completion_with(&uri, text, "enabled =", trigger);
    assert_eq!(labels(&items), ["true", "false"]);
    let items = lsp.completion(&uri, text, "indent = ");
    assert_eq!(labels(&items), ["2"]);
    let items = lsp.completion(&uri, text, "latex\n    ma");
    let found = labels(&items);
    assert!(found.contains(&"markdown"), "{found:?}");
    assert!(!found.contains(&"latex"), "{found:?}");
    assert_eq!(
        item(&items, "markdown")["textEdit"]["range"],
        head(text, "ma\n", 2)
    );
}

#[test]
fn nothing_completes_in_comments_patterns_or_on_stray_triggers() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    let text = "toml {\n  # wid\n  excluded_files {\n    ven\n  }\n  width = 80 \n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    assert_eq!(lsp.completion(&uri, text, "# wid"), json!([]));
    assert_eq!(lsp.completion(&uri, text, "    ven"), json!([]));
    let space = json!({ "triggerKind": 2, "triggerCharacter": " " });
    assert_eq!(
        lsp.completion_with(&uri, text, "width = 80 ", space.clone()),
        json!([])
    );
    assert_eq!(
        lsp.completion_with(&uri, text, "toml {\n ", space),
        json!([])
    );
}

#[test]
fn every_problem_is_reported_with_its_range() {
    let (_root, path) = project();
    let mut lsp = Lsp::start(&path);
    let text = "{\n  widht = 100\n  quote_style = dubble\n  included_languages {\n    latex\n    markdwn\n  }\n}\n\ntoml {\n  indent = 99\n  line_endings = unixx\n  unknown_key = 1\n  width = 80\n  width = 90\n  enabled = yes\n}\n\ntomll {\n}\n\ntoml {\n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let diagnostics = lsp.diagnostics(&uri, 1);
    let expected = [
        ("unknown global setting 'widht'", "widht"),
        ("quote_style must be double, single, auto", "dubble"),
        ("unknown language 'markdwn'", "markdwn"),
        ("indent must be between 1 and 16, not 99", "99"),
        ("line_endings must be unix, windows, not unixx", "unixx"),
        ("unknown setting: unknown_key", "unknown_key"),
        ("duplicate setting 'width'", "width = 90"),
        ("enabled must be true or false", "yes"),
        ("unknown language 'tomll'", "tomll"),
        ("duplicate toml block", "toml {\n}\n"),
    ];
    assert_eq!(
        diagnostics.len(),
        expected.len(),
        "{:?}",
        messages(&diagnostics)
    );
    for (message, needle) in expected {
        let found = diagnostic(&diagnostics, message);
        let wanted = range(text, needle);
        assert_eq!(found["range"]["start"], wanted["start"], "{message}");
        assert_eq!(found["severity"], 1, "{message}");
        assert_eq!(found["source"], "dotfmt", "{message}");
    }
    let fixed = "toml {\n  indent = 4\n}\n";
    lsp.change(&uri, 2, fixed);
    assert_eq!(lsp.diagnostics(&uri, 2), Vec::<Value>::new());
}

#[test]
fn the_shipped_example_is_clean() {
    let (_root, path) = project();
    let mut lsp = Lsp::start(&path);
    let uri = lsp.open(&path.join("dotfmt.example.dotfile"), "dotfile", EXAMPLE);
    let diagnostics = lsp.diagnostics(&uri, 1);
    assert!(diagnostics.is_empty(), "{:?}", messages(&diagnostics));
}

#[test]
fn syntax_errors_are_reported_where_they_are() {
    let (_root, path) = project();
    let mut lsp = Lsp::start(&path);
    let text = "stray\ntoml {\n  width\n  final_newline = \"yes\n  indent = \n  nested {\n  }\n}\nyaml {\n  width = 80\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let diagnostics = lsp.diagnostics(&uri, 1);
    for (message, needle) in [
        ("entry outside a block", "stray"),
        ("expected a setting in the form key = value", "width\n"),
        ("unterminated quoted value", "\"yes"),
        ("missing setting value", "= \n"),
        ("unknown nested block 'nested'", "nested"),
        ("missing } for yaml", "yaml"),
    ] {
        let found = diagnostic(&diagnostics, message);
        assert_eq!(
            found["range"]["start"],
            range(text, needle)["start"],
            "{message}"
        );
    }
}

#[test]
fn quick_fixes_rename_and_remove() {
    let (_root, path) = project();
    let mut lsp = Lsp::start(&path);
    let text = "toml {\n  widht = 80\n  line_endings = unixx\n  indent = 2\n  indent = 4\n  trailing_comma = true\n}\nyaml {\n  width = 80\n  wdth = 90\n  line_endings = lf\n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    lsp.diagnostics(&uri, 1);
    let mut actions = |needle: &str| {
        let actions = lsp.request(
            "textDocument/codeAction",
            json!({
                "textDocument": { "uri": uri },
                "range": range(text, needle),
                "context": { "diagnostics": [], "only": ["quickfix"] },
            }),
        );
        actions.as_array().expect("code actions").clone()
    };
    assert_eq!(actions("wdth"), Vec::<Value>::new());
    assert_eq!(actions("lf"), Vec::<Value>::new());
    assert_eq!(
        actions("trailing_comma")[0]["title"],
        "Change to 'array_trailing_comma'"
    );
    let mut action = |needle: &str| {
        let actions = actions(needle);
        assert_eq!(actions.len(), 1, "{needle}: {actions:?}");
        actions[0].clone()
    };
    let rename = action("widht");
    assert_eq!(rename["title"], "Change to 'width'");
    assert_eq!(rename["kind"], "quickfix");
    let edits = &rename["edit"]["changes"][&uri];
    assert_eq!(edits[0]["newText"], "width");
    assert_eq!(edits[0]["range"], range(text, "widht"));
    let value = action("unixx");
    assert_eq!(value["title"], "Change to 'unix'");
    assert_eq!(
        value["edit"]["changes"][&uri][0]["range"],
        range(text, "unixx")
    );
    let remove = action("indent = 4");
    assert_eq!(remove["title"], "Remove duplicate setting");
    let edit = &remove["edit"]["changes"][&uri][0];
    assert_eq!(edit["newText"], "");
    assert_eq!(edit["range"], range(text, "  indent = 4\n"));
}

#[test]
fn hover_documents_the_option_and_its_inherited_value() {
    let (_root, path) = project();
    std::fs::create_dir_all(path.join("global")).expect("global directory");
    std::fs::write(
        path.join("global").join("dotfmt.dotfile"),
        "{\n  final_newline = false\n}\n",
    )
    .expect("global config");
    std::fs::write(
        path.join("dotfmt.dotfile"),
        "toml {\n  enabled = false\n  width = 120\n}\n",
    )
    .expect("parent config");
    let nested = path.join("nested");
    std::fs::create_dir_all(&nested).expect("nested directory");
    let options = json!({ "format": { "toml": { "indent": 8 } } });
    let mut lsp = Lsp::start_with(&path, editor(), options);
    let text = "{\n  final_newline = true\n}\n\ntoml {\n  width = 100\n  indent = 4\n}\n\nexcluded_files {\n}\n";
    let uri = lsp.open(&nested.join("dotfmt.dotfile"), "dotfmt", text);
    let width = lsp.hover(&uri, text, "  wid");
    let value = width["contents"]["value"].as_str().expect("hover text");
    assert_eq!(width["contents"]["kind"], "markdown");
    assert_eq!(width["range"], range(text, "width = 100"));
    assert!(value.starts_with("**width** (toml)"), "{value}");
    assert!(value.contains("- Type: integer 1..10000"), "{value}");
    assert!(value.contains("- Default: `80`"), "{value}");
    let parent = format!("{}#L3", file_uri(&path.join("dotfmt.dotfile")));
    assert!(value.contains("- Inherited: `120` from ["), "{value}");
    assert!(value.contains(&parent), "{value}");
    let indent = lsp.hover(&uri, text, "  ind");
    let value = indent["contents"]["value"].as_str().expect("hover text");
    assert!(
        value.contains("- Editor setting `dotfmt.format.toml.indent`: `8` overrides this file"),
        "{value}"
    );
    assert!(!value.contains("Inherited"), "{value}");
    let global = lsp.hover(&uri, text, "final_new");
    let value = global["contents"]["value"].as_str().expect("hover text");
    assert!(value.starts_with("**final_newline** (global)"), "{value}");
    assert!(value.contains("- Inherited: `false` from ["), "{value}");
    let block = lsp.hover(&uri, text, "\n\nto");
    let value = block["contents"]["value"].as_str().expect("hover text");
    assert!(value.starts_with("**toml**"), "{value}");
    assert!(value.contains("- Inherited: disabled"), "{value}");
    let files = lsp.hover(&uri, text, "excluded_");
    let value = files["contents"]["value"].as_str().expect("hover text");
    assert!(value.starts_with("**excluded_files**"), "{value}");
    assert_eq!(lsp.hover(&uri, text, "{\n"), Value::Null);
}

#[test]
fn outline_and_folding_follow_the_blocks() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    let text = "# one\n# two\n{\n  width = 100\n}\n\ntoml {\n  indent = 4\n  excluded_files {\n    vendor/\n  }\n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let document = json!({ "textDocument": { "uri": uri } });
    let symbols = lsp.request("textDocument/documentSymbol", document.clone());
    let names: Vec<&str> = symbols
        .as_array()
        .expect("symbols")
        .iter()
        .filter_map(|symbol| symbol["name"].as_str())
        .collect();
    assert_eq!(names, ["global", "toml"]);
    let toml = &symbols[1];
    assert_eq!(toml["selectionRange"], range(text, "toml"));
    assert_eq!(toml["children"][0]["name"], "indent");
    assert_eq!(toml["children"][0]["detail"], "4");
    assert_eq!(toml["children"][1]["name"], "excluded_files");
    assert_eq!(toml["children"][1]["children"][0]["name"], "vendor/");
    let folds = lsp.request("textDocument/foldingRange", document);
    let lines: Vec<(u64, u64, &str)> = folds
        .as_array()
        .expect("folding ranges")
        .iter()
        .map(|fold| {
            (
                fold["startLine"].as_u64().unwrap_or(0),
                fold["endLine"].as_u64().unwrap_or(0),
                fold["kind"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            (2, 3, "region"),
            (6, 10, "region"),
            (8, 9, "region"),
            (0, 1, "comment")
        ]
    );
}

#[test]
fn flat_symbols_serve_clients_without_hierarchy() {
    let (_root, path) = project();
    let mut lsp = Lsp::start(&path);
    let text = "toml {\n  indent = 4\n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let symbols = lsp.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": uri } }),
    );
    assert_eq!(symbols[0]["name"], "toml");
    assert_eq!(symbols[1]["name"], "indent");
    assert_eq!(symbols[1]["containerName"], "toml");
    assert_eq!(symbols[1]["location"]["uri"], uri);
}

#[test]
fn an_invalid_saved_config_keeps_its_precise_diagnostics() {
    let (_root, path) = project();
    let text = "toml {\n  widht = 80\n  line_endings = unixx\n}\n";
    let config = path.join("dotfmt.dotfile");
    std::fs::write(&config, text).expect("saved config");
    let mut lsp = Lsp::start(&path);
    let uri = lsp.open(&config, "dotfmt", text);
    assert_eq!(lsp.diagnostics(&uri, 1).len(), 2);
    lsp.request(
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": range(text, "toml"),
            "context": { "diagnostics": [] },
        }),
    );
    lsp.request(
        "textDocument/formatting",
        json!({
            "textDocument": { "uri": uri },
            "options": { "tabSize": 2, "insertSpaces": true },
        }),
    );
    let republished: Vec<&Value> = lsp
        .backlog
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .collect();
    assert!(republished.is_empty(), "{republished:?}");
}

#[test]
fn lists_and_block_comments_read_as_the_grammar_says() {
    let (_root, path) = project();
    let mut lsp = Lsp::start_with(&path, editor(), json!({}));
    let text = "#-\n  about { = this\n-#\nlatex {\n  verbatims {\n    code # keep\n  }\n  lists = \"steps, tasks\"\n}\n";
    let uri = lsp.open(&path.join("dotfmt.dotfile"), "dotfmt", text);
    let diagnostics = lsp.diagnostics(&uri, 1);
    assert_eq!(
        messages(&diagnostics),
        ["lists is a list: write lists { } with one item per line"]
    );
    assert_eq!(diagnostics[0]["range"], range(text, "\"steps, tasks\""));
    let actions = lsp.request(
        "textDocument/codeAction",
        json!({
            "textDocument": { "uri": uri },
            "range": range(text, "steps"),
            "context": { "diagnostics": [], "only": ["quickfix"] },
        }),
    );
    assert_eq!(actions[0]["title"], "Write as a list block");
    let edit = &actions[0]["edit"]["changes"][&uri][0];
    assert_eq!(edit["range"], range(text, "lists = \"steps, tasks\""));
    assert_eq!(edit["newText"], "lists {\n    steps\n    tasks\n  }");
    let hover = lsp.hover(&uri, text, "  verb");
    let value = hover["contents"]["value"].as_str().expect("hover text");
    assert!(value.starts_with("**verbatims** (latex)"), "{value}");
    assert_eq!(lsp.completion(&uri, text, "  about"), json!([]));
    let document = json!({ "textDocument": { "uri": uri } });
    let symbols = lsp.request("textDocument/documentSymbol", document.clone());
    assert_eq!(symbols[0]["children"][0]["children"][0]["name"], "code");
    let folds = lsp.request("textDocument/foldingRange", document);
    assert!(
        folds
            .as_array()
            .expect("folding ranges")
            .iter()
            .any(|fold| {
                fold["kind"] == "comment" && fold["startLine"] == 0 && fold["endLine"] == 2
            }),
        "{folds}"
    );
}
