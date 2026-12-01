use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io::BufReader;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use dot_code_workspace::snippet::{Diagnostic, Position, Range, Severity};
use lsp_server::{ErrorCode, Message, Notification, Request, RequestId, Response};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};
use url::Url;

use crate::vscode::local_path;

const TICK: Duration = Duration::from_millis(50);
const GRACE: Duration = Duration::from_millis(1500);
const GOODBYE: Duration = Duration::from_millis(1000);
const SERVER_CANCELLED: i32 = -32802;
const QUIET_NOTIFICATIONS: &[&str] = &["window/logMessage", "$/logTrace", "telemetry/event"];

pub type Answer = Box<dyn Fn(Option<&str>) -> Value + Send>;

pub struct Launch {
    pub name: &'static str,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub root: PathBuf,
    pub language: String,
    pub initialization_options: Value,
    pub settings: Option<Value>,
    pub experimental: Value,
    pub answer: Answer,
    pub save: bool,
    pub ready: Ready,
    pub quiet: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    Settled,
    Quiescent { flycheck: bool },
    StatusIdle,
}

pub struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    incoming: Receiver<Message>,
    answer: Answer,
    root: String,
    uri: String,
    target: PathBuf,
    next: i32,
    capabilities: Value,
    registered: BTreeMap<String, Value>,
    ready: Ready,
    quiet: Duration,
    state: State,
}

struct State {
    published: Option<Vec<Value>>,
    progress: HashMap<String, String>,
    ended: Vec<String>,
    quiescent: bool,
    status: Option<String>,
    refresh: bool,
    activity: Instant,
}

impl Session {
    pub fn start(
        launch: Launch,
        path: &Path,
        text: &str,
        deadline: Instant,
    ) -> Result<Self, String> {
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .current_dir(&launch.cwd)
            .envs(launch.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("{}: {error}", launch.program.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let (sender, incoming) = crossbeam_channel::unbounded();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(message)) = Message::read(&mut reader) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });

        let root = file_uri(&launch.root)?;
        let mut session = Self {
            child,
            stdin,
            incoming,
            answer: launch.answer,
            uri: file_uri(path)?,
            target: canonical(path),
            root,
            next: 0,
            capabilities: Value::Null,
            registered: BTreeMap::new(),
            ready: launch.ready,
            quiet: launch.quiet,
            state: State {
                published: None,
                progress: HashMap::new(),
                ended: Vec::new(),
                quiescent: false,
                status: None,
                refresh: false,
                activity: Instant::now(),
            },
        };
        let folder_name = launch
            .root
            .file_name()
            .map_or_else(|| "root".into(), |name| name.to_string_lossy().into_owned());
        let initialized = session.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "clientInfo": { "name": "dot-code", "version": env!("CARGO_PKG_VERSION") },
                "locale": "en",
                "rootPath": launch.root,
                "rootUri": session.root,
                "workspaceFolders": [{ "uri": session.root, "name": folder_name }],
                "initializationOptions": launch.initialization_options,
                "capabilities": capabilities(launch.experimental),
            }),
            deadline,
        )?;
        session.capabilities = initialized["capabilities"].clone();
        session.notify("initialized", json!({}))?;
        if let Some(settings) = launch.settings {
            session.notify(
                "workspace/didChangeConfiguration",
                json!({ "settings": settings }),
            )?;
        }
        session.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": session.uri,
                "languageId": launch.language,
                "version": 1,
                "text": text,
            }}),
        )?;
        if launch.save {
            session.notify(
                "textDocument/didSave",
                json!({ "textDocument": { "uri": session.uri }, "text": text }),
            )?;
        }
        Ok(session)
    }

    pub fn diagnostics(&mut self, deadline: Instant) -> (Vec<Diagnostic>, bool) {
        let opened = Instant::now();
        let mut pulled: Option<Vec<Value>> = None;
        let mut pending = self.pull();
        loop {
            let now = Instant::now();
            if now >= deadline {
                return (self.collected(pulled), true);
            }
            if pending.is_none() && self.state.refresh {
                self.state.refresh = false;
                pending = self.pull();
            }
            let pulls = self.pull_identifier().is_some();
            let settled = pending.is_none()
                && self.state.progress.is_empty()
                && self.ready_signal()
                && (pulls || self.state.published.is_some() || now - opened >= GRACE)
                && now - self.state.activity >= self.quiet;
            if settled {
                return (self.collected(pulled), false);
            }
            let Some(response) = self.pump(TICK) else {
                if self.child.try_wait().ok().flatten().is_some() && self.incoming.is_empty() {
                    return (self.collected(pulled), true);
                }
                continue;
            };
            if pending.as_ref() != Some(&response.id) {
                continue;
            }
            pending = None;
            match response.response_result {
                Ok(result) => {
                    pulled = Some(result["items"].as_array().cloned().unwrap_or_default());
                }
                Err(error)
                    if error.code == SERVER_CANCELLED
                        && error
                            .data
                            .as_ref()
                            .is_none_or(|data| data["retriggerRequest"] != Value::Bool(false)) =>
                {
                    thread::sleep(Duration::from_millis(100));
                    pending = self.pull();
                }
                Err(_) => pulled = Some(Vec::new()),
            }
        }
    }

    pub fn hovers(
        &mut self,
        positions: &[Position],
        deadline: Instant,
    ) -> HashMap<Position, Vec<String>> {
        let mut found = HashMap::new();
        if !self.supports("hoverProvider", "textDocument/hover") {
            return found;
        }
        let mut pending: HashMap<RequestId, Position> = positions
            .iter()
            .filter_map(|position| {
                let id = self
                    .send_request(
                        "textDocument/hover",
                        json!({ "textDocument": { "uri": self.uri }, "position": position }),
                    )
                    .ok()?;
                Some((id, *position))
            })
            .collect();
        while !pending.is_empty() && Instant::now() < deadline {
            let Some(response) = self.pump(TICK) else {
                continue;
            };
            if let Some(position) = pending.remove(&response.id) {
                let blocks = response
                    .response_result
                    .as_ref()
                    .map(hover_blocks)
                    .unwrap_or_default();
                if !blocks.is_empty() {
                    found.insert(position, blocks);
                }
            }
        }
        found
    }

    pub fn shutdown(mut self) {
        let deadline = Instant::now() + GOODBYE;
        let _ = self.request("shutdown", Value::Null, deadline);
        let _ = self.notify("exit", Value::Null);
        self.stdin = None;
        while Instant::now() < deadline {
            if self.child.try_wait().ok().flatten().is_some() {
                break;
            }
            thread::sleep(TICK);
        }
    }

    fn collected(&self, pulled: Option<Vec<Value>>) -> Vec<Diagnostic> {
        pulled
            .into_iter()
            .flatten()
            .chain(self.state.published.iter().flatten().cloned())
            .filter_map(|raw| convert(&raw))
            .collect()
    }

    fn pull_identifier(&self) -> Option<Value> {
        self.registered
            .get("textDocument/diagnostic")
            .cloned()
            .or_else(|| {
                let provider = &self.capabilities["diagnosticProvider"];
                (!provider.is_null() && *provider != Value::Bool(false)).then(|| provider.clone())
            })
            .map(|options| options["identifier"].clone())
    }

    fn pull(&mut self) -> Option<RequestId> {
        let identifier = self.pull_identifier()?;
        self.send_request(
            "textDocument/diagnostic",
            json!({ "textDocument": { "uri": self.uri }, "identifier": identifier }),
        )
        .ok()
    }

    fn supports(&self, capability: &str, method: &str) -> bool {
        let provider = &self.capabilities[capability];
        self.registered.contains_key(method)
            || (!provider.is_null() && *provider != Value::Bool(false))
    }

    fn ready_signal(&self) -> bool {
        match self.ready {
            Ready::Settled => true,
            Ready::Quiescent { flycheck } => {
                self.state.quiescent
                    && (!flycheck
                        || self
                            .state
                            .ended
                            .iter()
                            .any(|title| title.contains("flycheck") || title.contains("cargo")))
            }
            Ready::StatusIdle => self
                .state
                .status
                .as_deref()
                .is_none_or(|status| !status.contains("loading")),
        }
    }

    fn request(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, String> {
        let id = self.send_request(method, params)?;
        while Instant::now() < deadline {
            if let Some(response) = self.pump(TICK)
                && response.id == id
            {
                return response
                    .response_result
                    .map_err(|error| format!("{method}: {}", error.message));
            }
            if self.child.try_wait().ok().flatten().is_some() && self.incoming.is_empty() {
                return Err(format!("exited during {method}"));
            }
        }
        Err(format!("timed out during {method}"))
    }

    fn send_request(&mut self, method: &str, params: Value) -> Result<RequestId, String> {
        self.next += 1;
        let id = RequestId::from(self.next);
        self.send(Request::new(id.clone(), method.into(), params).into())?;
        Ok(id)
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.send(Notification::new(method.into(), params).into())
    }

    fn send(&mut self, message: Message) -> Result<(), String> {
        let stdin = self.stdin.as_mut().ok_or("stdin closed")?;
        message.write(stdin).map_err(|error| error.to_string())
    }

    fn pump(&mut self, timeout: Duration) -> Option<Response> {
        let message = match self.incoming.recv_timeout(timeout) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return None,
        };
        match message {
            Message::Response(response) => {
                self.state.activity = Instant::now();
                Some(response)
            }
            Message::Request(request) => {
                self.state.activity = Instant::now();
                let response = self.respond(request);
                let _ = self.send(response.into());
                None
            }
            Message::Notification(notification) => {
                if !QUIET_NOTIFICATIONS.contains(&notification.method.as_str()) {
                    self.state.activity = Instant::now();
                }
                self.observe(notification);
                None
            }
        }
    }

    fn respond(&mut self, request: Request) -> Response {
        let Request { id, method, params } = request;
        let result = match method.as_str() {
            "workspace/configuration" => Value::Array(
                params["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|item| (self.answer)(item["section"].as_str()))
                    .collect(),
            ),
            "workspace/workspaceFolders" => json!([{ "uri": self.root, "name": "root" }]),
            "client/registerCapability" => {
                for registration in params["registrations"].as_array().into_iter().flatten() {
                    if let Some(method) = registration["method"].as_str() {
                        self.registered
                            .insert(method.to_owned(), registration["registerOptions"].clone());
                    }
                }
                Value::Null
            }
            "workspace/diagnostic/refresh" => {
                self.state.refresh = true;
                Value::Null
            }
            "window/showDocument" => json!({ "success": false }),
            "workspace/applyEdit" => json!({ "applied": false }),
            "custom/schema/request" => json!([]),
            "client/unregisterCapability"
            | "window/workDoneProgress/create"
            | "window/showMessageRequest"
            | "workspace/semanticTokens/refresh"
            | "workspace/inlayHint/refresh"
            | "workspace/inlineValue/refresh"
            | "workspace/codeLens/refresh"
            | "workspace/foldingRange/refresh" => Value::Null,
            _ => {
                return Response::new_err(
                    id,
                    ErrorCode::MethodNotFound as i32,
                    format!("unhandled method: {method}"),
                );
            }
        };
        Response::new_ok(id, result)
    }

    fn observe(&mut self, notification: Notification) {
        let params = notification.params;
        match notification.method.as_str() {
            "textDocument/publishDiagnostics" => {
                if params["uri"]
                    .as_str()
                    .and_then(local_path)
                    .is_some_and(|published| canonical(&published) == self.target)
                {
                    self.state.published = Some(
                        params["diagnostics"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
            }
            "$/progress" => {
                let token = match &params["token"] {
                    Value::String(token) => token.clone(),
                    token => token.to_string(),
                };
                match params["value"]["kind"].as_str() {
                    Some("begin") => {
                        let title = params["value"]["title"].as_str().unwrap_or_default();
                        self.state
                            .progress
                            .insert(token.clone(), format!("{token} {title}"));
                    }
                    Some("end") => {
                        let title = self.state.progress.remove(&token).unwrap_or(token);
                        self.state.ended.push(title.to_lowercase());
                    }
                    _ => {}
                }
            }
            "experimental/serverStatus" => {
                self.state.quiescent = params["quiescent"].as_bool().unwrap_or(false);
            }
            "$/status/report" => {
                self.state.status = params["text"].as_str().map(str::to_owned);
            }
            _ => {}
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stdin = None;
        if let Some(pid) = Pid::from_raw(self.child.id().cast_signed()) {
            let _ = kill_process_group(pid, Signal::KILL);
        }
        let _ = self.child.wait();
    }
}

fn capabilities(experimental: Value) -> Value {
    json!({
        "general": { "positionEncodings": ["utf-16"] },
        "window": { "workDoneProgress": true, "showDocument": { "support": false } },
        "workspace": {
            "configuration": true,
            "workspaceFolders": true,
            "didChangeConfiguration": { "dynamicRegistration": true },
            "diagnostics": { "refreshSupport": true },
        },
        "textDocument": {
            "synchronization": { "dynamicRegistration": true, "didSave": true },
            "publishDiagnostics": {
                "relatedInformation": true,
                "versionSupport": false,
                "codeDescriptionSupport": true,
                "dataSupport": true,
                "tagSupport": { "valueSet": [1, 2] },
            },
            "diagnostic": { "dynamicRegistration": true, "relatedDocumentSupport": false },
            "hover": { "dynamicRegistration": true, "contentFormat": ["markdown", "plaintext"] },
        },
        "experimental": experimental,
    })
}

pub fn convert(raw: &Value) -> Option<Diagnostic> {
    let severity = match raw["severity"].as_u64() {
        None | Some(1) => Severity::Error,
        Some(2) => Severity::Warning,
        Some(_) => return None,
    };
    let range: Range = serde_json::from_value(raw["range"].clone()).ok()?;
    let text = |value: &Value| match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    Some(Diagnostic {
        severity,
        range,
        message: raw["message"].as_str()?.to_owned(),
        source: text(&raw["source"]),
        code: text(&raw["code"]),
        href: text(&raw["codeDescription"]["href"]),
        hover: Vec::new(),
    })
}

fn hover_blocks(result: &Value) -> Vec<String> {
    let contents = &result["contents"];
    let items = match contents {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        item => vec![item],
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::String(text) => Some(text.clone()),
            Value::Object(object) => {
                let value = object.get("value")?.as_str()?;
                Some(match object.get("language").and_then(Value::as_str) {
                    Some(language) => format!("```{language}\n{value}\n```"),
                    None => value.to_owned(),
                })
            }
            _ => None,
        })
        .filter(|block| !block.trim().is_empty())
        .collect()
}

pub fn file_uri(path: &Path) -> Result<String, String> {
    Url::from_file_path(path)
        .map(String::from)
        .map_err(|()| format!("not an absolute path: {}", path.display()))
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

pub fn unique_positions(diagnostics: &[Diagnostic]) -> Vec<Position> {
    let mut seen = HashSet::new();
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.range.start)
        .filter(|position| seen.insert(*position))
        .collect()
}

#[cfg(test)]
#[path = "../tests/unit/lsp_tests.rs"]
mod tests;
