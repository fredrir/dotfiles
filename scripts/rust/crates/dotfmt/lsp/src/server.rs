
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;

use dotfmt::app::{FixMode, Selection};
use dotfmt_core::config::{ConfigOverlay, Resolver};
use dotfmt_core::diagnostic::DiagnosticKind;
use dotfmt_core::edit::{Applicability, Fix, apply_fixes, select_fixes};
use dotfmt_core::language::Language;
use dotfmt_css::dialect::Dialect;
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
    DidChangeConfiguration, DidChangeTextDocument, DidChangeWatchedFiles,
    DidChangeWorkspaceFolders, DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument,
    Notification as _,
};
use lsp_types::request::{
    CodeActionRequest, Completion, DocumentDiagnosticRequest, DocumentSymbolRequest,
    ExecuteCommand, FoldingRangeRequest, Formatting, HoverRequest, OnTypeFormatting,
    RangeFormatting, Request as _, WillSaveWaitUntil,
};
use lsp_types::{
    CodeActionKind, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CompletionOptions, CompletionParams, CompletionTriggerKind,
    DiagnosticOptions, DiagnosticServerCapabilities, DidChangeConfigurationParams,
    DidChangeTextDocumentParams, DidChangeWatchedFilesParams, DidChangeWorkspaceFoldersParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    DocumentDiagnosticParams, DocumentDiagnosticReport, DocumentDiagnosticReportKind,
    DocumentFormattingParams, DocumentOnTypeFormattingOptions, DocumentOnTypeFormattingParams,
    DocumentRangeFormattingParams, DocumentSymbolParams, ExecuteCommandOptions,
    ExecuteCommandParams, FoldingRangeParams, FoldingRangeProviderCapability,
    FullDocumentDiagnosticReport, HoverParams, HoverProviderCapability, InitializeParams,
    NumberOrString, OneOf, PositionEncodingKind, Range, RelatedFullDocumentDiagnosticReport,
    RelatedUnchangedDocumentDiagnosticReport, SaveOptions, ServerCapabilities,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions,
    TextDocumentSyncSaveOptions, TextEdit, UnchangedDocumentDiagnosticReport, Uri,
    WillSaveTextDocumentParams, WorkspaceFoldersServerCapabilities, WorkspaceServerCapabilities,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::actions::{self, Capabilities as EditCapabilities};
use crate::analysis;
use crate::client::Client;
use crate::config;
use crate::diagnostics::{Diagnostics, Merged};
use crate::documents::{Document, Documents};
use crate::edits;
use crate::settings::{FixesOnSave, Settings, SettingsStore};
use crate::tailwind;
use crate::tsc::Tsc;
use crate::uri;
use crate::workspace::Workspace;

pub const FIX_ALL: &str = "dotfmt.fixAll";
pub const ORGANIZE_IMPORTS: &str = "dotfmt.organizeImports";
pub const SORT_TAILWIND: &str = "dotfmt.sortTailwind";
pub const EXPLAIN: &str = "dotfmt.explain";
pub const RELOAD_CONFIG: &str = "dotfmt/reloadConfig";

const DOCTOR_REQUEST: &str = "dotfmt/doctor";
const EXPLAIN_REQUEST: &str = "dotfmt/explain";
const FORMAT_TEXT_REQUEST: &str = "dotfmt/formatText";
const LANGUAGES_REQUEST: &str = "dotfmt/languages";
const REQUEST_WORKERS: usize = 4;

const COMMANDS: &[&str] = &[
    FIX_ALL,
    ORGANIZE_IMPORTS,
    SORT_TAILWIND,
    EXPLAIN,
    RELOAD_CONFIG,
];

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

pub enum RangesFormatting {}

#[derive(Clone, Debug, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangesFormattingParams {
    pub text_document: lsp_types::TextDocumentIdentifier,
    pub ranges: Vec<Range>,
    pub options: lsp_types::FormattingOptions,
}

impl lsp_types::request::Request for RangesFormatting {
    type Params = RangesFormattingParams;
    type Result = Option<Vec<TextEdit>>;
    const METHOD: &'static str = "textDocument/rangesFormatting";
}

pub fn serve() -> std::result::Result<std::process::ExitCode, String> {
    let (connection, threads) = Connection::stdio();
    let served = run(&connection);
    drop(connection);
    served.map_err(|error| error.to_string())?;
    threads.join().map_err(|error| error.to_string())?;
    Ok(std::process::ExitCode::SUCCESS)
}

pub fn run(connection: &Connection) -> Result<()> {
    let (id, raw) = connection.initialize_start()?;
    let params: InitializeParams = serde_json::from_value(raw)?;
    let server = Arc::new(Server::new(connection.sender.clone(), &params));
    server.start();
    connection.initialize_finish(id, server.initialization_result())?;
    server.register_watchers();
    let trust = server.settings.trusted();
    server.log(format!(
        "dotfmt trust: {}",
        if trust { "trusted" } else { "untrusted" }
    ));
    if let Some(global) = &server.global_config {
        server.log(format!("global config: {}", global.display()));
    }
    server.pull_settings();

    let mut shutting_down = false;
    for message in &connection.receiver {
        match message {
            Message::Request(request) if shutting_down => {
                let _ = connection.sender.send(
                    Response::new_err(
                        request.id,
                        ErrorCode::InvalidRequest as i32,
                        "server is shutting down".into(),
                    )
                    .into(),
                );
            }
            Message::Request(request) if request.method == "shutdown" => {
                shutting_down = true;
                let _ = connection
                    .sender
                    .send(Response::new_ok(request.id, ()).into());
            }
            Message::Request(request) => server.dispatch(request),
            Message::Notification(notification) if notification.method == "exit" => break,
            Message::Notification(_) if shutting_down => {}
            Message::Notification(notification) => {
                if notification.method == "$/cancelRequest" {
                    server.cancel(&notification.params);
                    continue;
                }
                if catch_unwind(AssertUnwindSafe(|| server.notify(notification))).is_err() {
                    server.workspace.invalidate();
                    server.log("notification panicked; continuing");
                }
            }
            Message::Response(response) => server.client.response(response),
        }
    }
    server.client.shutdown();
    server.tsc.shutdown();
    Ok(())
}

pub struct Server {
    documents: Arc<Mutex<Documents>>,
    workspace: Arc<Workspace>,
    settings: Arc<SettingsStore>,
    client: Arc<Client>,
    diagnostics: Arc<Diagnostics>,
    tsc: Arc<Tsc>,
    pull: bool,
    supports_configuration: bool,
    folder_requests: Mutex<HashSet<PathBuf>>,
    settings_epoch: AtomicU64,
    global_config: Option<PathBuf>,
    logged_configuration_errors: Mutex<HashMap<PathBuf, HashSet<String>>>,
    capabilities: EditCapabilities,
    features: ConfigFeatures,
    in_flight: Mutex<HashMap<RequestId, Arc<RequestState>>>,
    queued: Mutex<HashMap<CoalesceKey, RequestId>>,
    requests: crossbeam_channel::Sender<RequestJob>,
    request_jobs: crossbeam_channel::Receiver<RequestJob>,
    watchers_registered: AtomicBool,
}

#[derive(Clone, Copy, Debug, Default)]
struct ConfigFeatures {
    snippets: bool,
    hierarchical: bool,
    dynamic_completion: bool,
    dynamic_hover: bool,
    dynamic_symbols: bool,
    dynamic_folding: bool,
}

impl ConfigFeatures {
    fn new(params: &InitializeParams) -> Self {
        let Some(document) = &params.capabilities.text_document else {
            return Self::default();
        };
        let completion = document.completion.as_ref();
        let symbols = document.document_symbol.as_ref();
        Self {
            snippets: completion
                .and_then(|completion| completion.completion_item.as_ref())
                .and_then(|item| item.snippet_support)
                .unwrap_or(false),
            hierarchical: symbols
                .and_then(|symbols| symbols.hierarchical_document_symbol_support)
                .unwrap_or(false),
            dynamic_completion: completion
                .and_then(|completion| completion.dynamic_registration)
                .unwrap_or(false),
            dynamic_hover: document
                .hover
                .as_ref()
                .and_then(|hover| hover.dynamic_registration)
                .unwrap_or(false),
            dynamic_symbols: symbols
                .and_then(|symbols| symbols.dynamic_registration)
                .unwrap_or(false),
            dynamic_folding: document
                .folding_range
                .as_ref()
                .and_then(|folding| folding.dynamic_registration)
                .unwrap_or(false),
        }
    }

    fn registrations(self) -> Vec<Value> {
        let register = |id: &str, method: &str, mut options: Value| {
            options["documentSelector"] = config::selector();
            json!({ "id": id, "method": method, "registerOptions": options })
        };
        let mut registrations = Vec::new();
        if self.dynamic_completion {
            registrations.push(register(
                "dotfmt-config-completion",
                Completion::METHOD,
                json!({ "triggerCharacters": config::TRIGGERS }),
            ));
        }
        if self.dynamic_hover {
            registrations.push(register(
                "dotfmt-config-hover",
                HoverRequest::METHOD,
                json!({}),
            ));
        }
        if self.dynamic_symbols {
            registrations.push(register(
                "dotfmt-config-symbols",
                DocumentSymbolRequest::METHOD,
                json!({}),
            ));
        }
        if self.dynamic_folding {
            registrations.push(register(
                "dotfmt-config-folding",
                FoldingRangeRequest::METHOD,
                json!({}),
            ));
        }
        registrations
    }
}

#[derive(Default)]
struct RequestState {
    cancelled: AtomicBool,
    superseded: AtomicBool,
}

impl RequestState {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    fn supersede(&self) {
        self.superseded.store(true, Ordering::Relaxed);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn is_superseded(&self) -> bool {
        self.superseded.load(Ordering::Relaxed)
    }

    fn check(&self) -> std::result::Result<(), RpcError> {
        if self.is_cancelled() {
            Err(RpcError::request_cancelled())
        } else {
            Ok(())
        }
    }
}

struct RequestJob {
    request: Request,
    state: Arc<RequestState>,
    queued: Option<CoalesceKey>,
}

type CoalesceKey = (Uri, String);

impl Server {
    fn new(sender: crossbeam_channel::Sender<Message>, params: &InitializeParams) -> Self {
        let roots = workspace_roots(params);
        let default_root = roots
            .first()
            .cloned()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let documents = Arc::new(Mutex::new(Documents::default()));
        let mut settings = Settings::default();
        if let Some(options) = &params.initialization_options {
            settings.apply(options);
        }
        let trusted = params
            .initialization_options
            .as_ref()
            .and_then(Settings::trust)
            .or_else(SettingsStore::trust_from_environment)
            .unwrap_or(false);
        let settings = Arc::new(SettingsStore::new(false, settings));
        settings.set_trusted(trusted);
        if let Some(value) = overlay_value(&settings.default_settings())
            && let Ok(overlay) = ConfigOverlay::from_json(&value, &default_root)
        {
            settings.set_default_overlay(Some(Arc::new(overlay)));
        }
        for root in &roots {
            settings.set_folder_overlay(root.clone(), Arc::new(empty_overlay(root)));
        }
        let global_config = params
            .initialization_options
            .as_ref()
            .and_then(|options| {
                options.get("globalConfig").or_else(|| {
                    options
                        .get("dotfmt")
                        .and_then(|value| value.get("globalConfig"))
                })
            })
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(crate::workspace::global_config);
        let workspace = Arc::new(Workspace::with_settings(
            roots,
            Arc::clone(&settings),
            global_config.clone(),
        ));
        let pull = params
            .capabilities
            .text_document
            .as_ref()
            .and_then(|text_document| text_document.diagnostic.as_ref())
            .is_some();
        let supports_configuration = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.configuration)
            .unwrap_or(false);
        let client = Arc::new(Client::new(sender));
        let diagnostics = Arc::new(Diagnostics::new(
            Arc::clone(&workspace),
            Arc::clone(&documents),
            Arc::clone(&client),
            Arc::clone(&settings),
            pull,
        ));
        let tsc = Arc::new(Tsc::new(
            Arc::clone(&diagnostics),
            Arc::clone(&documents),
            Arc::clone(&workspace),
        ));
        diagnostics.attach_tsc(&tsc);
        let workspace_edit = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.workspace_edit.as_ref());
        let capabilities = EditCapabilities {
            versioned: workspace_edit
                .and_then(|edit| edit.document_changes)
                .unwrap_or(false),
            annotations: workspace_edit
                .and_then(|edit| edit.change_annotation_support.as_ref())
                .is_some(),
        };
        let (requests, request_jobs) = crossbeam_channel::unbounded();
        Self {
            documents,
            workspace,
            settings,
            client,
            diagnostics,
            tsc,
            pull,
            supports_configuration,
            folder_requests: Mutex::new(HashSet::new()),
            settings_epoch: AtomicU64::new(0),
            global_config,
            logged_configuration_errors: Mutex::new(HashMap::new()),
            capabilities,
            features: ConfigFeatures::new(params),
            in_flight: Mutex::new(HashMap::new()),
            queued: Mutex::new(HashMap::new()),
            requests,
            request_jobs,
            watchers_registered: AtomicBool::new(false),
        }
    }

    pub fn start(self: &Arc<Self>) {
        for index in 0..REQUEST_WORKERS {
            let server = Arc::downgrade(self);
            let jobs = self.request_jobs.clone();
            let _ = thread::Builder::new()
                .name(format!("dotfmt-lsp-request-{index}"))
                .spawn(move || {
                    while let Ok(job) = jobs.recv() {
                        let Some(server) = Weak::upgrade(&server) else {
                            break;
                        };
                        server.run_request(job);
                    }
                });
        }
    }

    fn initialization_result(&self) -> Value {
        let mut capabilities = serde_json::to_value(capabilities(self.pull, self.features))
            .expect("server capabilities serialize");
        capabilities["documentRangeFormattingProvider"] = json!({ "rangesSupport": true });
        json!({
            "capabilities": capabilities,
            "serverInfo": { "name": "dotfmt-lsp", "version": env!("CARGO_PKG_VERSION") },
        })
    }

    fn trusted(&self) -> bool {
        self.settings.trusted()
    }

    fn settings_for(&self, path: &Path) -> Settings {
        self.settings.settings_for(path)
    }

    fn settings_for_uri(&self, uri: &Uri) -> Settings {
        self.settings.settings_for_uri(uri)
    }

    fn settings_for_root(&self, root: &Path) -> Settings {
        self.settings.settings_for_root(root)
    }

    fn typescript_config(&self, path: &Path) -> Option<dotfmt_typescript::Config> {
        let language = Language::for_path(path)?;
        if !matches!(language, Language::TypeScript | Language::Javascript) {
            return None;
        }
        let root = self.workspace.root_for(path);
        let overlay = self
            .settings
            .overlay_for(&root)
            .map(|overlay| (*overlay).clone());
        let resolver = Resolver::with_paths_overlay(root, self.global_config.clone(), overlay);
        let effective = resolver.for_file(path).ok()?;
        dotfmt_typescript::Config::from_settings(effective.settings(language)).ok()
    }

    fn tailwind_config(&self, path: &Path, language: Language) -> Option<dotfmt_tailwind::Config> {
        if !matches!(
            language,
            Language::Css | Language::Html | Language::TypeScript | Language::Javascript
        ) {
            return None;
        }
        let root = self.workspace.root_for(path);
        let overlay = self
            .settings
            .overlay_for(&root)
            .map(|overlay| (*overlay).clone());
        let resolver = Resolver::with_paths_overlay(root, self.global_config.clone(), overlay);
        let effective = resolver.for_file(path).ok()?;
        let settings = effective.settings(language);
        match language {
            Language::Css => dotfmt_css::config::Config::from_settings(settings)
                .ok()
                .map(|config| config.tailwind),
            Language::Html => dotfmt_html::config::Config::from_settings(settings)
                .ok()
                .map(|config| config.tailwind),
            _ => dotfmt_typescript::config::Config::from_settings(settings)
                .ok()
                .map(|config| config.tailwind),
        }
    }

    fn tailwind_context(&self, path: &Path, language: Language) -> Option<tailwind::Context> {
        let config = self.tailwind_config(path, language)?;
        let root = self.workspace.root_for(path);
        Some(tailwind::context(&root, path, config))
    }

    fn format_with_fixes(
        &self,
        session: &mut dotfmt::app::Session,
        path: &Path,
        text: &str,
        languages: Vec<Language>,
        fixes: bool,
        dialect: Option<&str>,
    ) -> std::result::Result<String, Vec<dotfmt_core::diagnostic::Diagnostic>> {
        if !fixes {
            return analysis::format_with_dialect(session, path, text, languages, false, dialect);
        }
        let Some(config) = self.typescript_config(path) else {
            return analysis::format_with_dialect(session, path, text, languages, false, dialect);
        };
        let Some(mut selection) = config.format_fix_selection() else {
            return analysis::format_with_dialect(session, path, text, languages, false, dialect);
        };
        if !self.trusted() {
            selection.remove_unused_exports = false;
            selection.remove_unused_locals = false;
            selection.remove_unused_parameters = false;
            selection.r#unsafe = false;
        }
        let mode = if selection.r#unsafe {
            FixMode::Unsafe
        } else {
            FixMode::Safe
        };
        let project_analysis = selection.remove_unused_exports
            && matches!(std::fs::read_to_string(path), Ok(disk) if disk == text);
        let mut current = text.to_owned();
        let mut formatted_any = false;
        for _ in 0..3 {
            let analysis = match dotfmt_typescript::analyze(
                path,
                &current,
                &config,
                dotfmt_typescript::Dialect::Auto,
                &dotfmt_typescript::Options {
                    fix: true,
                    unsafe_fixes: mode == FixMode::Unsafe,
                    type_aware: false,
                    organize: selection.organize_imports,
                    project_analysis,
                    type_diagnostics: Vec::new(),
                },
            ) {
                Ok(analysis) => analysis,
                Err(error) => {
                    self.log(format!("format fixes skipped: {error}"));
                    return analysis::format_with_dialect(
                        session, path, text, languages, false, dialect,
                    );
                }
            };
            let selected = select_fixes(mode, &selection, &analysis.fixes);
            if selected.is_empty() {
                break;
            }
            let edited = match apply_fixes(&current, &selected) {
                Ok(edited) => edited,
                Err(error) => {
                    self.log(format!("format fixes skipped: {error}"));
                    return analysis::format_with_dialect(
                        session, path, text, languages, false, dialect,
                    );
                }
            };
            let formatted = match analysis::format_with_dialect(
                session,
                path,
                &edited,
                languages.clone(),
                false,
                dialect,
            ) {
                Ok(formatted) => formatted,
                Err(_) => {
                    return analysis::format_with_dialect(
                        session, path, text, languages, false, dialect,
                    );
                }
            };
            let changed = formatted != current;
            current = formatted;
            formatted_any = true;
            if !changed {
                break;
            }
        }
        if formatted_any {
            Ok(current)
        } else {
            analysis::format_with_dialect(session, path, text, languages, false, dialect)
        }
    }

    fn log(&self, message: impl Into<String>) {
        self.diagnostics.log(message);
    }

    fn configure_push(&self, value: &Value) {
        let changed = self.settings.apply_default(value);
        self.refresh_default_overlay();
        if changed {
            self.reload_all();
        }
    }

    fn configure_default(&self, value: &Value) -> bool {
        if value.is_null() {
            return false;
        }
        let changed = self.settings.configure_default(value);
        self.refresh_default_overlay();
        changed
    }

    fn configure_folder(&self, root: &Path, value: &Value) -> bool {
        if value.is_null() {
            return false;
        }
        let changed = self.settings.configure_folder(root, value);
        match self.parse_overlay(overlay_value(&self.settings.settings_for_root(root)), root) {
            Some(overlay) => self
                .settings
                .set_folder_overlay(root.to_path_buf(), overlay),
            None => self
                .settings
                .set_folder_overlay(root.to_path_buf(), Arc::new(empty_overlay(root))),
        }
        changed
    }

    fn refresh_default_overlay(&self) {
        let root = self
            .workspace
            .roots()
            .first()
            .cloned()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let overlay = self.parse_overlay(overlay_value(&self.settings.default_settings()), &root);
        self.settings.set_default_overlay(overlay);
    }

    fn parse_overlay(&self, value: Option<Value>, root: &Path) -> Option<Arc<ConfigOverlay>> {
        let value = value?;
        match ConfigOverlay::from_json(&value, root) {
            Ok(overlay) => Some(Arc::new(overlay)),
            Err(diagnostic) => {
                self.log(format!(
                    "dotfmt.format ignored for this resource: {diagnostic}"
                ));
                Some(Arc::new(empty_overlay(root)))
            }
        }
    }

    fn pull_settings(self: &Arc<Self>) {
        if !self.supports_configuration {
            return;
        }
        let roots = self.workspace.roots();
        let epoch = self.settings_epoch.fetch_add(1, Ordering::SeqCst) + 1;
        let mut items = vec![json!({ "section": "dotfmt" })];
        {
            let mut pending = self
                .folder_requests
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            for root in &roots {
                items.push(json!({
                    "section": "dotfmt",
                    "scopeUri": uri::from_path(&self.workspace.spelled(root)),
                }));
                pending.insert(root.clone());
            }
        }
        let client = Arc::clone(&self.client);
        let server = Arc::clone(self);
        thread::spawn(move || {
            let result = client.request("workspace/configuration", json!({ "items": items }));
            let current = server.settings_epoch.load(Ordering::SeqCst) == epoch;
            if current && let Ok(value) = result {
                let default_changed = value
                    .get(0)
                    .is_some_and(|settings| server.configure_default(settings));
                let mut changed = Vec::new();
                let current_roots = server.workspace.roots();
                for (index, root) in roots.iter().enumerate() {
                    let Some(settings) = value.get(index + 1) else {
                        continue;
                    };
                    if !current_roots.iter().any(|current| current == root) {
                        continue;
                    }
                    if server.configure_folder(root, settings) {
                        changed.push(root.clone());
                    }
                }
                if default_changed {
                    server.reload_all();
                }
                for root in changed {
                    server.reload_folder(&root);
                }
            }
            let mut pending = server
                .folder_requests
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            for root in &roots {
                pending.remove(root);
            }
        });
    }

    fn request_folder(self: &Arc<Self>, root: PathBuf) {
        if !self.supports_configuration {
            return;
        }
        if !self
            .folder_requests
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(root.clone())
        {
            return;
        }
        let client = Arc::clone(&self.client);
        let server = Arc::clone(self);
        thread::spawn(move || {
            let known = server.settings.has_folder(&root);
            let requested = server.workspace.spelled(&root);
            let result = client.request(
                "workspace/configuration",
                json!({
                    "items": [{
                        "section": "dotfmt",
                        "scopeUri": uri::from_path(&requested),
                    }]
                }),
            );
            if let Ok(value) = result
                && let Some(settings) = value.get(0)
                && server
                    .workspace
                    .roots()
                    .iter()
                    .any(|current| current == &root)
                && (server.configure_folder(&root, settings) || !known)
            {
                server.reload_folder(&root);
            }
            server
                .folder_requests
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .remove(&root);
        });
    }

    fn reload_all(&self) {
        self.workspace.invalidate();
        self.clear_configuration_errors(None);
        dotfmt_typescript::project::clear_cache();
        self.diagnostics.clear_all();
        self.tsc.invalidate();
        let snapshot = self.document_snapshot(|_| true);
        for (uri, document) in snapshot.iter() {
            if !supported(uri, document.language()) {
                continue;
            }
            if let Some(path) = analysis::buffer_path(uri, document.language()) {
                self.diagnostics
                    .schedule(document, path, uri.clone(), false);
            }
            self.schedule_tsc(uri.clone());
        }
    }

    fn remove_folder(&self, root: &Path) {
        let root = crate::workspace::normalize(root);
        dotfmt_typescript::project::invalidate_root(&root);
        self.workspace.invalidate_root(&root);
        self.clear_configuration_errors(Some(&root));
        self.diagnostics.remove_root(root.clone());
        self.tsc.invalidate_root(&root);
    }

    fn reload_folder(&self, root: &Path) {
        let root = crate::workspace::normalize(root);
        dotfmt_typescript::project::invalidate_root(&root);
        self.workspace.invalidate_root(&root);
        self.clear_configuration_errors(Some(&root));
        self.diagnostics.clear_under(root.clone());
        self.tsc.invalidate_root(&root);
        let snapshot = self.document_snapshot(|path| path.starts_with(&root));
        for (uri, document) in snapshot.iter() {
            if !supported(uri, document.language()) {
                continue;
            }
            if let Some(path) = analysis::buffer_path(uri, document.language()) {
                self.diagnostics
                    .schedule(document, path, uri.clone(), false);
            }
            self.schedule_tsc(uri.clone());
        }
    }

    fn document_snapshot(&self, keep: impl Fn(&Path) -> bool) -> Documents {
        let documents = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut snapshot = Documents::default();
        for (uri, document) in documents.iter() {
            let Some(path) = analysis::buffer_path(uri, document.language()) else {
                continue;
            };
            if keep(&crate::workspace::normalize(&path)) {
                snapshot.open(uri.clone(), document.clone());
            }
        }
        snapshot
    }

    fn reschedule_tsc(&self, root: Option<&Path>) {
        let root = root.map(crate::workspace::normalize);
        let root = root.as_deref();
        match root {
            Some(root) => self.tsc.invalidate_root(root),
            None => self.tsc.invalidate(),
        }
        let snapshot =
            self.document_snapshot(|path| root.is_none_or(|root| path.starts_with(root)));
        for (uri, _) in snapshot.iter() {
            self.schedule_tsc(uri.clone());
        }
    }

    fn document(&self, uri: &Uri) -> std::result::Result<Document, RpcError> {
        let documents = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let document = documents.get(uri).ok_or_else(|| {
            RpcError::invalid_params(format!("document not open: {}", uri.as_str()))
        })?;
        if document.is_desynchronised() {
            return Err(RpcError::content_modified(
                "document is desynchronised; reopen it before formatting",
            ));
        }
        Ok(document.clone())
    }

    fn explain_text(&self, uri: &Uri) -> Option<String> {
        let documents = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(document) = documents.get(uri) {
            return Some(document.text().to_owned());
        }
        drop(documents);
        uri::path(uri).and_then(|path| std::fs::read_to_string(path).ok())
    }

    fn ensure_current(&self, uri: &Uri, version: i32) -> std::result::Result<(), RpcError> {
        let documents = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match documents.get(uri) {
            Some(document) if !document.is_desynchronised() && document.version == version => {
                Ok(())
            }
            _ => Err(RpcError::content_modified(
                "document changed while formatting",
            )),
        }
    }

    fn path(&self, uri: &Uri, document: &Document) -> std::result::Result<PathBuf, RpcError> {
        analysis::buffer_path(uri, document.language())
            .ok_or_else(|| RpcError::invalid_params("buffer has no dotfmt language"))
    }

    fn dispatch(self: &Arc<Self>, request: Request) {
        let id = request.id.clone();
        let state = Arc::new(RequestState::default());
        self.in_flight
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id.clone(), Arc::clone(&state));
        let uri = coalesce_key(&request.method, &request.params);
        if let Some(uri) = &uri {
            let previous = self
                .queued
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(uri.clone(), id.clone());
            if let Some(previous) = previous.filter(|previous| previous != &id) {
                let previous = self
                    .in_flight
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .get(&previous)
                    .cloned();
                if let Some(previous) = previous {
                    previous.supersede();
                }
            }
        }
        let job = RequestJob {
            request,
            state,
            queued: uri.clone(),
        };
        if let Err(error) = self.requests.send(job) {
            let id = error.0.request.id;
            self.finish(&id, uri.as_ref());
            let _ = self
                .client_sender()
                .send(Message::Response(Response::new_err(
                    id,
                    ErrorCode::InternalError as i32,
                    "request worker pool is unavailable".into(),
                )));
        }
    }

    fn run_request(self: &Arc<Self>, job: RequestJob) {
        let RequestJob {
            request,
            state,
            queued,
        } = job;
        let method = request.method;
        let params = request.params;
        let id = request.id;
        let result = if state.is_superseded() {
            Ok(Value::Null)
        } else {
            match catch_unwind(AssertUnwindSafe(|| self.handle(&method, &params, &state))) {
                Ok(Ok(_)) if state.is_superseded() => Ok(Value::Null),
                Ok(Ok(_)) if state.is_cancelled() => Err(RpcError::request_cancelled()),
                Ok(result) => result,
                Err(_) => {
                    self.workspace.invalidate();
                    self.log(format!("request {method} panicked"));
                    Err(RpcError {
                        code: ErrorCode::InternalError as i32,
                        message: "dotfmt internal error".into(),
                    })
                }
            }
        };
        let response = match result {
            Ok(value) => Response::new_ok(id.clone(), value),
            Err(error) => Response::new_err(id.clone(), error.code, error.message),
        };
        self.finish(&id, queued.as_ref());
        let _ = self.client_sender().send(Message::Response(response));
    }

    fn client_sender(&self) -> crossbeam_channel::Sender<Message> {
        self.client.sender()
    }

    fn finish(&self, id: &RequestId, queued: Option<&CoalesceKey>) {
        self.in_flight
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        if let Some(queued) = queued {
            let mut pending = self
                .queued
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if pending.get(queued) == Some(id) {
                pending.remove(queued);
            }
        }
    }

    fn cancel(&self, params: &Value) {
        let Ok(params) = serde_json::from_value::<CancelParams>(params.clone()) else {
            return;
        };
        let id = match params.id {
            NumberOrString::Number(id) => RequestId::from(id),
            NumberOrString::String(id) => RequestId::from(id),
        };
        let state = self
            .in_flight
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&id)
            .cloned();
        if let Some(state) = state {
            state.cancel();
        }
    }

    fn handle(
        self: &Arc<Self>,
        method: &str,
        params: &Value,
        state: &RequestState,
    ) -> std::result::Result<Value, RpcError> {
        state.check()?;
        match method {
            Formatting::METHOD => {
                let params: DocumentFormattingParams = parse(params)?;
                let document = self.document(&params.text_document.uri)?;
                let edits = self.format_document(
                    &params.text_document.uri,
                    &document,
                    &[],
                    true,
                    Some(state),
                )?;
                Ok(json!(Some(edits)))
            }
            RangeFormatting::METHOD => {
                let params: DocumentRangeFormattingParams = parse(params)?;
                let document = self.document(&params.text_document.uri)?;
                let edits = self.format_document(
                    &params.text_document.uri,
                    &document,
                    &[params.range],
                    false,
                    Some(state),
                )?;
                Ok(json!(Some(edits)))
            }
            WillSaveWaitUntil::METHOD => {
                let params: WillSaveTextDocumentParams = parse(params)?;
                let document = self.document(&params.text_document.uri)?;
                let edits = self.fix_on_save(&params.text_document.uri, &document)?;
                Ok(json!(edits))
            }
            RangesFormatting::METHOD => {
                let params: RangesFormattingParams = parse(params)?;
                if params.ranges.is_empty() {
                    return Ok(json!(Some(Vec::<lsp_types::TextEdit>::new())));
                }
                let document = self.document(&params.text_document.uri)?;
                let edits = self.format_document(
                    &params.text_document.uri,
                    &document,
                    &params.ranges,
                    false,
                    Some(state),
                )?;
                Ok(json!(Some(edits)))
            }
            OnTypeFormatting::METHOD => {
                let params: DocumentOnTypeFormattingParams = parse(params)?;
                let uri = params.text_document_position.text_document.uri;
                let document = self.document(&uri)?;
                let path = self.path(&uri, &document)?;
                let range = on_type_range(&document, &path, params.text_document_position.position);
                let edits = self.format_document(&uri, &document, &[range], false, Some(state))?;
                Ok(json!(Some(edits)))
            }
            CodeActionRequest::METHOD => {
                let params: CodeActionParams = parse(params)?;
                Ok(json!(self.code_actions(params, state)?))
            }
            ExecuteCommand::METHOD => {
                let params: ExecuteCommandParams = parse(params)?;
                self.execute(params, state)
            }
            DocumentDiagnosticRequest::METHOD => self.diagnostic(params),
            Completion::METHOD => {
                let params: CompletionParams = parse(params)?;
                let position = params.text_document_position;
                let trigger = params
                    .context
                    .filter(|context| {
                        context.trigger_kind == CompletionTriggerKind::TRIGGER_CHARACTER
                    })
                    .and_then(|context| context.trigger_character)
                    .and_then(|trigger| trigger.chars().next());
                Ok(json!(
                    self.config_document(&position.text_document.uri)
                        .map(|(document, _)| config::completion(
                            &document,
                            position.position,
                            trigger,
                            self.features.snippets
                        ))
                ))
            }
            HoverRequest::METHOD => {
                let params: HoverParams = parse(params)?;
                let position = params.text_document_position_params;
                Ok(json!(
                    self.config_document(&position.text_document.uri).and_then(
                        |(document, path)| config::hover(
                            &document,
                            position.position,
                            &path,
                            &self.workspace
                        )
                    )
                ))
            }
            DocumentSymbolRequest::METHOD => {
                let params: DocumentSymbolParams = parse(params)?;
                let uri = params.text_document.uri;
                Ok(match self.config_document(&uri) {
                    None => Value::Null,
                    Some((document, _)) if self.features.hierarchical => {
                        json!(config::symbols(&document))
                    }
                    Some((document, _)) => json!(config::flat_symbols(&document, &uri)),
                })
            }
            FoldingRangeRequest::METHOD => {
                let params: FoldingRangeParams = parse(params)?;
                Ok(json!(
                    self.config_document(&params.text_document.uri)
                        .map(|(document, _)| config::folding(&document))
                ))
            }
            DOCTOR_REQUEST => Ok(self.doctor()),
            EXPLAIN_REQUEST => self.explain(params.clone()),
            FORMAT_TEXT_REQUEST => self.format_text(params.clone()),
            LANGUAGES_REQUEST => self.languages(params.clone()),
            _ => Err(RpcError {
                code: ErrorCode::MethodNotFound as i32,
                message: format!("unhandled method: {method}"),
            }),
        }
    }

    fn diagnostic(&self, params: &Value) -> std::result::Result<Value, RpcError> {
        let params: DocumentDiagnosticParams = parse(params)?;
        let uri = params.text_document.uri;
        let version = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&uri)
            .map(|document| document.version);
        if !self.supported_document(&uri) {
            return serde_json::to_value(DocumentDiagnosticReport::Full(
                RelatedFullDocumentDiagnosticReport {
                    related_documents: None,
                    full_document_diagnostic_report: FullDocumentDiagnosticReport {
                        result_id: Some("unsupported".into()),
                        items: Vec::new(),
                    },
                },
            ))
            .map_err(|error| RpcError::invalid_params(error.to_string()));
        }
        let merged = self.diagnostics.merged(&uri, version);
        let related = related_reports(&merged);
        let report = if params.previous_result_id.as_deref() == Some(merged.result_id.as_str()) {
            DocumentDiagnosticReport::Unchanged(RelatedUnchangedDocumentDiagnosticReport {
                related_documents: related,
                unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport {
                    result_id: merged.result_id,
                },
            })
        } else {
            DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
                related_documents: related,
                full_document_diagnostic_report: FullDocumentDiagnosticReport {
                    result_id: Some(merged.result_id),
                    items: merged.diagnostics,
                },
            })
        };
        serde_json::to_value(report).map_err(|error| RpcError::invalid_params(error.to_string()))
    }

    fn config_document(&self, uri: &Uri) -> Option<(Document, PathBuf)> {
        let document = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(uri)
            .filter(|document| !document.is_desynchronised())
            .cloned()?;
        let path = uri::path(uri);
        config::is_config(path.as_deref(), document.language()).then(|| {
            let path = path.unwrap_or_else(|| PathBuf::from(dotfmt_core::config::CONFIG_NAME));
            (document, path)
        })
    }

    fn supported_document(&self, uri: &Uri) -> bool {
        let language = self
            .documents
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(uri)
            .map(|document| document.language().to_owned());
        language
            .as_deref()
            .map(|language| supported(uri, language))
            .unwrap_or_else(|| {
                uri::path(uri).is_some_and(|path| Language::for_path(&path).is_some())
            })
    }

    fn format_document(
        &self,
        uri: &Uri,
        document: &Document,
        ranges: &[Range],
        request_fixes: bool,
        state: Option<&RequestState>,
    ) -> std::result::Result<Vec<TextEdit>, RpcError> {
        let fixes = request_fixes && ranges.is_empty();
        let path = self.path(uri, document)?;
        if fixes && let Some(root) = dotfmt_typescript::project::discover_root(&path) {
            dotfmt_typescript::project::invalidate_root(&root);
        }
        let languages = analysis::forced(&path, uri, document.language());
        let dialect = analysis::dialect_hint(document.language());
        let session = self.workspace.session(&path);
        let mut session = session.lock().unwrap_or_else(|error| error.into_inner());
        let output = match self.format_with_fixes(
            &mut session,
            &path,
            document.text(),
            languages,
            fixes,
            dialect,
        ) {
            Ok(output) => output,
            Err(errors) => {
                self.publish_fatal(uri, document.text(), document.version, &errors);
                return Ok(Vec::new());
            }
        };
        if let Some(state) = state {
            state.check()?;
        }
        self.ensure_current(uri, document.version)?;
        let edits = if ranges.is_empty() {
            edits::minimal(document.text(), &output)
        } else {
            let ranges = expanded_ranges(document, &path, ranges);
            edits::ranged(document.text(), &output, &ranges)
        };
        Ok(edits::text_edits(document, &edits))
    }

    fn fix_on_save(
        &self,
        uri: &Uri,
        document: &Document,
    ) -> std::result::Result<Vec<TextEdit>, RpcError> {
        let path = self.path(uri, document)?;
        let settings = self.settings_for(&path);
        let mode = settings.fixes_on_save;
        let languages = analysis::forced(&path, uri, document.language());
        let dialect = analysis::dialect_hint(document.language());
        let session = self.workspace.session(&path);
        let mut session = session.lock().unwrap_or_else(|error| error.into_inner());
        let mut source = document.text().to_owned();
        let mut on_save_fixes = false;
        if self.trusted()
            && let Some(root) = dotfmt_typescript::project::discover_root(&path)
        {
            dotfmt_typescript::project::invalidate_root(&root);
        }
        if mode != FixesOnSave::Off {
            let fix = match mode {
                FixesOnSave::Off => unreachable!(),
                FixesOnSave::Safe => FixMode::Safe,
                FixesOnSave::Unsafe if self.trusted() => FixMode::Unsafe,
                FixesOnSave::Unsafe => FixMode::Safe,
            };
            let project_analysis = self.project_analysis_for_save(&path, document.text(), fix);
            let inspection = match analysis::inspect_with_project(
                &mut session,
                &path,
                document.text(),
                languages.clone(),
                fix,
                project_analysis,
            ) {
                Ok(inspection) => inspection,
                Err(errors) => {
                    self.publish_fatal(uri, document.text(), document.version, &errors);
                    return Ok(Vec::new());
                }
            };
            source = inspection.after;
            on_save_fixes = true;
        }
        let formatted = match analysis::format_with_dialect(
            &mut session,
            &path,
            &source,
            languages.clone(),
            mode == FixesOnSave::Off && self.trusted(),
            dialect,
        ) {
            Ok(text) => text,
            Err(errors) => {
                self.publish_fatal(uri, document.text(), document.version, &errors);
                return Ok(Vec::new());
            }
        };
        if !on_save_fixes {
            let plain = match analysis::format_with_dialect(
                &mut session,
                &path,
                document.text(),
                languages,
                false,
                dialect,
            ) {
                Ok(text) => text,
                Err(errors) => {
                    self.publish_fatal(uri, document.text(), document.version, &errors);
                    return Ok(Vec::new());
                }
            };
            if formatted == plain {
                return Ok(Vec::new());
            }
        }
        self.ensure_current(uri, document.version)?;
        Ok(edits::whole(document, &formatted))
    }

    fn project_analysis_for_save(&self, path: &Path, text: &str, fix: FixMode) -> bool {
        fix == FixMode::Unsafe
            && self.trusted()
            && matches!(std::fs::read_to_string(path), Ok(disk) if disk == text)
            && self
                .typescript_config(path)
                .and_then(|config| config.requested_fix_selection(FixMode::Unsafe))
                .is_some_and(|selection| selection.remove_unused_exports)
    }

    fn code_actions(
        &self,
        params: CodeActionParams,
        state: &RequestState,
    ) -> std::result::Result<Vec<CodeActionOrCommand>, RpcError> {
        let uri = params.text_document.uri;
        let document = self.document(&uri)?;
        let path = self.path(&uri, &document)?;
        let languages = analysis::forced(&path, &uri, document.language());
        let dialect = analysis::dialect_hint(document.language());
        let only: Vec<String> = params
            .context
            .only
            .unwrap_or_default()
            .into_iter()
            .map(|kind| kind.as_str().to_owned())
            .collect();
        let wants_quickfix = actions::wants(&only, CodeActionKind::QUICKFIX.as_str());
        let wants_fix_all = actions::wants(&only, actions::FIX_ALL);
        let wants_organize = actions::wants(&only, actions::ORGANIZE_IMPORTS);
        let wants_format = actions::wants(&only, actions::FORMAT);
        let settings = self.settings_for(&path);
        let project_analysis = analysis::is_typescript(&path)
            && settings.code_actions_unused_exports
            && self.trusted()
            && (wants_quickfix || wants_fix_all);
        let action_mode = if self.trusted() {
            FixMode::Unsafe
        } else {
            FixMode::Safe
        };
        let mut quickfixes = Vec::new();
        let mut action_fixes = Vec::new();
        if let Some(config) = self.typescript_config(&path)
            && let Some(selection) = config.requested_fix_selection(FixMode::Unsafe)
        {
            let analyze = |organize: bool| {
                dotfmt_typescript::analyze(
                    &path,
                    document.text(),
                    &config,
                    dotfmt_typescript::Dialect::Auto,
                    &dotfmt_typescript::Options {
                        fix: true,
                        unsafe_fixes: true,
                        type_aware: false,
                        organize,
                        project_analysis,
                        type_diagnostics: Vec::new(),
                    },
                )
            };
            if wants_quickfix {
                state.check()?;
                let analysis = match analyze(false) {
                    Ok(analysis) => analysis,
                    Err(error) => {
                        self.publish_fatal(&uri, document.text(), document.version, &[error]);
                        return Ok(Vec::new());
                    }
                };
                quickfixes = select_fixes(action_mode, &selection, &analysis.fixes)
                    .into_iter()
                    .cloned()
                    .collect();
            }
            if wants_fix_all || wants_organize {
                state.check()?;
                let analysis = match analyze(true) {
                    Ok(analysis) => analysis,
                    Err(error) => {
                        self.publish_fatal(&uri, document.text(), document.version, &[error]);
                        return Ok(Vec::new());
                    }
                };
                action_fixes = select_fixes(action_mode, &selection, &analysis.fixes)
                    .into_iter()
                    .cloned()
                    .collect();
            }
        }
        let session = self.workspace.session(&path);
        let mut session = session.lock().unwrap_or_else(|error| error.into_inner());
        let mut format = None;
        let mut fix_all = None;
        let mut organize = None;
        if wants_fix_all || wants_organize || wants_format {
            state.check()?;
            let organize_fixes = dedupe_identical_fixes(
                action_fixes
                    .iter()
                    .filter(|fix| {
                        fix.applicability == Applicability::Safe
                            && fix.kind.contains("organizeImports")
                    })
                    .collect(),
            );
            let other_safe: Vec<&Fix> = action_fixes
                .iter()
                .filter(|fix| {
                    fix.applicability == Applicability::Safe
                        && !fix.kind.contains("organizeImports")
                })
                .collect();
            let other_safe = without_covered(other_safe, &organize_fixes);
            let mut safe_fixes = organize_fixes.clone();
            safe_fixes.extend(other_safe);
            let mut formatted = |source: &str| match analysis::format_with_dialect(
                &mut session,
                &path,
                source,
                languages.clone(),
                false,
                dialect,
            ) {
                Ok(text) => Some(text),
                Err(errors) => {
                    self.publish_fatal(&uri, document.text(), document.version, &errors);
                    None
                }
            };
            let apply_selected = |selected: &[&Fix]| -> Option<String> {
                if selected.is_empty() {
                    return Some(document.text().to_owned());
                }
                match apply_fixes(document.text(), selected) {
                    Ok(text) => Some(text),
                    Err(error) => {
                        self.log(format!("apply fixes: {error}"));
                        None
                    }
                }
            };
            let plain = formatted(document.text());
            if wants_format {
                format = plain.clone();
            }
            if wants_fix_all {
                fix_all = match apply_selected(&safe_fixes) {
                    Some(source) if source != document.text() => formatted(&source),
                    Some(_) => plain.clone(),
                    None => plain.clone(),
                };
            }
            if wants_organize {
                organize = match apply_selected(&organize_fixes) {
                    Some(source) if source != document.text() => formatted(&source),
                    Some(_) => plain.clone(),
                    None => plain,
                };
            }
        }
        state.check()?;
        self.ensure_current(&uri, document.version)?;
        let mut found = actions::code_actions(&actions::Context {
            document: &document,
            uri: &uri,
            range: params.range,
            only,
            trusted: self.trusted(),
            fixes: &quickfixes,
            format: format.as_deref(),
            fix_all: fix_all.as_deref(),
            organize: organize.as_deref(),
            capabilities: self.capabilities,
        });
        if wants_quickfix && config::is_config(Some(&path), document.language()) {
            found.extend(config::quickfixes(
                &document,
                &uri,
                &path,
                &self.workspace,
                params.range,
                self.capabilities,
            ));
        }
        Ok(found)
    }

    fn tailwind_sort_edits(
        &self,
        uri: &Uri,
        document: &Document,
    ) -> std::result::Result<Option<Vec<TextEdit>>, RpcError> {
        let path = self.path(uri, document)?;
        let language = Language::for_path(&path)
            .or_else(|| analysis::language_for(document.language()))
            .ok_or_else(|| RpcError::invalid_params("buffer has no dotfmt language"))?;
        let Some(context) = self.tailwind_context(&path, language) else {
            return Ok(None);
        };
        if let Some(error) = context.status.error {
            return Err(RpcError {
                code: ErrorCode::RequestFailed as i32,
                message: format!("tailwind order: {error}"),
            });
        }
        let Some(sorter) = context.sorter else {
            return Ok(None);
        };
        let sorted = tailwind::sort_only(document.text(), language, &sorter);
        let edits = edits::minimal(document.text(), &sorted);
        if edits.is_empty() {
            return Ok(None);
        }
        Ok(Some(edits::text_edits(document, &edits)))
    }

    fn execute(
        self: &Arc<Self>,
        params: ExecuteCommandParams,
        state: &RequestState,
    ) -> std::result::Result<Value, RpcError> {
        let command = params.command.as_str();
        if command == RELOAD_CONFIG {
            self.reload_all();
            self.pull_settings();
            return Ok(Value::Null);
        }
        let argument = params.arguments.first();
        if command == EXPLAIN {
            let value = match argument {
                Some(Value::Object(_)) => argument.cloned().unwrap_or(Value::Null),
                Some(Value::String(uri)) => json!({
                    "textDocument": { "uri": uri },
                    "languageId": params.arguments.get(1).and_then(Value::as_str),
                }),
                _ => Value::Null,
            };
            return self.explain(value);
        }
        let uri: Uri = argument
            .and_then(Value::as_str)
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| RpcError::invalid_params("command needs a document URI"))?;
        if command == SORT_TAILWIND {
            let document = self.document(&uri)?;
            state.check()?;
            let Some(edits) = self.tailwind_sort_edits(&uri, &document)? else {
                return Ok(Value::Null);
            };
            self.ensure_current(&uri, document.version)?;
            let edit =
                actions::workspace_edit(&document, &uri, edits, command, false, self.capabilities);
            return self
                .client
                .request("workspace/applyEdit", json!({ "edit": edit }))
                .map_err(|error| RpcError {
                    code: ErrorCode::RequestFailed as i32,
                    message: format!("apply edit: {error}"),
                });
        }
        let document = self.document(&uri)?;
        let path = self.path(&uri, &document)?;
        let languages = analysis::forced(&path, &uri, document.language());
        let session = self.workspace.session(&path);
        let mut session = session.lock().unwrap_or_else(|error| error.into_inner());
        let text = match command {
            FIX_ALL => {
                let requested = params
                    .arguments
                    .get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("safe");
                let mode = if !self.trusted() || requested != "unsafe" {
                    FixMode::Safe
                } else {
                    FixMode::Unsafe
                };
                analysis::inspect(&mut session, &path, document.text(), languages, mode)
                    .map(|inspection| inspection.after)
            }
            ORGANIZE_IMPORTS => analysis::organize(&mut session, &path, document.text(), languages),
            _ => {
                return Err(RpcError {
                    code: ErrorCode::MethodNotFound as i32,
                    message: format!("unhandled command: {command}"),
                });
            }
        };
        let text = text.map_err(|errors| RpcError {
            code: ErrorCode::RequestFailed as i32,
            message: errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        })?;
        drop(session);
        state.check()?;
        self.ensure_current(&uri, document.version)?;
        let edit =
            actions::workspace_edit_text(&document, &uri, &text, command, false, self.capabilities);
        self.client
            .request("workspace/applyEdit", json!({ "edit": edit }))
            .map_err(|error| RpcError {
                code: ErrorCode::RequestFailed as i32,
                message: format!("apply edit: {error}"),
            })
    }

    fn format_text(&self, value: Value) -> std::result::Result<Value, RpcError> {
        let params: FormatTextParams = parse(&value)?;
        let language = match params.language_id.as_deref() {
            Some(language_id) => Some(analysis::language_for(language_id).ok_or_else(|| {
                RpcError::invalid_params(format!("unknown languageId: {language_id}"))
            })?),
            None => None,
        };
        let uri = params
            .uri
            .as_deref()
            .map(str::parse::<Uri>)
            .transpose()
            .map_err(|error| RpcError::invalid_params(error.to_string()))?;
        let path = match (&uri, params.language_id.as_deref()) {
            (Some(uri), language_id) => analysis::buffer_path(uri, language_id.unwrap_or_default())
                .or_else(|| uri::path(uri)),
            (None, Some(language_id)) => analysis::stdin_path(language_id),
            (None, None) => None,
        }
        .ok_or_else(|| RpcError::invalid_params("formatText needs a uri or languageId"))?;
        let languages = language.into_iter().collect();
        let dialect = analysis::dialect_hint(params.language_id.as_deref().unwrap_or_default());
        let session = self.workspace.session(&path);
        let mut session = session.lock().unwrap_or_else(|error| error.into_inner());
        let text = analysis::format_with_dialect(
            &mut session,
            &path,
            &params.text,
            languages,
            false,
            dialect,
        )
        .map_err(|errors| RpcError {
            code: ErrorCode::RequestFailed as i32,
            message: errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        })?;
        Ok(json!(text))
    }

    fn languages(&self, value: Value) -> std::result::Result<Value, RpcError> {
        let root = language_root(&self.workspace, &value);
        let overlay = self
            .settings
            .overlay_for_root(&root)
            .map(|overlay| (*overlay).clone());
        let resolver =
            Resolver::with_paths_overlay(root.clone(), self.global_config.clone(), overlay);
        let effective = resolver.for_directory(&root).map_err(|error| RpcError {
            code: ErrorCode::RequestFailed as i32,
            message: error.to_string(),
        })?;
        let languages: Vec<&str> = effective
            .languages
            .iter()
            .filter(|(_, config)| config.enabled)
            .map(|(language, _)| language.name())
            .collect();
        Ok(json!(languages))
    }

    fn explain(&self, value: Value) -> std::result::Result<Value, RpcError> {
        let params: ExplainParams = parse(&value)?;
        let language_id = params.language_id.as_deref().unwrap_or("");
        let path = analysis::buffer_path(&params.text_document.uri, language_id)
            .ok_or_else(|| RpcError::invalid_params("buffer has no dotfmt language"))?;
        let languages = analysis::forced(&path, &params.text_document.uri, language_id);
        let session = self.workspace.session(&path);
        let mut session = session.lock().unwrap_or_else(|error| error.into_inner());
        let explanation = session.explain(&path, languages, None);
        drop(session);
        match explanation {
            Ok(explanation) => {
                let mut value = json!({
                    "configs": explanation.sources.iter().map(|path| path.display().to_string()).collect::<Vec<_>>(),
                });
                match explanation.selection {
                    Selection::Language(language) => {
                        value["language"] = json!(language.name());
                    }
                    Selection::Disabled(language) => {
                        value["language"] = json!(language.name());
                        value["skipped"] = json!("disabled");
                    }
                    Selection::Excluded => {
                        value["skipped"] = json!("excluded");
                    }
                    Selection::Unmapped => {
                        value["skipped"] = json!("unmapped");
                    }
                }
                if let Some(dialect) = explanation.dialect {
                    value["dialect"] = json!(dialect);
                }
                let forced = analysis::dialect_hint(language_id);
                if explanation.selection == Selection::Language(Language::Ini)
                    && let Some(dialect) = forced
                {
                    value["dialect"] = json!(dialect);
                }
                if explanation.selection == Selection::Language(Language::Css)
                    && (forced == Some(Dialect::Tailwind.name())
                        || matches!(explanation.dialect, None | Some("css"))
                            && self
                                .explain_text(&params.text_document.uri)
                                .is_some_and(|text| {
                                    Dialect::detect(&text) == Some(Dialect::Tailwind)
                                }))
                {
                    value["dialect"] = json!(Dialect::Tailwind.name());
                }
                if let Some(language) =
                    Language::for_path(&path).or_else(|| analysis::language_for(language_id))
                    && let Some(context) = self.tailwind_context(&path, language)
                {
                    let tailwind_dialect = value["dialect"] == json!(Dialect::Tailwind.name());
                    let discovered = context.status.stylesheet.is_some()
                        || context.status.version.is_some()
                        || context.status.error.is_some();
                    if tailwind_dialect || discovered {
                        value["tailwind"] = context.status.json();
                    }
                }
                Ok(value)
            }
            Err(errors) => Ok(json!({
                "configs": [],
                "error": errors.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"),
            })),
        }
    }

    fn notify(self: &Arc<Self>, notification: Notification) {
        match notification.method.as_str() {
            "initialized" => self.register_watchers(),
            DidOpenTextDocument::METHOD => {
                if let Ok(params) =
                    serde_json::from_value::<DidOpenTextDocumentParams>(notification.params)
                {
                    let item = params.text_document;
                    let is_supported = supported(&item.uri, &item.language_id);
                    let language = item.language_id;
                    let document = Document::new(item.text, language, item.version);
                    self.documents
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .open(item.uri.clone(), document.clone());
                    if !is_supported {
                        return;
                    }
                    let path = self.document_path(&item.uri, &document);
                    self.diagnostics.forget(item.uri.clone());
                    self.diagnostics
                        .schedule(&document, path.clone(), item.uri.clone(), false);
                    self.schedule_tsc(item.uri);
                    if let Some(root) = self.workspace.containing_root(&path)
                        && (!self.settings.has_folder(&root)
                            || self
                                .folder_requests
                                .lock()
                                .unwrap_or_else(|error| error.into_inner())
                                .contains(&root))
                    {
                        self.request_folder(root);
                    }
                }
            }
            DidChangeTextDocument::METHOD => {
                if let Ok(params) =
                    serde_json::from_value::<DidChangeTextDocumentParams>(notification.params)
                {
                    let uri = params.text_document.uri;
                    let version = params.text_document.version;
                    let outcome = {
                        let mut documents = self
                            .documents
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        match documents.get_mut(&uri) {
                            None => None,
                            Some(document) if version <= document.version => {
                                Some(Err(document.version))
                            }
                            Some(document) => {
                                document.version = version;
                                let mut failed = false;
                                for change in params.content_changes {
                                    if !document.change(change) {
                                        failed = true;
                                        break;
                                    }
                                }
                                Some(Ok((document.clone(), failed)))
                            }
                        }
                    };
                    match outcome {
                        None => {}
                        Some(Err(current)) => {
                            self.log(format!(
                                "ignoring didChange for {} version {version} that does not advance the current version {current}",
                                uri.as_str()
                            ));
                        }
                        Some(Ok((_, true))) => {
                            self.log(format!(
                                "incremental didChange for {} could not be applied; document is desynchronised until reopen",
                                uri.as_str()
                            ));
                            self.diagnostics.clear(uri.clone());
                            self.diagnostics.clear_tsc_uri(uri);
                        }
                        Some(Ok((snapshot, false))) => {
                            self.diagnostics.clear_tsc_uri(uri.clone());
                            if supported(&uri, snapshot.language())
                                && let Some(path) = analysis::buffer_path(&uri, snapshot.language())
                            {
                                self.diagnostics.schedule(&snapshot, path, uri, true);
                            }
                        }
                    }
                }
            }
            DidCloseTextDocument::METHOD => {
                if let Ok(params) =
                    serde_json::from_value::<DidCloseTextDocumentParams>(notification.params)
                {
                    let settings = self.settings_for_uri(&params.text_document.uri);
                    self.documents
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .close(&params.text_document.uri);
                    self.diagnostics.clear(params.text_document.uri.clone());
                    if settings.tsc_scope == crate::settings::TscScope::Open {
                        self.diagnostics.clear_tsc_uri(params.text_document.uri);
                    }
                }
            }
            DidSaveTextDocument::METHOD => {
                if let Ok(params) =
                    serde_json::from_value::<DidSaveTextDocumentParams>(notification.params)
                {
                    let uri = params.text_document.uri;
                    let snapshot = {
                        let mut documents = self
                            .documents
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        let Some(document) = documents.get_mut(&uri) else {
                            return;
                        };
                        if let Some(text) = params.text {
                            document.change(lsp_types::TextDocumentContentChangeEvent {
                                range: None,
                                range_length: None,
                                text,
                            });
                        }
                        document.clone()
                    };
                    if supported(&uri, snapshot.language())
                        && let Some(path) = analysis::buffer_path(&uri, snapshot.language())
                    {
                        self.diagnostics
                            .schedule(&snapshot, path.clone(), uri.clone(), false);
                        if let Some(root) = dotfmt_typescript::project::discover_root(&path) {
                            dotfmt_typescript::project::invalidate_root(&root);
                        }
                    }
                    self.schedule_tsc(uri);
                }
            }
            DidChangeConfiguration::METHOD => {
                if self.supports_configuration {
                    self.pull_settings();
                } else if let Ok(params) =
                    serde_json::from_value::<DidChangeConfigurationParams>(notification.params)
                {
                    self.configure_push(&params.settings);
                }
            }
            DidChangeWatchedFiles::METHOD => {
                if let Ok(params) =
                    serde_json::from_value::<DidChangeWatchedFilesParams>(notification.params)
                {
                    let global_config = self.global_config.clone();
                    let mut config_roots = HashSet::new();
                    let mut config_paths = Vec::new();
                    let mut tsc_paths = Vec::new();
                    let mut tsc_roots = HashSet::new();
                    let mut all_config = false;
                    let mut all_tsc = false;
                    let mut tailwind_changed = false;
                    for change in &params.changes {
                        let Some(path) = uri::path(&change.uri) else {
                            continue;
                        };
                        tailwind_changed |= is_tailwind_dependency(&path);
                        let root = self.workspace.containing_root(&path);
                        if is_config_file(&path) {
                            config_paths.push(path.clone());
                            match root {
                                Some(root) if global_config.as_deref() != Some(path.as_path()) => {
                                    config_roots.insert(root);
                                }
                                _ => all_config = true,
                            }
                        } else {
                            tsc_paths.push(path.clone());
                            match root {
                                Some(root) => {
                                    tsc_roots.insert(root);
                                }
                                None => all_tsc = true,
                            }
                        }
                    }
                    if tailwind_changed {
                        dotfmt_tailwind::project::invalidate_caches();
                    }
                    if all_config {
                        self.reload_all();
                    } else {
                        for root in &config_roots {
                            self.reload_folder(root);
                        }
                    }
                    if !all_config {
                        for path in &tsc_paths {
                            let _ = self.tsc.invalidate_path(path);
                        }
                        if all_tsc {
                            self.reschedule_tsc(None);
                        } else {
                            for root in tsc_roots {
                                self.reschedule_tsc(Some(&root));
                            }
                        }
                        for path in &config_paths {
                            self.tsc.invalidate_path_except(path, &config_roots);
                        }
                    }
                }
            }
            DidChangeWorkspaceFolders::METHOD => {
                if let Ok(params) =
                    serde_json::from_value::<DidChangeWorkspaceFoldersParams>(notification.params)
                {
                    let mut roots = self.workspace.roots();
                    let mut removed = Vec::new();
                    let mut added = Vec::new();
                    for folder in params.event.removed {
                        let Some(path) = uri::path(&folder.uri) else {
                            continue;
                        };
                        let root = crate::workspace::normalize(&path);
                        roots.retain(|candidate| candidate != &root);
                        self.settings.remove_folder(&root);
                        self.settings_epoch.fetch_add(1, Ordering::SeqCst);
                        self.folder_requests
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .remove(&root);
                        removed.push(root);
                    }
                    for folder in params.event.added {
                        let Some(path) = uri::path(&folder.uri) else {
                            continue;
                        };
                        let root = crate::workspace::normalize(&path);
                        roots.push(path);
                        if !self.settings.has_folder(&root) {
                            self.settings.set_folder(root.clone(), Settings::default());
                        }
                        self.settings
                            .set_folder_overlay(root.clone(), Arc::new(empty_overlay(&root)));
                        added.push(root);
                    }
                    self.workspace.set_roots(roots);
                    for root in removed {
                        self.remove_folder(&root);
                    }
                    let added_any = !added.is_empty();
                    for root in added {
                        self.reload_folder(&root);
                    }
                    if added_any {
                        self.pull_settings();
                    }
                }
            }
            _ => {}
        }
    }

    fn register_watchers(&self) {
        if self.watchers_registered.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut watchers = vec![
            json!({ "globPattern": "**/dotfmt.dotfile" }),
            json!({ "globPattern": "**/.prettierignore" }),
            json!({ "globPattern": "**/tsconfig*.json" }),
            json!({ "globPattern": "**/jsconfig*.json" }),
            json!({ "globPattern": "**/package.json" }),
            json!({ "globPattern": "**/package-lock.json" }),
            json!({ "globPattern": "**/pnpm-lock.yaml" }),
            json!({ "globPattern": "**/pnpm-workspace.yaml" }),
            json!({ "globPattern": "**/lerna.json" }),
            json!({ "globPattern": "**/yarn.lock" }),
            json!({ "globPattern": "**/bun.lock" }),
            json!({ "globPattern": "**/bun.lockb" }),
            json!({ "globPattern": "**/*.css" }),
            json!({ "globPattern": "**/tailwind.config.*" }),
        ];
        if let Some(global) = &self.global_config {
            match (global.parent(), global.file_name()) {
                (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
                    watchers.push(json!({
                        "globPattern": {
                            "baseUri": uri::from_path(parent),
                            "pattern": name.to_string_lossy(),
                        }
                    }));
                }
                _ => watchers.push(json!({ "globPattern": global.display().to_string() })),
            }
        }
        let mut registrations = vec![json!({
            "id": "dotfmt-watched-files",
            "method": "workspace/didChangeWatchedFiles",
            "registerOptions": { "watchers": watchers },
        })];
        registrations.extend(self.features.registrations());
        let params = json!({ "registrations": registrations });
        if let Err(error) = self
            .client
            .send_request("client/registerCapability", params)
        {
            self.log(format!("register capabilities: {error}"));
        }
    }

    fn document_path(&self, uri: &Uri, document: &Document) -> PathBuf {
        analysis::buffer_path(uri, document.language()).unwrap_or_else(|| PathBuf::from("stdin"))
    }

    fn schedule_tsc(&self, uri: Uri) {
        if !self.trusted() {
            return;
        }
        let Some(path) = uri::path(&uri) else {
            return;
        };
        if !analysis::is_typescript(&path) {
            return;
        }
        let settings = self.settings_for(&path);
        if !settings.type_aware {
            return;
        }
        self.tsc
            .schedule(path.clone(), self.workspace.root_for(&path), settings);
    }

    fn publish_fatal(
        &self,
        uri: &Uri,
        text: &str,
        version: i32,
        errors: &[dotfmt_core::diagnostic::Diagnostic],
    ) {
        if self.settings_for_uri(uri).syntax_diagnostics {
            let language = self
                .documents
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(uri)
                .map(|document| document.language().to_owned())
                .unwrap_or_default();
            self.diagnostics
                .publish_fatal(uri.clone(), &language, text, version, errors);
        } else {
            self.diagnostics.clear(uri.clone());
        }
        let root = uri::path(uri)
            .map_or_else(|| PathBuf::from("."), |path| self.workspace.root_for(&path));
        let mut messages = Vec::new();
        {
            let mut logged = self
                .logged_configuration_errors
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            for error in errors {
                let message = error.to_string();
                if error.kind != DiagnosticKind::Configuration
                    || logged
                        .entry(root.clone())
                        .or_default()
                        .insert(message.clone())
                {
                    messages.push(message);
                }
            }
        }
        for message in messages {
            self.log(message);
        }
    }

    fn clear_configuration_errors(&self, root: Option<&Path>) {
        let mut logged = self
            .logged_configuration_errors
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match root {
            Some(root) => {
                logged.remove(&crate::workspace::normalize(root));
            }
            None => logged.clear(),
        }
    }

    fn doctor(&self) -> Value {
        let roots = self.workspace.roots();
        let default = self.settings.default_settings();
        let folders: Vec<(PathBuf, Settings)> = roots
            .iter()
            .map(|root| (root.clone(), self.settings_for_root(root)))
            .collect();
        let projects = if self.trusted() {
            self.tsc.status(&folders)
        } else {
            self.tsc.status_untrusted(&folders)
        };
        json!({
            "server": {
                "name": "dotfmt-lsp",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "trusted": self.trusted(),
            "typeAware": default.type_aware,
            "syntax": default.syntax_diagnostics,
            "tscScope": default.tsc_scope.as_str(),
            "default": settings_json(&default),
            "folders": folders
                .iter()
                .map(|(root, settings)| {
                    let mut value = settings_json(settings);
                    value["root"] = json!(root.display().to_string());
                    value
                })
                .collect::<Vec<_>>(),
            "roots": roots
                .iter()
                .map(|root| root.display().to_string())
                .collect::<Vec<_>>(),
            "projects": projects
                .iter()
                .map(|project| json!({
                    "root": project.root.display().to_string(),
                    "project": project.project.display().to_string(),
                    "tsconfig": project
                        .tsconfig
                        .as_ref()
                        .map(|path| path.display().to_string()),
                    "compiler": project
                        .compiler
                        .as_ref()
                        .map(|path| path.display().to_string()),
                    "version": project.version,
                    "state": project.state,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

fn related_reports(merged: &Merged) -> Option<HashMap<Uri, DocumentDiagnosticReportKind>> {
    (!merged.related_documents.is_empty()).then(|| {
        merged
            .related_documents
            .iter()
            .map(|(uri, diagnostics)| {
                (
                    uri.clone(),
                    DocumentDiagnosticReportKind::Full(FullDocumentDiagnosticReport {
                        result_id: None,
                        items: diagnostics.clone(),
                    }),
                )
            })
            .collect()
    })
}

fn language_root(workspace: &Workspace, value: &Value) -> PathBuf {
    let scope = value
        .get("scopeUri")
        .or_else(|| value.get("uri"))
        .or_else(|| {
            value
                .get("textDocument")
                .and_then(|document| document.get("uri"))
        })
        .or_else(|| value.is_string().then_some(value));
    let supplied = scope
        .and_then(Value::as_str)
        .and_then(|uri| uri.parse::<Uri>().ok())
        .and_then(|uri| uri::path(&uri));
    let root = supplied
        .map(|path| workspace.root_for(&path))
        .or_else(|| workspace.roots().first().cloned())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    crate::workspace::normalize(&root)
}

fn settings_json(settings: &Settings) -> Value {
    json!({
        "typeAware": settings.type_aware,
        "syntax": settings.syntax_diagnostics,
        "tscScope": settings.tsc_scope.as_str(),
        "debounceMs": settings.debounce_ms,
        "fixesOnSave": settings.fixes_on_save.as_str(),
        "tsdk": settings.tsdk.as_ref().map(|path| path.display().to_string()),
        "hasFormat": settings.format.is_some(),
        "hasFormatExtra": settings.format_extra.as_ref().is_some_and(|extra| !is_empty_object(extra)),
    })
}

fn overlay_value(settings: &Settings) -> Option<Value> {
    let extra = settings
        .format_extra
        .as_ref()
        .filter(|extra| !is_empty_object(extra));
    match (settings.format.as_ref(), extra) {
        (None, None) => None,
        (Some(format), None) => Some(format.clone()),
        (None, Some(extra)) => Some(extra.clone()),
        (Some(format), Some(extra)) => Some(merge_overlay(extra.clone(), format.clone())),
    }
}

fn is_empty_object(value: &Value) -> bool {
    value.as_object().is_some_and(serde_json::Map::is_empty)
}

fn merge_overlay(base: Value, over: Value) -> Value {
    match (base, over) {
        (Value::Object(mut base), Value::Object(over)) => {
            for (key, value) in over {
                let merged = match base.remove(&key) {
                    Some(existing) => merge_overlay(existing, value),
                    None => value,
                };
                base.insert(key, merged);
            }
            Value::Object(base)
        }
        (_, over) => over,
    }
}

fn empty_overlay(root: &Path) -> ConfigOverlay {
    ConfigOverlay::from_json(&json!({}), root).expect("an empty overlay is valid")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FormatTextParams {
    text: String,
    language_id: Option<String>,
    uri: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExplainParams {
    text_document: lsp_types::TextDocumentIdentifier,
    language_id: Option<String>,
}

#[derive(Deserialize)]
struct CancelParams {
    id: NumberOrString,
}

#[derive(Debug)]
struct RpcError {
    code: i32,
    message: String,
}

impl RpcError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::InvalidParams as i32,
            message: message.into(),
        }
    }

    fn content_modified(message: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::ContentModified as i32,
            message: message.into(),
        }
    }

    fn request_cancelled() -> Self {
        Self {
            code: ErrorCode::RequestCanceled as i32,
            message: "request cancelled".into(),
        }
    }
}

fn parse<T: DeserializeOwned>(value: &Value) -> std::result::Result<T, RpcError> {
    serde_json::from_value(value.clone())
        .map_err(|error| RpcError::invalid_params(error.to_string()))
}

fn coalesce_key(method: &str, params: &Value) -> Option<CoalesceKey> {
    let target = match method {
        Formatting::METHOD => "format".to_owned(),
        RangeFormatting::METHOD => {
            format!("rangeFormat:{}", params.get("range").map(Value::to_string)?)
        }
        RangesFormatting::METHOD => {
            format!(
                "rangesFormat:{}",
                params.get("ranges").map(Value::to_string)?
            )
        }
        OnTypeFormatting::METHOD => {
            format!("onType:{}", params.get("position").map(Value::to_string)?)
        }
        _ => return None,
    };
    let uri = params
        .get("textDocument")
        .and_then(|document| document.get("uri"))
        .and_then(Value::as_str)
        .and_then(|uri| uri.parse().ok())?;
    Some((uri, target))
}

fn supported(uri: &Uri, language_id: &str) -> bool {
    uri::path(uri)
        .and_then(|path| Language::for_path(&path))
        .is_some()
        || analysis::language_for(language_id).is_some()
}

fn is_config_file(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("dotfmt.dotfile" | ".prettierignore")
    )
}

fn is_tailwind_dependency(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
        || path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.starts_with("tailwind.config.")
                    || matches!(
                        name,
                        "package.json"
                            | "package-lock.json"
                            | "pnpm-lock.yaml"
                            | "pnpm-workspace.yaml"
                            | "lerna.json"
                            | "yarn.lock"
                            | "bun.lock"
                            | "bun.lockb"
                    )
            })
}

fn capabilities(pull: bool, features: ConfigFeatures) -> ServerCapabilities {
    ServerCapabilities {
        completion_provider: (!features.dynamic_completion).then(|| CompletionOptions {
            trigger_characters: Some(config::TRIGGERS.map(str::to_owned).to_vec()),
            ..CompletionOptions::default()
        }),
        hover_provider: (!features.dynamic_hover).then_some(HoverProviderCapability::Simple(true)),
        document_symbol_provider: (!features.dynamic_symbols).then_some(OneOf::Left(true)),
        folding_range_provider: (!features.dynamic_folding)
            .then_some(FoldingRangeProviderCapability::Simple(true)),
        diagnostic_provider: pull.then(|| {
            DiagnosticServerCapabilities::Options(DiagnosticOptions {
                identifier: Some("dotfmt".into()),
                inter_file_dependencies: true,
                workspace_diagnostics: false,
                ..DiagnosticOptions::default()
            })
        }),
        position_encoding: Some(PositionEncodingKind::UTF16),
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::INCREMENTAL),
                will_save: Some(true),
                will_save_wait_until: Some(true),
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                    include_text: Some(false),
                })),
            },
        )),
        document_formatting_provider: Some(OneOf::Left(true)),
        document_range_formatting_provider: Some(OneOf::Left(true)),
        document_on_type_formatting_provider: Some(DocumentOnTypeFormattingOptions {
            first_trigger_character: ";".into(),
            more_trigger_character: Some(vec!["}".into()]),
        }),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![
                CodeActionKind::QUICKFIX,
                CodeActionKind::from(actions::FIX_ALL),
                CodeActionKind::from(actions::ORGANIZE_IMPORTS),
                CodeActionKind::from(actions::FORMAT),
            ]),
            resolve_provider: Some(false),
            ..CodeActionOptions::default()
        })),
        execute_command_provider: Some(ExecuteCommandOptions {
            commands: COMMANDS
                .iter()
                .map(|command| (*command).to_owned())
                .collect(),
            ..ExecuteCommandOptions::default()
        }),
        workspace: Some(WorkspaceServerCapabilities {
            workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                supported: Some(true),
                change_notifications: Some(OneOf::Left(true)),
            }),
            file_operations: None,
        }),
        ..ServerCapabilities::default()
    }
}

fn workspace_roots(params: &InitializeParams) -> Vec<PathBuf> {
    if let Some(folders) = &params.workspace_folders
        && !folders.is_empty()
    {
        return folders
            .iter()
            .filter_map(|folder| uri::path(&folder.uri))
            .collect();
    }
    #[allow(deprecated)]
    params
        .root_uri
        .as_ref()
        .and_then(uri::path)
        .into_iter()
        .collect()
}

fn block(document: &Document, position: lsp_types::Position) -> Range {
    let line = (position.line as usize).min(document.line_count().saturating_sub(1));
    let mut first = line;
    while first > 0 && line - first < 40 && !document.line_text(first - 1).trim().is_empty() {
        first -= 1;
    }
    let count = document.line_count();
    let mut last = line.min(count.saturating_sub(1));
    while last + 1 < count && last - line < 40 && !document.line_text(last + 1).trim().is_empty() {
        last += 1;
    }
    document.lsp_range(&document.line_range(first, last))
}

fn expanded_ranges(
    document: &Document,
    path: &Path,
    ranges: &[Range],
) -> Vec<std::ops::Range<usize>> {
    let dialect = dotfmt_typescript::Dialect::for_path(path);
    ranges
        .iter()
        .filter_map(|range| {
            let range = document.range(*range)?;
            let range = match dialect {
                Some(dialect) => dotfmt_typescript::expand_range(
                    path,
                    document.text(),
                    range.start,
                    range.end,
                    dialect,
                )
                .map_or(range, |(start, end)| start..end),
                None => range,
            };
            Some(full_lines(document, range))
        })
        .collect()
}

fn dedupe_identical_fixes(fixes: Vec<&Fix>) -> Vec<&Fix> {
    let mut unique: Vec<&Fix> = Vec::new();
    for fix in fixes {
        if !unique.iter().any(|seen| seen.edits == fix.edits) {
            unique.push(fix);
        }
    }
    unique
}

fn without_covered<'a>(fixes: Vec<&'a Fix>, coverage: &[&Fix]) -> Vec<&'a Fix> {
    let covered: Vec<(usize, usize)> = coverage
        .iter()
        .flat_map(|fix| fix.edits.iter().map(|edit| (edit.start, edit.end)))
        .collect();
    fixes
        .into_iter()
        .filter(|fix| {
            !fix.edits.iter().any(|edit| {
                covered
                    .iter()
                    .any(|(start, end)| edit.start < *end && edit.end > *start)
            })
        })
        .collect()
}

fn full_lines(document: &Document, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let start = document.position(range.start);
    let end = document.position(range.end);
    let first = start.line as usize;
    let last = end.line as usize;
    let start = document.line_start(first);
    let end = if end.character == 0 && last > first {
        document.line_start(last)
    } else {
        document.line_start(last.saturating_add(1))
    };
    start..end.max(start)
}

fn on_type_range(document: &Document, path: &Path, position: lsp_types::Position) -> Range {
    let Some(dialect) = dotfmt_typescript::Dialect::for_path(path) else {
        return block(document, position);
    };
    let Some(offset) = document.offset(position) else {
        return block(document, position);
    };
    let Some((start, end)) =
        dotfmt_typescript::expand_range(path, document.text(), offset, offset, dialect)
    else {
        return block(document, position);
    };
    document.lsp_range(&(start..end))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use lsp_server::{Connection, Message, Notification, Request, RequestId};
    use serde_json::json;

    use super::*;

    fn receive_response(
        client: &Connection,
        id: &RequestId,
    ) -> std::result::Result<Value, lsp_server::ResponseError> {
        loop {
            let message = client
                .receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("server response");
            match message {
                Message::Response(response) if response.id == *id => {
                    return response.response_result;
                }
                Message::Response(_) | Message::Notification(_) | Message::Request(_) => continue,
            }
        }
    }

    fn global_config_options(global: &Path) -> [Value; 2] {
        [
            json!({ "trusted": true, "globalConfig": global }),
            json!({ "trusted": true, "dotfmt": { "globalConfig": global } }),
        ]
    }

    fn isolate_global_config(mut options: Value, root: &Path) -> Value {
        let explicit = options.get("globalConfig").is_some()
            || options
                .get("dotfmt")
                .and_then(|value| value.get("globalConfig"))
                .is_some();
        if explicit {
            return options;
        }
        if !options.is_object() {
            options = json!({});
        }
        options["globalConfig"] = json!(root.join(".dotfmt-test-global.dotfile"));
        options
    }

    fn server_with_options(
        root: &Path,
        options: Value,
    ) -> (Arc<Server>, crossbeam_channel::Receiver<Message>) {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let mut value = json!({
            "processId": null,
            "rootUri": uri::from_path(root),
            "capabilities": {},
        });
        value["initializationOptions"] = isolate_global_config(options, root);
        let params: InitializeParams = serde_json::from_value(value).unwrap();
        (Arc::new(Server::new(sender, &params)), receiver)
    }

    fn test_server(root: &Path) -> Arc<Server> {
        server_with_options(root, Value::Null).0
    }

    fn server_with_roots(
        roots: &[&Path],
        options: Value,
        capabilities: Value,
    ) -> (Arc<Server>, crossbeam_channel::Receiver<Message>) {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let folders: Vec<Value> = roots
            .iter()
            .enumerate()
            .map(|(index, root)| {
                json!({ "uri": uri::from_path(root), "name": format!("root-{index}") })
            })
            .collect();
        let mut value = json!({
            "processId": null,
            "capabilities": capabilities,
            "workspaceFolders": folders,
        });
        let root = roots.first().copied().unwrap_or_else(|| Path::new("."));
        value["initializationOptions"] = isolate_global_config(options, root);
        let params: InitializeParams = serde_json::from_value(value).unwrap();
        (Arc::new(Server::new(sender, &params)), receiver)
    }

    fn receive_request(client: &Connection, method: &str) -> Option<Request> {
        loop {
            match client.receiver.recv_timeout(Duration::from_secs(5)).ok()? {
                Message::Request(request) if request.method == method => return Some(request),
                _ => continue,
            }
        }
    }

    fn receive_notification(client: &Connection, method: &str) -> Option<lsp_server::Notification> {
        loop {
            let message = client.receiver.recv_timeout(Duration::from_secs(5)).ok()?;
            match message {
                Message::Notification(notification) if notification.method == method => {
                    return Some(notification);
                }
                Message::Response(_) | Message::Notification(_) | Message::Request(_) => continue,
            }
        }
    }

    fn receive_publish(
        receiver: &crossbeam_channel::Receiver<Message>,
        uri: &Uri,
        predicate: impl Fn(usize) -> bool,
    ) -> (Option<i32>, Vec<String>) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("published diagnostics");
            let message = receiver
                .recv_timeout(remaining)
                .expect("diagnostics message");
            let Message::Notification(notification) = message else {
                continue;
            };
            if notification.method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params: lsp_types::PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            if params.uri != *uri || !predicate(params.diagnostics.len()) {
                continue;
            }
            return (
                params.version,
                params
                    .diagnostics
                    .into_iter()
                    .map(|diagnostic| diagnostic.message)
                    .collect(),
            );
        }
    }

    fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
        let document = Document::new(text.into(), "typescript".into(), 1);
        let mut ranges: Vec<(std::ops::Range<usize>, String)> = edits
            .iter()
            .map(|edit| {
                (
                    document.range(edit.range).expect("edit range"),
                    edit.new_text.clone(),
                )
            })
            .collect();
        ranges.sort_by_key(|(range, _)| range.start);
        let mut output = text.to_owned();
        for (range, new_text) in ranges.into_iter().rev() {
            output.replace_range(range, &new_text);
        }
        output
    }

    fn code_actions_for(server: &Arc<Server>, uri: &Uri, only: Value) -> Vec<CodeActionOrCommand> {
        code_actions_for_range(
            server,
            uri,
            Range::new(
                lsp_types::Position::new(0, 0),
                lsp_types::Position::new(0, 40),
            ),
            only,
        )
    }

    fn code_actions_for_range(
        server: &Arc<Server>,
        uri: &Uri,
        range: Range,
        only: Value,
    ) -> Vec<CodeActionOrCommand> {
        let result = server
            .handle(
                CodeActionRequest::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "range": range,
                    "context": { "diagnostics": [], "only": only }
                }),
                &RequestState::default(),
            )
            .unwrap();
        serde_json::from_value(result).unwrap()
    }

    fn action_text(action: &CodeActionOrCommand, text: &str) -> Option<String> {
        let CodeActionOrCommand::CodeAction(action) = action else {
            return None;
        };
        let edit = action.edit.as_ref()?;
        if let Some(changes) = &edit.changes {
            return changes
                .values()
                .next()
                .map(|edits| apply_edits(text, edits));
        }
        let lsp_types::DocumentChanges::Edits(document_edits) = edit.document_changes.as_ref()?
        else {
            return None;
        };
        let edits: Vec<TextEdit> = document_edits
            .first()?
            .edits
            .iter()
            .map(|edit| match edit {
                lsp_types::OneOf::Left(edit) => edit.clone(),
                lsp_types::OneOf::Right(annotated) => annotated.text_edit.clone(),
            })
            .collect();
        Some(apply_edits(text, &edits))
    }

    fn action_titles(actions: &[CodeActionOrCommand]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|action| match action {
                CodeActionOrCommand::CodeAction(action) => Some(action.title.clone()),
                CodeActionOrCommand::Command(_) => None,
            })
            .collect()
    }

    fn unused_export_project(root: &Path) -> (PathBuf, Uri, String) {
        std::fs::write(root.join("package.json"), r#"{"private":true}"#).unwrap();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { remove_unused_exports = true\n type_aware = false }\n",
        )
        .unwrap();
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = "export const unused = 1;\n";
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        (path, uri, text.into())
    }

    #[test]
    fn serves_initialize_formatting_and_shutdown_over_channels() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "json {}\n").unwrap();
        let path = temporary.path().join("a.json");
        let uri = uri::from_path(&path);
        let root = uri::from_path(temporary.path());

        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": root,
                    "capabilities": {
                        "workspace": {
                            "workspaceEdit": { "documentChanges": true }
                        }
                    }
                }),
            )))
            .unwrap();
        let initialize = receive_response(&client, &RequestId::from(1)).unwrap();
        assert_eq!(
            initialize["capabilities"]["documentRangeFormattingProvider"]["rangesSupport"],
            json!(true)
        );
        assert_eq!(
            initialize["capabilities"]["documentOnTypeFormattingProvider"]["firstTriggerCharacter"],
            json!(";")
        );
        let kinds = initialize["capabilities"]["codeActionProvider"]["codeActionKinds"]
            .as_array()
            .unwrap();
        assert!(kinds.iter().any(|kind| kind == "quickfix"));
        assert!(kinds.iter().any(|kind| kind == "source.fixAll.dotfmt"));
        assert!(!kinds.iter().any(|kind| kind == "source.fixAll"));
        assert!(!kinds.iter().any(|kind| kind == "source.organizeImports"));

        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "textDocument/didOpen".into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "json",
                        "version": 1,
                        "text": "{\"a\":1}\n"
                    }
                }),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "dotfmt/explain".into(),
                json!({
                    "textDocument": { "uri": uri },
                    "languageId": "json"
                }),
            )))
            .unwrap();
        let explanation = receive_response(&client, &RequestId::from(2)).unwrap();
        assert_eq!(explanation["language"], json!("json"));
        let configs = explanation["configs"].as_array().unwrap();
        assert!(!configs.is_empty());
        assert!(configs.iter().any(|config| {
            config
                .as_str()
                .is_some_and(|config| config.ends_with("dotfmt.dotfile"))
        }));

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(3),
                "textDocument/formatting".into(),
                json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
            )))
            .unwrap();
        let formatted = receive_response(&client, &RequestId::from(3)).unwrap();
        let edits = formatted.as_array().expect("formatting edits");
        assert!(!edits.is_empty());
        assert!(
            edits.iter().any(|edit| edit["newText"]
                .as_str()
                .is_some_and(|text| text.contains("\"a\": 1"))),
            "{edits:?}"
        );

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(4),
                "textDocument/rangesFormatting".into(),
                json!({
                    "textDocument": { "uri": uri },
                    "ranges": [{
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 1, "character": 0 }
                    }],
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
            )))
            .unwrap();
        let ranged = receive_response(&client, &RequestId::from(4)).unwrap();
        assert!(!ranged.as_array().expect("range edits").is_empty());

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(5),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(5));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn initialization_options_provide_the_global_config_path() {
        let temporary = tempfile::tempdir().unwrap();
        let global = temporary.path().join("dotfmt.dotfile");
        std::fs::write(&global, "typescript {}\n").unwrap();
        for options in global_config_options(&global) {
            let (server, _receiver) = server_with_options(temporary.path(), options);
            assert_eq!(server.global_config.as_deref(), Some(global.as_path()));
        }
    }

    #[test]
    fn an_unconfigured_workspace_formats_with_default_languages() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let missing = temporary.path().join("missing/dotfmt.dotfile");
        let text = "{\"a\":1}\n";
        let path = root.join("a.json");
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "json".into(), 1);
        let (server, _receiver) =
            server_with_options(root, json!({ "trusted": true, "globalConfig": missing }));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = server
            .format_document(&uri, &document, &[], false, None)
            .unwrap();
        assert!(!edits.is_empty(), "default languages did not format json");
        assert_eq!(apply_edits(text, &edits), "{\n  \"a\": 1\n}\n");
    }

    #[test]
    fn initialization_global_config_formats_without_environment() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("workspace");
        std::fs::create_dir_all(&root).unwrap();
        let global = temporary.path().join("global/dotfmt.dotfile");
        std::fs::create_dir_all(global.parent().unwrap()).unwrap();
        std::fs::write(&global, "json {}\n").unwrap();
        let text = "{\"a\":1}\n";
        let path = root.join("a.json");
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "json".into(), 1);
        for options in global_config_options(&global) {
            let (server, _receiver) = server_with_options(&root, options);
            server
                .documents
                .lock()
                .unwrap()
                .open(uri.clone(), document.clone());
            {
                let session = server.workspace.session(&path);
                let mut session = session.lock().unwrap();
                let explanation = session.explain(&path, Vec::new(), None).unwrap();
                assert_eq!(explanation.sources, vec![global.clone()]);
            }
            let edits = server
                .format_document(&uri, &document, &[], false, None)
                .unwrap();
            assert!(!edits.is_empty(), "the global config did not enable json");
            assert_eq!(apply_edits(text, &edits), "{\n  \"a\": 1\n}\n");
        }
    }

    #[test]
    fn configuration_errors_log_once_per_root_and_remain_in_explain() {
        let temporary = tempfile::tempdir().unwrap();
        let root_a = temporary.path().join("a");
        let root_b = temporary.path().join("b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        for root in [&root_a, &root_b] {
            std::fs::write(root.join("dotfmt.dotfile"), "json { enabled = false }\n").unwrap();
        }
        let missing = temporary.path().join("missing/dotfmt.dotfile");
        let (server, receiver) = server_with_roots(
            &[&root_a, &root_b],
            json!({ "trusted": true, "globalConfig": missing }),
            json!({}),
        );
        let text = "{\"a\":1}\n";
        let uri_a = uri::from_path(&root_a.join("a.json"));
        let uri_b = uri::from_path(&root_b.join("b.json"));
        let document = Document::new(text.into(), "json".into(), 1);
        {
            let mut documents = server.documents.lock().unwrap();
            documents.open(uri_a.clone(), document.clone());
            documents.open(uri_b.clone(), document.clone());
        }
        for _ in 0..2 {
            for uri in [&uri_a, &uri_b] {
                let edits = server
                    .format_document(uri, &document, &[], false, None)
                    .unwrap();
                assert!(edits.is_empty(), "missing configuration produced edits");
            }
        }
        let logs: Vec<String> = receiver
            .try_iter()
            .filter_map(|message| match message {
                Message::Notification(notification)
                    if notification.method == "window/logMessage" =>
                {
                    notification.params["message"]
                        .as_str()
                        .map(ToOwned::to_owned)
                }
                _ => None,
            })
            .collect();
        assert_eq!(logs.len(), 2, "{logs:?}");
        assert!(
            logs.iter()
                .all(|log| log.contains("no configured languages")),
            "{logs:?}"
        );

        let explanation = server
            .explain(json!({
                "textDocument": { "uri": uri_a },
                "languageId": "json",
            }))
            .unwrap();
        assert!(
            explanation["error"]
                .as_str()
                .is_some_and(|error| error.contains("no configured languages")),
            "{explanation:?}"
        );
    }

    #[test]
    fn ssh_config_mode_uses_the_ssh_dialect_for_any_filename() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "ini {}\nconf {}\n").unwrap();
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        let text = "Host x\nUser=root\nHostName   h\n";
        for name in ["ssh_config", "config.backup", "ssh.config"] {
            let uri = uri::from_path(&root.join(name));
            let document = Document::new(text.into(), "ssh_config".into(), 1);
            server
                .documents
                .lock()
                .unwrap()
                .open(uri.clone(), document.clone());
            let edits = server
                .format_document(&uri, &document, &[], false, None)
                .unwrap();
            assert_eq!(
                apply_edits(text, &edits),
                "Host x\n    User     root\n    HostName h\n",
                "{name}"
            );
            let value = server
                .explain(json!({
                    "textDocument": { "uri": uri },
                    "languageId": "ssh_config",
                }))
                .unwrap();
            assert_eq!(value["language"], json!("ini"), "{name}: {value:?}");
            assert_eq!(value["dialect"], json!("ssh"), "{name}: {value:?}");
        }
    }

    #[test]
    fn explain_reports_auto_detected_tailwind_dialect() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "css {}\n").unwrap();
        let path = root.join("app.css");
        let text = "@import \"tailwindcss\";\n";
        std::fs::write(&path, text).unwrap();
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));

        let value = server
            .explain(json!({
                "textDocument": { "uri": uri::from_path(&path) },
                "languageId": "css",
            }))
            .unwrap();
        assert_eq!(value["language"], json!("css"));
        assert_eq!(value["dialect"], json!("tailwindcss"), "{value:?}");
        assert_eq!(
            value["tailwind"]["stylesheet"],
            json!(path.display().to_string()),
            "{value:?}"
        );
        assert_eq!(
            value["tailwind"]["orderSource"],
            json!("project"),
            "{value:?}"
        );

        let untitled = "untitled:tailwind".parse::<Uri>().unwrap();
        let document = Document::new(text.into(), "tailwindcss".into(), 1);
        server
            .documents
            .lock()
            .unwrap()
            .open(untitled.clone(), document);
        let value = server
            .explain(json!({
                "textDocument": { "uri": untitled },
                "languageId": "tailwindcss",
            }))
            .unwrap();
        assert_eq!(value["dialect"], json!("tailwindcss"), "{value:?}");
        assert!(value["tailwind"]["orderSource"].is_string(), "{value:?}");
    }

    #[test]
    fn explain_reports_the_native_tailwind_stylesheet_version_and_order() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "css {}\n").unwrap();
        std::fs::write(
            root.join("package.json"),
            "{\"name\":\"fixture\",\"devDependencies\":{\"tailwindcss\":\"^4.0.0\"}}\n",
        )
        .unwrap();
        let package = root.join("node_modules/tailwindcss");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("package.json"),
            "{\"name\":\"tailwindcss\",\"version\":\"4.0.0\"}\n",
        )
        .unwrap();
        let path = root.join("globals.css");
        let text = "@import \"tailwindcss\";\n@theme { --color-brand: oklch(0.5 0.2 30); }\n";
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new(text.into(), "tailwindcss".into(), 1),
        );

        let value = server
            .explain(json!({
                "textDocument": { "uri": uri },
                "languageId": "tailwindcss",
            }))
            .unwrap();
        assert_eq!(value["dialect"], json!("tailwindcss"), "{value:?}");
        assert_eq!(
            value["tailwind"]["stylesheet"],
            json!(path.display().to_string()),
            "{value:?}"
        );
        assert_eq!(value["tailwind"]["version"], json!("4.0.0"), "{value:?}");
        assert_eq!(
            value["tailwind"]["orderSource"],
            json!("project"),
            "{value:?}"
        );
    }

    #[test]
    fn sort_tailwind_returns_only_class_list_edits() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "css {}\n").unwrap();
        let text = ".card {\n  color: red;\n  @apply p-4 m-2 flex;\n}\n";
        let path = root.join("a.css");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "css".into(), 1);
        let server = test_server(root);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());

        let edits = server
            .tailwind_sort_edits(&uri, &document)
            .unwrap()
            .expect("sort edits");
        assert_eq!(edits.len(), 1, "{edits:?}");
        assert_eq!(edits[0].new_text, "  @apply m-2 flex p-4;\n");
        let sorted = apply_edits(text, &edits);
        assert_eq!(
            sorted,
            ".card {\n  color: red;\n  @apply m-2 flex p-4;\n}\n"
        );

        let sorted_document = Document::new(sorted, "css".into(), 2);
        assert!(
            server
                .tailwind_sort_edits(&uri, &sorted_document)
                .unwrap()
                .is_none(),
            "sorting was not idempotent"
        );
    }

    #[test]
    fn shutdown_tolerates_late_configuration_response() {
        let temporary = tempfile::tempdir().unwrap();
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": { "workspace": { "configuration": true } }
                }),
            )))
            .unwrap();
        receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        let configuration = loop {
            match client
                .receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
            {
                Message::Request(request) if request.method == "workspace/configuration" => {
                    break request;
                }
                _ => continue,
            }
        };

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        receive_response(&client, &RequestId::from(2)).unwrap();
        client
            .sender
            .send(Message::Response(Response::new_ok(
                configuration.id,
                json!([{}]),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(3),
                "textDocument/formatting".into(),
                json!(null),
            )))
            .unwrap();
        let rejected = receive_response(&client, &RequestId::from(3)).unwrap_err();
        assert_eq!(rejected.code, ErrorCode::InvalidRequest as i32);
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn range_formatting_expands_a_jsx_selection_to_the_element() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("App.tsx");
        let text = "const App = () => {\n  return (\n    <section>\n      <span className=\"hero\"    data-kind=\"text\">world</span>\n    </section>\n  );\n};\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let document = Document::new(text.into(), "typescriptreact".into(), 1);
        let uri = uri::from_path(&path);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let start = text.find("world").unwrap();
        let range = document.lsp_range(&(start..start + "world".len()));

        let edits = server
            .format_document(&uri, &document, &[range], false, None)
            .unwrap_or_else(|error| panic!("formatting failed: {}", error.message));
        assert!(!edits.is_empty());
        assert!(
            edits
                .iter()
                .all(|edit| edit.range.start.line >= 3 && edit.range.end.line <= 4),
            "{edits:?}"
        );
        assert_eq!(
            apply_edits(text, &edits),
            "const App = () => {\n  return (\n    <section>\n      <span className=\"hero\" data-kind=\"text\">\n        world\n      </span>\n    </section>\n  );\n};\n"
        );
    }

    #[test]
    fn range_formatting_expands_a_selection_inside_a_multiline_object() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("config.ts");
        let text = "const config = {\n  nested: {\n    first:\"one\",\n    second:\"two\",\n  },\n  untouched: true,\n};\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let document = Document::new(text.into(), "typescript".into(), 1);
        let uri = uri::from_path(&path);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let start = text.find("one").unwrap();
        let range = document.lsp_range(&(start..start + "one".len()));

        let edits = server
            .format_document(&uri, &document, &[range], false, None)
            .unwrap_or_else(|error| panic!("formatting failed: {}", error.message));
        assert!(!edits.is_empty());
        assert!(
            edits
                .iter()
                .all(|edit| edit.range.start.line >= 1 && edit.range.end.line <= 5),
            "{edits:?}"
        );
        let formatted = apply_edits(text, &edits);
        assert_eq!(
            formatted,
            "const config = {\n  nested: {\n    first: \"one\",\n    second: \"two\",\n  },\n  untouched: true,\n};\n"
        );
        let before: Vec<&str> = text.lines().collect();
        let after: Vec<&str> = formatted.lines().collect();
        for line in [0, 1, 5, 6] {
            assert_eq!(after[line], before[line]);
        }
    }

    #[test]
    fn range_formatting_a_blank_line_is_a_no_op() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("a.ts");
        let text = "const a=1;\n\nconst b=2;\nconst c=3;\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let range = document.lsp_range(&document.line_range(1, 1));
        let edits = server
            .format_document(&uri, &document, &[range], false, None)
            .unwrap();
        assert!(edits.is_empty(), "{edits:?}");
    }

    #[test]
    fn empty_ranges_formatting_returns_no_edits() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("a.ts");
        let text = "const a=1;\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        server.documents.lock().unwrap().open(uri.clone(), document);
        let result = server
            .handle(
                RangesFormatting::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "ranges": [],
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
                &RequestState::default(),
            )
            .unwrap();
        assert_eq!(result, json!([]));
    }

    #[test]
    fn on_type_formatting_expands_the_cursor_inside_a_function() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("add.ts");
        let text = "function add(a: number, b: number) {\n  const sum=a+b;\n  return sum;\n}\nconst untouched = 1;\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let document = Document::new(text.into(), "typescript".into(), 1);
        let uri = uri::from_path(&path);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let position =
            document.position(text.find("const sum=a+b;").unwrap() + "const sum=a+b;".len());

        let result = server
            .handle(
                OnTypeFormatting::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": position.line, "character": position.character },
                    "ch": ";",
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
                &RequestState::default(),
            )
            .unwrap_or_else(|error| panic!("on-type formatting failed: {}", error.message));
        let edits: Vec<TextEdit> = serde_json::from_value(result).unwrap();
        assert!(!edits.is_empty());
        assert!(
            edits
                .iter()
                .all(|edit| edit.range.start.line >= 1 && edit.range.end.line <= 2),
            "{edits:?}"
        );
        let formatted = apply_edits(text, &edits);
        assert_eq!(
            formatted,
            "function add(a: number, b: number) {\n  const sum = a + b;\n  return sum;\n}\nconst untouched = 1;\n"
        );
        let before: Vec<&str> = text.lines().collect();
        let after: Vec<&str> = formatted.lines().collect();
        for line in [0, 2, 3, 4] {
            assert_eq!(after[line], before[line]);
        }
    }

    #[test]
    fn format_text_preserves_language_only_dialects_and_rejects_unknown_ones() {
        let temporary = tempfile::tempdir().unwrap();
        let (server, _receiver) = server_with_options(
            temporary.path(),
            json!({
                "trusted": true,
                "format": {
                    "javascript": { "enabled": true },
                    "typescript": { "enabled": true },
                    "css": { "enabled": true },
                    "json": { "enabled": true },
                    "ini": { "enabled": true },
                }
            }),
        );
        for (language, text, expected) in [
            (
                "typescriptreact",
                "const view = <div className=\"x\" />;\n",
                "<div",
            ),
            (
                "javascriptreact",
                "const view = <div className=\"x\" />;\n",
                "<div",
            ),
            ("scss", ".a{color:red}\n", ".a {"),
            ("tailwindcss", ".a{color:red}\n", ".a {"),
            ("jsonc", "{\"a\":1,// comment\n}\n", "// comment"),
            ("ssh_config", "Host x\nUser=root\n", "    User root"),
        ] {
            let value = server
                .format_text(json!({ "text": text, "languageId": language }))
                .unwrap();
            let formatted = value.as_str().expect("formatted text");
            assert!(
                formatted.contains(expected),
                "{language} lost its dialect: {formatted:?}"
            );
        }
        let error = server
            .format_text(json!({ "text": "value\n", "languageId": "plaintext" }))
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams as i32);
    }

    #[test]
    fn on_type_range_falls_back_to_the_line_block_outside_typescript() {
        let text = "{\n\"a\":1\n}\n";
        let document = Document::new(text.into(), "json".into(), 1);
        let path = Path::new("a.json");
        let position = lsp_types::Position::new(1, 5);
        assert_eq!(
            on_type_range(&document, path, position),
            block(&document, position)
        );
    }

    #[test]
    fn defaults_to_untrusted_and_accepts_explicit_initialization_trust() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        assert!(!server.trusted());
        let (server, _) = server_with_options(temporary.path(), json!({ "trusted": true }));
        assert!(server.trusted());
        let (server, _) =
            server_with_options(temporary.path(), json!({ "dotfmt": { "trusted": true } }));
        assert!(server.trusted());
        let (server, _) = server_with_options(
            temporary.path(),
            json!({ "trusted": true, "dotfmt": { "trusted": false } }),
        );
        assert!(server.trusted());
        let (server, _) = server_with_options(
            temporary.path(),
            json!({ "trusted": false, "dotfmt": { "trusted": true } }),
        );
        assert!(!server.trusted());
    }

    #[test]
    fn folder_configuration_cannot_enable_trust() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        assert!(!server.trusted());
        server
            .settings
            .configure_folder(temporary.path(), &json!({ "dotfmt.trusted": true }));
        assert!(!server.trusted());
        server.configure_push(&json!({ "dotfmt.trusted": true }));
        assert!(!server.trusted());
    }

    #[test]
    fn initialize_logs_the_effective_trust_level_once() {
        let temporary = tempfile::tempdir().unwrap();
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": {},
                }),
            )))
            .unwrap();
        receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        let log = receive_notification(&client, "window/logMessage").expect("trust log");
        let message = log.params["message"].as_str().unwrap();
        assert!(message.contains("dotfmt trust: untrusted"), "{message}");
        let deadline = Instant::now() + Duration::from_millis(250);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match client.receiver.recv_timeout(remaining) {
                Ok(Message::Notification(notification))
                    if notification.method == "window/logMessage"
                        && notification.params["message"]
                            .as_str()
                            .is_some_and(|message| message.contains("dotfmt trust")) =>
                {
                    panic!("trust was logged more than once");
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn out_of_range_change_desynchronises_and_did_open_recovers() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("a.ts");
        let text = "const value=1;\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        server.documents.lock().unwrap().open(uri.clone(), document);
        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{
                    "range": {
                        "start": { "line": 99, "character": 0 },
                        "end": { "line": 99, "character": 1 }
                    },
                    "text": "x"
                }]
            }),
        ));
        assert_eq!(
            server.document(&uri).unwrap_err().code,
            ErrorCode::ContentModified as i32
        );
        let error = server
            .handle(
                Formatting::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
                &RequestState::default(),
            )
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::ContentModified as i32);

        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "typescript",
                    "version": 3,
                    "text": text
                }
            }),
        ));
        assert!(!server.document(&uri).unwrap().is_desynchronised());
        let formatted = server
            .handle(
                Formatting::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
                &RequestState::default(),
            )
            .unwrap();
        assert!(!formatted.as_array().unwrap().is_empty());
    }

    #[test]
    fn full_text_change_clears_desynchronisation() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        let path = temporary.path().join("a.json");
        let uri = uri::from_path(&path);
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new("{\"a\":1}\n".into(), "json".into(), 1),
        );
        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{
                    "range": {
                        "start": { "line": 99, "character": 0 },
                        "end": { "line": 99, "character": 1 }
                    },
                    "text": "x"
                }]
            }),
        ));
        assert!(server.document(&uri).is_err());
        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 3 },
                "contentChanges": [{ "text": "{\"b\":2}\n" }]
            }),
        ));
        let document = server.document(&uri).unwrap();
        assert!(!document.is_desynchronised());
        assert_eq!(document.text(), "{\"b\":2}\n");
    }

    #[test]
    fn duplicate_and_stale_did_change_versions_are_ignored() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        let path = temporary.path().join("a.json");
        let uri = uri::from_path(&path);
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new("{\"a\":1}\n".into(), "json".into(), 1),
        );
        let formats = || {
            server
                .handle(
                    Formatting::METHOD,
                    &json!({
                        "textDocument": { "uri": uri },
                        "options": { "tabSize": 2, "insertSpaces": true }
                    }),
                    &RequestState::default(),
                )
                .expect("formatting after didChange")
        };
        let change = |version: i32, changes: Value| {
            Notification::new(
                DidChangeTextDocument::METHOD.into(),
                json!({
                    "textDocument": { "uri": uri, "version": version },
                    "contentChanges": changes
                }),
            )
        };
        let text = || {
            server
                .document(&uri)
                .expect("open document")
                .text()
                .to_owned()
        };
        let version = || server.document(&uri).expect("open document").version;

        server.notify(change(2, json!([{ "text": "{\"one\":1}\n" }])));
        assert_eq!(text(), "{\"one\":1}\n");
        formats();

        server.notify(change(2, json!([{ "text": "{\"two\":2}\n" }])));
        assert_eq!(text(), "{\"one\":1}\n", "duplicate version replaced text");
        formats();

        server.notify(change(
            2,
            json!([{
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 0, "character": 5 }
                },
                "text": "{}"
            }]),
        ));
        assert_eq!(text(), "{\"one\":1}\n", "duplicate version applied a range");
        formats();

        server.notify(change(1, json!([{ "text": "{\"stale\":1}\n" }])));
        assert_eq!(text(), "{\"one\":1}\n", "stale version replaced text");
        assert_eq!(version(), 2);
        assert!(!server.document(&uri).unwrap().is_desynchronised());
        formats();

        server.notify(change(3, json!([{ "text": "{\"three\":3}\n" }])));
        assert_eq!(text(), "{\"three\":3}\n");
        assert_eq!(version(), 3);
        formats();
    }

    #[test]
    fn reopening_at_a_lower_version_recovers_a_desynchronised_document() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        let path = temporary.path().join("a.json");
        let uri = uri::from_path(&path);
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new("{\"a\":1}\n".into(), "json".into(), 5),
        );
        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 6 },
                "contentChanges": [{
                    "range": {
                        "start": { "line": 99, "character": 0 },
                        "end": { "line": 99, "character": 1 }
                    },
                    "text": "x"
                }]
            }),
        ));
        assert!(server.document(&uri).is_err());

        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "json",
                    "version": 1,
                    "text": "{\"b\":2}\n"
                }
            }),
        ));
        let document = server.document(&uri).expect("reopened document");
        assert!(!document.is_desynchronised());
        assert_eq!(document.version, 1);
        assert_eq!(document.text(), "{\"b\":2}\n");
        let edits = server
            .handle(
                Formatting::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
                &RequestState::default(),
            )
            .expect("formatting after reopening");
        assert!(edits.is_array());
    }

    #[test]
    fn an_unapplyable_change_clears_stale_syntax_diagnostics() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = root.join("a.ts");
        let text = "const x = ;\n";
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, receiver) =
            server_with_options(root, json!({ "diagnostics": { "debounceMs": 50 } }));
        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "typescript",
                    "version": 1,
                    "text": text
                }
            }),
        ));
        let (_, before) = receive_publish(&receiver, &uri, |count| count > 0);
        assert!(!before.is_empty());

        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{
                    "range": {
                        "start": { "line": 99, "character": 0 },
                        "end": { "line": 99, "character": 1 }
                    },
                    "text": "x"
                }]
            }),
        ));
        let (version, after) = receive_publish(&receiver, &uri, |count| count == 0);
        assert!(after.is_empty(), "stale syntax diagnostics: {after:?}");
        assert_eq!(version, None, "a desynchronised document has no version");
    }

    #[test]
    fn unknown_cancel_does_not_create_in_flight_state() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        server.cancel(&json!({ "id": 41 }));
        assert!(server.in_flight.lock().unwrap().is_empty());
        assert!(server.queued.lock().unwrap().is_empty());
    }

    #[test]
    fn cancelling_an_in_flight_request_returns_request_canceled() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        let state = RequestState::default();
        state.cancel();
        let error = server
            .handle(Formatting::METHOD, &json!(null), &state)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::RequestCanceled as i32);
    }

    #[test]
    fn coalescing_is_per_uri_and_method_family() {
        let temporary = tempfile::tempdir().unwrap();
        let server = Arc::new(test_server(temporary.path()));
        let first = uri::from_path(&temporary.path().join("a.ts"));
        let second = uri::from_path(&temporary.path().join("b.ts"));
        let formatting = |id: i32, uri: &Uri| {
            Request::new(
                RequestId::from(id),
                Formatting::METHOD.into(),
                json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
            )
        };
        server.dispatch(formatting(1, &first));
        server.dispatch(formatting(2, &second));
        let superseded = |id: i32| {
            server
                .in_flight
                .lock()
                .unwrap()
                .get(&RequestId::from(id))
                .expect("in-flight request")
                .is_superseded()
        };
        assert!(!superseded(1));
        assert!(!superseded(2));
        server.dispatch(formatting(3, &first));
        assert!(superseded(1));
        assert!(!superseded(2));
        assert!(!superseded(3));

        let range_formatting = |id: i32, start: u32, end: u32| {
            Request::new(
                RequestId::from(id),
                RangeFormatting::METHOD.into(),
                json!({
                    "textDocument": { "uri": first },
                    "range": {
                        "start": { "line": start, "character": 0 },
                        "end": { "line": end, "character": 0 }
                    },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
            )
        };
        server.dispatch(range_formatting(10, 0, 1));
        server.dispatch(range_formatting(11, 2, 3));
        assert!(!superseded(10), "different ranges superseded each other");
        assert!(!superseded(11));
        assert!(!superseded(3));
        server.dispatch(range_formatting(12, 0, 1));
        assert!(superseded(10), "identical ranges did not coalesce");
        assert!(!superseded(11));

        server.dispatch(Request::new(
            RequestId::from(4),
            OnTypeFormatting::METHOD.into(),
            json!({
                "textDocument": { "uri": first },
                "position": { "line": 0, "character": 0 },
                "ch": ";",
                "options": { "tabSize": 2, "insertSpaces": true }
            }),
        ));
        assert!(!superseded(3));

        let queued = server.queued.lock().unwrap().len();
        server.dispatch(Request::new(
            RequestId::from(5),
            WillSaveWaitUntil::METHOD.into(),
            json!({ "textDocument": { "uri": first }, "reason": 1 }),
        ));
        assert_eq!(server.queued.lock().unwrap().len(), queued);
    }

    #[test]
    fn a_burst_of_on_type_requests_is_bounded_and_coalesced() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("a.ts");
        let text = "const value=1;\n";
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": {},
                }),
            )))
            .unwrap();
        receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "typescript",
                        "version": 1,
                        "text": text
                    }
                }),
            )))
            .unwrap();
        let started = Instant::now();
        for id in 100..150 {
            client
                .sender
                .send(Message::Request(Request::new(
                    RequestId::from(id),
                    OnTypeFormatting::METHOD.into(),
                    json!({
                        "textDocument": { "uri": uri },
                        "position": { "line": 0, "character": 15 },
                        "ch": ";",
                        "options": { "tabSize": 2, "insertSpaces": true }
                    }),
                )))
                .unwrap();
        }
        let mut coalesced = 0;
        let mut analyzed = 0;
        for _ in 0..50 {
            let message = client
                .receiver
                .recv_timeout(Duration::from_secs(20))
                .expect("burst response");
            let Message::Response(response) = message else {
                continue;
            };
            let result = response.response_result.expect("burst response result");
            if result.is_null() {
                coalesced += 1;
            } else {
                analyzed += 1;
            }
        }
        assert!(coalesced >= 40, "coalesced={coalesced} analyzed={analyzed}");
        assert!(analyzed <= 10, "coalesced={coalesced} analyzed={analyzed}");
        assert!(started.elapsed() < Duration::from_secs(10));

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn initialized_registers_watched_files_once() {
        let temporary = tempfile::tempdir().unwrap();
        let global = temporary.path().join("config/dotfmt/dotfmt.dotfile");
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": {},
                    "initializationOptions": { "globalConfig": global },
                }),
            )))
            .unwrap();
        receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        let registration = loop {
            let message = client
                .receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("registration request");
            match message {
                Message::Request(request) if request.method == "client/registerCapability" => {
                    break request;
                }
                _ => continue,
            }
        };
        let watchers = registration.params["registrations"][0]["registerOptions"]["watchers"]
            .as_array()
            .expect("watchers");
        let globs: Vec<&str> = watchers
            .iter()
            .filter_map(|watcher| watcher["globPattern"].as_str())
            .collect();
        for expected in [
            "**/dotfmt.dotfile",
            "**/.prettierignore",
            "**/tsconfig*.json",
            "**/jsconfig*.json",
            "**/*.css",
            "**/tailwind.config.*",
        ] {
            assert!(globs.contains(&expected), "{globs:?}");
        }
        let global_watcher = watchers
            .iter()
            .find_map(|watcher| {
                watcher["globPattern"]
                    .get("baseUri")
                    .map(|_| &watcher["globPattern"])
            })
            .expect("global config watcher");
        assert_eq!(
            global_watcher["baseUri"],
            json!(uri::from_path(global.parent().unwrap()))
        );
        assert_eq!(global_watcher["pattern"], json!("dotfmt.dotfile"));

        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        let deadline = Instant::now() + Duration::from_millis(250);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match client.receiver.recv_timeout(remaining) {
                Ok(Message::Request(request)) if request.method == "client/registerCapability" => {
                    panic!("watchers registered twice");
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn tailwind_stylesheet_changes_invalidate_discovery() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("package.json"), "{\"name\":\"fixture\"}\n").unwrap();
        let package = root.join("node_modules/tailwindcss");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("package.json"),
            "{\"name\":\"tailwindcss\",\"version\":\"4.0.0\"}\n",
        )
        .unwrap();
        let source = root.join("src/a.tsx");
        std::fs::write(&source, "export const a = 1;\n").unwrap();
        dotfmt_tailwind::project::invalidate_caches();
        let before =
            dotfmt_tailwind::project::discover_project(root, Some(&source), None, None, None, None)
                .expect("initial discovery");
        assert!(before.stylesheet.is_none(), "{before:?}");

        let stylesheet = root.join("src/index.css");
        std::fs::write(&stylesheet, "@import \"tailwindcss\";\n").unwrap();
        let server = test_server(root);
        server.notify(Notification::new(
            DidChangeWatchedFiles::METHOD.into(),
            json!({
                "changes": [{
                    "uri": uri::from_path(&stylesheet),
                    "type": 1
                }]
            }),
        ));
        let after =
            dotfmt_tailwind::project::discover_project(root, Some(&source), None, None, None, None)
                .expect("refreshed discovery");
        assert_eq!(after.stylesheet.as_deref(), Some(stylesheet.as_path()));
    }

    #[test]
    fn prettierignore_changes_invalidate_sessions_like_config_changes() {
        let temporary = tempfile::tempdir().unwrap();
        let server = test_server(temporary.path());
        let path = temporary.path().join("a.ts");
        let before = server.workspace.session(&path);
        server.notify(Notification::new(
            DidChangeWatchedFiles::METHOD.into(),
            json!({
                "changes": [{
                    "uri": uri::from_path(&temporary.path().join(".prettierignore")),
                    "type": 2
                }]
            }),
        ));
        let after = server.workspace.session(&path);
        assert!(!Arc::ptr_eq(&before, &after));
    }

    #[test]
    fn unsupported_documents_do_not_publish_diagnostics() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("notes.txt");
        let uri = uri::from_path(&path);
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": {},
                }),
            )))
            .unwrap();
        receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "plaintext",
                        "version": 1,
                        "text": "hello\n"
                    }
                }),
            )))
            .unwrap();
        let deadline = Instant::now() + Duration::from_millis(600);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match client.receiver.recv_timeout(remaining) {
                Ok(Message::Notification(notification))
                    if notification.method == "textDocument/publishDiagnostics" =>
                {
                    assert_ne!(
                        notification.params["uri"].as_str(),
                        Some(uri.as_str()),
                        "unsupported document received diagnostics"
                    );
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn out_of_order_change_is_logged_and_ignored() {
        let temporary = tempfile::tempdir().unwrap();
        let (server, receiver) = server_with_options(temporary.path(), Value::Null);
        let path = temporary.path().join("a.json");
        let uri = uri::from_path(&path);
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new("{\"a\":1}\n".into(), "json".into(), 5),
        );
        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 4 },
                "contentChanges": [{ "text": "{\"b\":2}\n" }]
            }),
        ));
        let document = server.document(&uri).expect("document stays usable");
        assert_eq!(document.version, 5);
        assert_eq!(document.text(), "{\"a\":1}\n");
        loop {
            let message = receiver
                .recv_timeout(Duration::from_secs(2))
                .expect("out-of-order log");
            if let Message::Notification(notification) = message
                && notification.method == "window/logMessage"
                && notification.params["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("does not advance the current version"))
            {
                break;
            }
        }
    }

    #[test]
    fn range_formatting_stays_inside_a_multiline_hunk() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "json {}\n").unwrap();
        let path = temporary.path().join("a.json");
        let text = "{\n\"a\":1,\n\"b\":2,\n\"c\":3\n}\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "json".into(), 1);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let range = document.line_range(2, 2);
        let range = document.lsp_range(&range);
        let edits = server
            .format_document(&uri, &document, &[range], false, None)
            .unwrap_or_else(|error| panic!("formatting failed: {}", error.message));
        assert!(!edits.is_empty());
        assert!(
            edits
                .iter()
                .all(|edit| edit.range.start.line >= 2 && edit.range.end.line <= 3),
            "{edits:?}"
        );
        let formatted = apply_edits(text, &edits);
        let before: Vec<&str> = text.lines().collect();
        let after: Vec<&str> = formatted.lines().collect();
        assert_eq!(after[1], before[1]);
        assert_eq!(after[3], before[3]);
        assert_eq!(after[2], "  \"b\": 2,");
    }

    #[cfg(unix)]
    fn write_fake_tsc(root: &Path, output: &str) {
        let directory = root.join("node_modules/.bin");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("tsc");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'Version 9.9.9'; exit 0; fi\n\
                 echo run >> marker.log\n{output}\n"
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
    }

    #[cfg(unix)]
    fn write_hanging_tsc(root: &Path) {
        let directory = root.join("node_modules/.bin");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("tsc");
        std::fs::write(
            &path,
            "#!/bin/sh\n\
             if [ \"$1\" = \"--version\" ]; then echo 'Version 9.9.9'; exit 0; fi\n\
             echo $$ > tsc.pid\n\
             sleep 5 &\n\
             echo run >> marker.log\n\
             sleep 60\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
    }

    #[cfg(unix)]
    fn wait_for_pid(path: &Path) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(text) = std::fs::read_to_string(path)
                && let Ok(pid) = text.trim().parse()
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {}",
                path.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn process_alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(unix)]
    #[test]
    fn document_snapshot_compares_canonical_paths() {
        let temporary = tempfile::tempdir().unwrap();
        let real = temporary.path().join("real");
        std::fs::create_dir_all(real.join("src")).unwrap();
        std::fs::write(real.join("src/a.ts"), "const a = 1;\n").unwrap();
        let link = temporary.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let uri = uri::from_path(&link.join("src/a.ts"));
        let server = test_server(&link);
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new("const a = 1;\n".into(), "typescript".into(), 1),
        );
        let canonical = crate::workspace::normalize(&real);
        let snapshot = server.document_snapshot(|path| path.starts_with(&canonical));
        assert_eq!(
            snapshot
                .iter()
                .map(|(uri, _)| uri.clone())
                .collect::<Vec<_>>(),
            vec![uri]
        );
        assert!(
            server
                .document_snapshot(|path| path.starts_with(&link))
                .iter()
                .next()
                .is_none(),
            "the snapshot compared an un-normalised path"
        );
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_kills_an_in_flight_tsc_and_releases_its_workers() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let text = "const value: number = 'x';\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        write_hanging_tsc(root);
        let (server, _receiver) =
            server_with_options(root, json!({ "trusted": true, "typeAware": true }));
        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri::from_path(&path),
                    "languageId": "typescript",
                    "version": 1,
                    "text": text,
                }
            }),
        ));
        let pid = wait_for_pid(&root.join("tsc.pid"));
        let diagnostics = Arc::downgrade(&server.diagnostics);
        let tsc = Arc::clone(&server.tsc);
        drop(server);
        let started = Instant::now();
        drop(tsc);
        while diagnostics.upgrade().is_some() {
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "shutdown waited for the in-flight compiler"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!process_alive(pid), "shutdown left the compiler running");
    }

    #[cfg(unix)]
    fn wait_for_tsc_diagnostics(
        receiver: &crossbeam_channel::Receiver<Message>,
        uri: &Uri,
    ) -> lsp_types::PublishDiagnosticsParams {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for tsc diagnostics");
            let message = receiver.recv_timeout(remaining).expect("server message");
            let Message::Notification(notification) = message else {
                continue;
            };
            if notification.method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params: lsp_types::PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            if &params.uri == uri
                && params
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.source.as_deref() == Some("dotfmt(tsc)"))
            {
                return params;
            }
        }
    }

    #[cfg(unix)]
    fn open_typescript(server: &Arc<Server>, root: &Path, text: &str) -> (PathBuf, Uri) {
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "typescript",
                    "version": 1,
                    "text": text
                }
            }),
        ));
        (path, uri)
    }

    #[cfg(unix)]
    #[test]
    fn a_tsconfig_change_invalidates_and_reruns_tsc() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        write_fake_tsc(
            root,
            "echo \"src/a.ts(1,7): error TS2322: Type 'string' is not assignable to type 'number'.\"",
        );
        let (server, receiver) =
            server_with_options(root, json!({ "trusted": true, "typeAware": true }));
        let (_path, uri) = open_typescript(&server, root, "const value: number = 'x';\n");
        let first = wait_for_tsc_diagnostics(&receiver, &uri);
        assert_eq!(first.diagnostics.len(), 1);
        assert_eq!(
            first.diagnostics[0].code,
            Some(NumberOrString::String("TS2322".into()))
        );

        std::fs::write(
            root.join("tsconfig.json"),
            "{\"compilerOptions\":{\"strict\":true}}\n",
        )
        .unwrap();
        server.notify(Notification::new(
            DidChangeWatchedFiles::METHOD.into(),
            json!({
                "changes": [{
                    "uri": uri::from_path(&root.join("tsconfig.json")),
                    "type": 2
                }]
            }),
        ));
        wait_for_tsc_diagnostics(&receiver, &uri);
        let runs = std::fs::read_to_string(root.join("marker.log")).unwrap();
        assert_eq!(runs.lines().count(), 2, "{runs}");
    }

    #[cfg(unix)]
    #[test]
    fn a_dependency_change_in_another_root_reruns_the_dependent_tsc_project() {
        let temporary = tempfile::tempdir().unwrap();
        let app = temporary.path().join("app");
        let lib = temporary.path().join("lib");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::create_dir_all(lib.join("src")).unwrap();
        std::fs::write(
            app.join("tsconfig.json"),
            r#"{"compilerOptions":{"paths":{"@lib":["../lib/src/index.ts"]}}}"#,
        )
        .unwrap();
        std::fs::write(
            app.join("src/a.ts"),
            "import { value } from '@lib';\nexport const text: string = value;\n",
        )
        .unwrap();
        let lib_source = lib.join("src/index.ts");
        std::fs::write(&lib_source, "export const value: number = 1;\n").unwrap();
        write_fake_tsc(
            &app,
            r#"if [ -f mode_new ]; then
  echo "src/a.ts(1,7): error TS2322: new"
else
  echo "src/a.ts(1,7): error TS2322: old"
fi"#,
        );
        let (server, receiver) = server_with_roots(
            &[&app, &lib],
            json!({ "trusted": true, "typeAware": true }),
            json!({}),
        );
        let (_path, uri) = open_typescript(&server, &app, "const value: number = 'x';\n");
        let first = wait_for_tsc_diagnostics(&receiver, &uri);
        assert!(first.diagnostics[0].message.contains("old"));

        std::fs::write(app.join("mode_new"), "").unwrap();
        std::fs::write(&lib_source, "export const value: string = 'x';\n").unwrap();
        server.notify(Notification::new(
            DidChangeWatchedFiles::METHOD.into(),
            json!({
                "changes": [{
                    "uri": uri::from_path(&lib_source),
                    "type": 2
                }]
            }),
        ));
        let second = wait_for_tsc_diagnostics(&receiver, &uri);
        assert!(
            second.diagnostics[0].message.contains("new"),
            "{:?}",
            second.diagnostics
        );
        let runs = std::fs::read_to_string(app.join("marker.log")).unwrap();
        assert_eq!(runs.lines().count(), 2, "{runs}");
    }

    #[cfg(unix)]
    #[test]
    fn did_change_clears_tsc_diagnostics_for_the_uri() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        write_fake_tsc(
            root,
            "echo \"src/a.ts(1,7): error TS2322: Type 'string' is not assignable to type 'number'.\"",
        );
        let (server, receiver) = server_with_options(root, json!({ "trusted": true }));
        let (_path, uri) = open_typescript(&server, root, "const value: number = 'x';\n");
        wait_for_tsc_diagnostics(&receiver, &uri);

        server.notify(Notification::new(
            DidChangeTextDocument::METHOD.into(),
            json!({
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{ "text": "const value: number = 1;\n" }]
            }),
        ));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("timed out waiting for the cleared publish");
            let message = receiver.recv_timeout(remaining).expect("server message");
            let Message::Notification(notification) = message else {
                continue;
            };
            if notification.method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params: lsp_types::PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            if params.uri == uri && params.version == Some(2) {
                assert!(params.diagnostics.is_empty(), "{:?}", params.diagnostics);
                break;
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn doctor_reports_compiler_settings_and_roots() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        write_fake_tsc(root, "");
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        let value = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        assert_eq!(value["server"]["name"], json!("dotfmt-lsp"));
        assert_eq!(value["server"]["version"], json!(env!("CARGO_PKG_VERSION")));
        assert_eq!(value["trusted"], json!(true));
        assert_eq!(value["typeAware"], json!(true));
        assert_eq!(value["syntax"], json!(true));
        assert_eq!(value["tscScope"], json!("open"));
        let roots = value["roots"].as_array().unwrap();
        assert_eq!(roots.len(), 1);
        assert_eq!(
            std::fs::canonicalize(roots[0].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(root).unwrap()
        );
        assert_eq!(value["default"]["typeAware"], json!(true));
        assert_eq!(value["default"]["syntax"], json!(true));
        let folders = value["folders"].as_array().unwrap();
        assert_eq!(folders.len(), 1);
        assert_eq!(
            std::fs::canonicalize(folders[0]["root"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(root).unwrap()
        );
        assert_eq!(folders[0]["typeAware"], json!(true));
        assert_eq!(folders[0]["fixesOnSave"], json!("off"));
        let projects = value["projects"].as_array().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0]["state"], json!("ok"));
        assert_eq!(projects[0]["version"], json!("9.9.9"));
        assert!(
            projects[0]["tsconfig"]
                .as_str()
                .unwrap()
                .ends_with("tsconfig.json")
        );
        assert!(
            projects[0]["compiler"]
                .as_str()
                .unwrap()
                .ends_with("node_modules/.bin/tsc")
        );
    }

    #[test]
    fn doctor_ignores_null_only_format_settings() {
        let temporary = tempfile::tempdir().unwrap();
        let generated = json!({
            "format": {
                "global": { "width": null },
                "typescript": { "quote_style": null },
            }
        });
        let (server, _receiver) = server_with_options(temporary.path(), generated);
        let value = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        assert_eq!(value["default"]["hasFormat"], json!(false));
        assert_eq!(value["folders"][0]["hasFormat"], json!(false));

        let (server, _receiver) = server_with_options(
            temporary.path(),
            json!({ "format": { "global": { "width": 80 } } }),
        );
        let value = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        assert_eq!(value["default"]["hasFormat"], json!(true));
    }

    #[cfg(unix)]
    #[test]
    fn doctor_lists_referenced_project_configs() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("tsconfig.json"),
            r#"{"files":[],"references":[{"path":"./app"}]}"#,
        )
        .unwrap();
        std::fs::create_dir_all(root.join("app/src")).unwrap();
        std::fs::write(root.join("app/tsconfig.json"), "{}\n").unwrap();
        std::fs::write(root.join("app/src/a.ts"), "export const a = 1;\n").unwrap();
        write_fake_tsc(root, "");
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        let value = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        let projects = value["projects"].as_array().unwrap();
        assert_eq!(projects.len(), 2, "{projects:?}");
        assert!(
            projects[0]["tsconfig"]
                .as_str()
                .unwrap()
                .ends_with("tsconfig.json")
        );
        assert!(
            projects[1]["tsconfig"]
                .as_str()
                .unwrap()
                .ends_with("app/tsconfig.json")
        );
        assert_eq!(projects[1]["state"], json!("ok"));
        assert_eq!(projects[1]["version"], json!("9.9.9"));
        assert_eq!(
            std::fs::canonicalize(projects[0]["project"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(root).unwrap()
        );
        assert_eq!(
            std::fs::canonicalize(projects[1]["project"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(root.join("app")).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn doctor_does_not_spawn_tsc_untrusted() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        let directory = root.join("node_modules/.bin");
        std::fs::create_dir_all(&directory).unwrap();
        let compiler = directory.join("tsc");
        std::fs::write(
            &compiler,
            "#!/bin/sh\necho run >> marker.log\necho 'Version 9.9.9'\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&compiler).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&compiler, permissions).unwrap();

        let (server, _receiver) = server_with_options(root, Value::Null);
        let value = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        assert_eq!(value["trusted"], json!(false));
        let projects = value["projects"].as_array().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0]["state"], json!("untrusted"));
        assert_eq!(projects[0]["compiler"], Value::Null);
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !root.join("marker.log").exists(),
            "doctor spawned tsc in an untrusted workspace"
        );
    }

    #[test]
    fn doctor_reports_an_invalid_explicit_compiler_once() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        let missing = root.join("missing-typescript");
        let (server, receiver) =
            server_with_options(root, json!({ "trusted": true, "tsdk": missing }));
        let value = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        let projects = value["projects"].as_array().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0]["state"], json!("unavailable"));
        assert_eq!(projects[0]["compiler"], Value::Null);

        let logs = |receiver: &crossbeam_channel::Receiver<Message>| {
            receiver
                .try_iter()
                .filter_map(|message| match message {
                    Message::Notification(notification)
                        if notification.method == "window/logMessage" =>
                    {
                        notification.params["message"]
                            .as_str()
                            .filter(|message| message.contains("no compiler found"))
                            .map(ToOwned::to_owned)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(logs(&receiver).len(), 1);
        let _ = server
            .handle(DOCTOR_REQUEST, &Value::Null, &RequestState::default())
            .unwrap();
        assert_eq!(
            logs(&receiver).len(),
            0,
            "the compiler error was logged twice"
        );
    }

    #[test]
    fn languages_request_reports_enabled_dotfmt_names() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let server = test_server(root);
        let request = || {
            server
                .handle(
                    LANGUAGES_REQUEST,
                    &json!({ "scopeUri": uri::from_path(root) }),
                    &RequestState::default(),
                )
                .unwrap()
        };
        let names = |value: &Value| {
            value
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect::<Vec<_>>()
        };
        let default = names(&request());
        assert!(default.contains(&"typescript".to_owned()), "{default:?}");
        assert!(default.contains(&"json".to_owned()), "{default:?}");
        assert!(!default.contains(&"javascript".to_owned()), "{default:?}");

        std::fs::write(
            root.join("dotfmt.dotfile"),
            "javascript { enabled = false }\ntypescript {}\n",
        )
        .unwrap();
        let configured = names(&request());
        assert!(
            configured.contains(&"typescript".to_owned()),
            "{configured:?}"
        );
        assert!(
            !configured.contains(&"javascript".to_owned()),
            "{configured:?}"
        );

        std::fs::write(root.join("dotfmt.dotfile"), "javascript {}\n").unwrap();
        let enabled = names(&request());
        assert!(enabled.contains(&"javascript".to_owned()), "{enabled:?}");
    }

    #[cfg(unix)]
    #[test]
    fn untrusted_formatting_applies_safe_fixes_and_blocks_unsafe_ones() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { fixes = unsafe\n type_aware = false }\n",
        )
        .unwrap();
        let text = "import { unused } from \"./side\";\nconst unusedLocal = 1;\nconst value=1;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);

        let untrusted = test_server(root);
        untrusted
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = untrusted
            .format_document(&uri, &document, &[], true, None)
            .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(
            !formatted.contains("import { unused }"),
            "untrusted formatting did not apply the safe fix: {formatted}"
        );
        assert!(
            formatted.contains("unusedLocal"),
            "untrusted formatting applied the unsafe fix: {formatted}"
        );

        let (trusted, _receiver) = server_with_options(root, json!({ "trusted": true }));
        trusted
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = trusted
            .format_document(&uri, &document, &[], true, None)
            .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(
            !formatted.contains("unusedLocal"),
            "trusted full-document formatting did not apply the unsafe fix: {formatted}"
        );

        let range = document.lsp_range(&document.line_range(1, 1));
        let edits = trusted
            .format_document(&uri, &document, &[range], false, None)
            .unwrap();
        assert!(
            apply_edits(text, &edits).contains("unusedLocal"),
            "range formatting applied configured fixes"
        );
    }

    #[cfg(unix)]
    #[test]
    fn full_document_formatting_removes_unused_exports_only_when_trusted() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let (_path, uri, text) = unused_export_project(root);
        let document = Document::new(text.clone(), "typescript".into(), 1);

        let untrusted = test_server(root);
        untrusted
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = untrusted
            .format_document(&uri, &document, &[], true, None)
            .unwrap();
        assert!(
            apply_edits(&text, &edits).contains("export "),
            "untrusted formatting removed an unused export"
        );

        let (trusted, _receiver) = server_with_options(root, json!({ "trusted": true }));
        trusted
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let range = document.lsp_range(&document.line_range(0, 0));
        let edits = trusted
            .format_document(&uri, &document, &[range], false, None)
            .unwrap();
        assert!(
            apply_edits(&text, &edits).contains("export "),
            "range formatting removed a project-wide unused export"
        );

        let edits = trusted
            .format_document(&uri, &document, &[], true, None)
            .unwrap();
        let formatted = apply_edits(&text, &edits);
        assert!(
            !formatted.contains("export "),
            "trusted full-document formatting kept the unused export: {formatted}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn will_save_applies_configured_fixes_only_when_trusted() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { fixes = safe\n type_aware = false }\n",
        )
        .unwrap();
        let text = "import { unused } from \"./side\";\nconst value=1;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);

        let untrusted = test_server(root);
        untrusted
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        assert!(
            untrusted.fix_on_save(&uri, &document).unwrap().is_empty(),
            "untrusted will-save applied configured fixes"
        );

        let (trusted, _receiver) = server_with_options(root, json!({ "trusted": true }));
        trusted
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = trusted.fix_on_save(&uri, &document).unwrap();
        assert!(
            !apply_edits(text, &edits).contains("unused"),
            "trusted will-save did not apply configured fixes"
        );
    }

    #[cfg(unix)]
    #[test]
    fn will_save_modes_cap_configured_fixes() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { fixes = unsafe\n type_aware = false\n remove_unused_locals = true }\n",
        )
        .unwrap();
        let text = "const unusedLocal = 1;\nexport const keep = 2;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        let saved = |trusted: bool, mode: &str| {
            let options = if trusted {
                json!({ "trusted": true, "fixes": { "onSave": mode } })
            } else {
                json!({ "fixes": { "onSave": mode } })
            };
            let (server, _receiver) = server_with_options(root, options);
            server
                .documents
                .lock()
                .unwrap()
                .open(uri.clone(), document.clone());
            apply_edits(text, &server.fix_on_save(&uri, &document).unwrap())
        };

        let safe = saved(true, "safe");
        assert!(
            safe.contains("unusedLocal"),
            "onSave=safe applied an unsafe fix: {safe}"
        );
        let safe_untrusted = saved(false, "safe");
        assert!(safe_untrusted.contains("unusedLocal"));
        let unsafe_untrusted = saved(false, "unsafe");
        assert!(
            unsafe_untrusted.contains("unusedLocal"),
            "untrusted onSave=unsafe applied an unsafe fix: {unsafe_untrusted}"
        );
        let unsafe_trusted = saved(true, "unsafe");
        assert!(
            !unsafe_trusted.contains("unusedLocal"),
            "trusted onSave=unsafe kept the unused local: {unsafe_trusted}"
        );
        let off = saved(true, "off");
        assert!(
            !off.contains("unusedLocal"),
            "onSave=off skipped the configured dotfile fixes: {off}"
        );
    }

    #[test]
    fn syntax_disabled_logs_formatting_failures_without_publishing() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let text = "const = ;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        let (server, receiver) =
            server_with_options(root, json!({ "diagnostics": { "syntax": false } }));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        assert!(
            server
                .format_document(&uri, &document, &[], false, None)
                .unwrap()
                .is_empty()
        );
        let mut logged = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            let Ok(message) = receiver.recv_timeout(remaining) else {
                break;
            };
            if let Message::Notification(notification) = message {
                if notification.method == "window/logMessage" {
                    logged = true;
                }
                if notification.method == "textDocument/publishDiagnostics" {
                    let params: lsp_types::PublishDiagnosticsParams =
                        serde_json::from_value(notification.params).unwrap();
                    if params.uri == uri {
                        assert!(
                            params.diagnostics.is_empty(),
                            "syntax diagnostics were published while disabled"
                        );
                    }
                }
            }
        }
        assert!(logged, "formatting failure was not logged");
    }

    #[test]
    fn code_actions_keep_the_existing_action_shape() {
        let temporary = tempfile::tempdir().unwrap();
        std::fs::write(temporary.path().join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let path = temporary.path().join("a.ts");
        let text = "const value=1;\n";
        std::fs::write(&path, text).unwrap();
        let server = test_server(temporary.path());
        let uri = uri::from_path(&path);
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new(text.into(), "typescript".into(), 1),
        );
        let result = server
            .handle(
                CodeActionRequest::METHOD,
                &json!({
                    "textDocument": { "uri": uri },
                    "range": {
                        "start": { "line": 0, "character": 0 },
                        "end": { "line": 0, "character": 0 }
                    },
                    "context": { "diagnostics": [], "only": null }
                }),
                &RequestState::default(),
            )
            .unwrap();
        let actions: Vec<CodeActionOrCommand> = serde_json::from_value(result).unwrap();
        assert!(!actions.is_empty());
        let kinds: Vec<&str> = actions
            .iter()
            .filter_map(|action| match action {
                CodeActionOrCommand::CodeAction(action) => {
                    action.kind.as_ref().map(CodeActionKind::as_str)
                }
                CodeActionOrCommand::Command(_) => None,
            })
            .collect();
        assert!(kinds.contains(&actions::FORMAT), "{kinds:?}");
        let mut seen = std::collections::HashSet::new();
        for action in &actions {
            let CodeActionOrCommand::CodeAction(action) = action else {
                panic!("unexpected command action");
            };
            assert!(seen.insert(action.title.clone()), "duplicate action title");
            assert!(
                action.edit.is_some(),
                "action without edit: {}",
                action.title
            );
        }
    }

    #[test]
    fn code_actions_offer_unused_export_removal() {
        let temporary = tempfile::tempdir().unwrap();
        let (_path, uri, text) = unused_export_project(temporary.path());
        let (server, _receiver) = server_with_options(temporary.path(), json!({ "trusted": true }));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), Document::new(text, "typescript".into(), 1));
        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(
            titles.contains(&"Remove unused export `unused` (unsafe)".to_owned()),
            "{titles:?}"
        );
    }

    #[test]
    fn code_actions_skip_used_exports() {
        let temporary = tempfile::tempdir().unwrap();
        let (path, uri, text) = unused_export_project(temporary.path());
        std::fs::write(
            path.with_file_name("use.ts"),
            "import { unused } from \"./a\";\nconsole.log(unused);\n",
        )
        .unwrap();
        let (server, _receiver) = server_with_options(temporary.path(), json!({ "trusted": true }));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), Document::new(text, "typescript".into(), 1));
        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(!titles.iter().any(|title| title.contains("unused export")));
    }

    #[test]
    fn code_actions_unused_exports_setting_disables_removal() {
        let temporary = tempfile::tempdir().unwrap();
        let (_path, uri, text) = unused_export_project(temporary.path());
        let (server, _receiver) = server_with_options(
            temporary.path(),
            json!({ "trusted": true, "codeActions": { "unusedExports": false } }),
        );
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), Document::new(text, "typescript".into(), 1));
        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(!titles.iter().any(|title| title.contains("unused export")));
    }

    #[test]
    fn code_actions_hide_unused_export_removal_untrusted() {
        let temporary = tempfile::tempdir().unwrap();
        let (_path, uri, text) = unused_export_project(temporary.path());
        let (server, _receiver) = server_with_options(temporary.path(), Value::Null);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), Document::new(text, "typescript".into(), 1));
        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(!titles.iter().any(|title| title.contains("unused export")));
    }

    #[test]
    fn code_actions_do_not_run_project_analysis_for_non_typescript() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("a.json");
        let text = "{\"a\":1}\n";
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, _receiver) = server_with_options(temporary.path(), json!({ "trusted": true }));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), Document::new(text.into(), "json".into(), 1));
        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(!titles.iter().any(|title| title.contains("unused export")));
    }

    #[test]
    fn formatting_action_never_applies_fixes_when_only_is_absent() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = "import { unused } from \"./b\";\nconsole.log( 1 );\n";
        std::fs::write(&path, text).unwrap();
        std::fs::write(path.with_file_name("b.ts"), "export const unused = 1;\n").unwrap();
        let uri = uri::from_path(&path);
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new(text.into(), "typescript".into(), 1),
        );

        let actions = code_actions_for(&server, &uri, Value::Null);
        let format = actions
            .iter()
            .find(|action| {
                matches!(action, CodeActionOrCommand::CodeAction(action) if action.title == "Format with dotfmt")
            })
            .expect("format action");
        let formatted = action_text(format, text).expect("format edit");
        assert!(
            formatted.contains("import { unused }"),
            "formatting applied fixes: {formatted}"
        );

        let fix_all = actions
            .iter()
            .find(|action| {
                matches!(action, CodeActionOrCommand::CodeAction(action) if action.title == "Fix all with dotfmt")
            })
            .expect("fix-all action");
        let fixed = action_text(fix_all, text).expect("fix-all edit");
        assert!(
            !fixed.contains("unused"),
            "fix-all did not remove the unused import: {fixed}"
        );
    }

    #[test]
    fn quickfix_only_keeps_an_unused_import_when_imports_need_organizing() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { type_aware = false }\n",
        )
        .unwrap();
        let text =
            "import { unused } from \"./b\";\nimport { used } from \"./a\";\nconsole.log(used);\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new(text.into(), "typescript".into(), 1),
        );

        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(
            titles
                .iter()
                .any(|title| title.contains("Remove unused import")),
            "organize-imports swallowed the per-change quickfix: {titles:?}"
        );
        assert!(
            !titles
                .iter()
                .any(|title| title.contains("Organize imports")),
            "source action leaked into quickfix-only results: {titles:?}"
        );
    }

    #[test]
    fn duplicate_organize_actions_are_deduplicated() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { type_aware = false }\n",
        )
        .unwrap();
        let text = "import { b } from \"./b\";\nimport { a } from \"./a\";\nconsole.log(a, b);\nconst gap=1;\nimport { d } from \"./d\";\nimport { c } from \"./c\";\nconsole.log(c, d, gap);\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new(text.into(), "typescript".into(), 1),
        );

        let titles = action_titles(&code_actions_for(&server, &uri, Value::Null));
        assert_eq!(
            titles
                .iter()
                .filter(|title| title.as_str() == "Organize imports with dotfmt")
                .count(),
            1,
            "{titles:?}"
        );
    }

    #[test]
    fn cursor_exactly_at_the_finding_start_gets_the_quickfix() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { type_aware = false }\n",
        )
        .unwrap();
        let text =
            "import { unused } from \"./b\";\nimport { used } from \"./a\";\nconsole.log(used);\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        let position = document.position(text.find("unused").unwrap());
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(uri.clone(), document);

        let titles = action_titles(&code_actions_for_range(
            &server,
            &uri,
            Range::new(position, position),
            json!(["quickfix"]),
        ));
        assert!(
            titles
                .iter()
                .any(|title| title.contains("Remove unused import")),
            "cursor at finding start had no quickfix: {titles:?}"
        );
    }

    #[test]
    fn impure_initializer_removal_is_not_offered_by_default() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { fixes = unsafe\n type_aware = false }\n",
        )
        .unwrap();
        let text = "const unused = bump();\nexport const live = 1;\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(
            uri.clone(),
            Document::new(text.into(), "typescript".into(), 1),
        );

        let titles = action_titles(&code_actions_for(&server, &uri, json!(["quickfix"])));
        assert!(
            !titles.iter().any(|title| title.contains("unused variable")),
            "impure initializer was offered without opt-in: {titles:?}"
        );
    }

    #[test]
    fn diagnostic_provider_is_advertised_only_for_pull_clients() {
        let temporary = tempfile::tempdir().unwrap();
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": {},
                }),
            )))
            .unwrap();
        let initialize = receive_response(&client, &RequestId::from(1)).unwrap();
        assert!(
            initialize["capabilities"]
                .get("diagnosticProvider")
                .is_none()
        );
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();

        let temporary = tempfile::tempdir().unwrap();
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": { "textDocument": { "diagnostic": {} } },
                }),
            )))
            .unwrap();
        let initialize = receive_response(&client, &RequestId::from(1)).unwrap();
        assert_eq!(
            initialize["capabilities"]["diagnosticProvider"]["identifier"],
            json!("dotfmt")
        );
        assert_eq!(
            initialize["capabilities"]["diagnosticProvider"]["interFileDependencies"],
            json!(true)
        );
        assert_eq!(
            initialize["capabilities"]["diagnosticProvider"]["workspaceDiagnostics"],
            json!(false)
        );
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn pull_reports_configuration_errors_as_related_documents() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        let dotfile_path = root.join("dotfmt.dotfile");
        std::fs::write(&dotfile_path, "typescript {}\n").unwrap();
        let source_path = root.join("src/a.ts");
        std::fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        let text = "export const a = 1;\n";
        std::fs::write(&source_path, text).unwrap();
        let source = uri::from_path(&source_path);
        let dotfile = uri::from_path(&dotfile_path);
        let config = uri::from_path(&root.join("tsconfig.json"));
        let (server, _receiver) = server_with_options(root, json!({ "trusted": true }));
        server.documents.lock().unwrap().open(
            source.clone(),
            Document::new(text.into(), "typescript".into(), 1),
        );
        let config_error =
            dotfmt_core::diagnostic::Diagnostic::config(&dotfile_path, 1, "bad configuration");
        server
            .diagnostics
            .publish_fatal(source.clone(), "typescript", text, 1, &[config_error]);
        server.diagnostics.set_tsc(
            &root.join("tsconfig.json"),
            1,
            vec![(
                config.clone(),
                vec![lsp_types::Diagnostic {
                    code: Some(NumberOrString::String("TS18003".into())),
                    message: "No inputs were found".into(),
                    ..lsp_types::Diagnostic::default()
                }],
            )],
        );
        let pull = |previous: Option<&str>| {
            let mut params = json!({ "textDocument": { "uri": source } });
            if let Some(previous) = previous {
                params["previousResultId"] = json!(previous);
            }
            server.diagnostic(&params).unwrap()
        };
        let report = pull(None);
        assert_eq!(report["kind"], json!("full"));
        assert_eq!(report["items"], json!([]));
        let related = report["relatedDocuments"].as_object().unwrap();
        assert_eq!(related.len(), 2, "{related:?}");
        assert_eq!(
            related[dotfile.as_str()]["items"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            related[config.as_str()]["items"][0]["code"],
            json!("TS18003")
        );
        let result_id = report["resultId"].as_str().unwrap().to_owned();
        assert_eq!(pull(Some(&result_id))["kind"], json!("unchanged"));

        let config_error = dotfmt_core::diagnostic::Diagnostic::config(
            &dotfile_path,
            1,
            "different configuration error",
        );
        server
            .diagnostics
            .publish_fatal(source.clone(), "typescript", text, 1, &[config_error]);
        let changed = pull(Some(&result_id));
        assert_eq!(changed["kind"], json!("full"));
        assert_ne!(changed["resultId"], json!(result_id));
    }

    #[cfg(unix)]
    #[test]
    fn pull_diagnostics_return_the_merged_set_and_refresh_after_tsc() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        write_fake_tsc(
            root,
            "echo \"src/a.ts(1,1): error TS2322: Type 'string' is not assignable to type 'number'.\"",
        );
        let text = "const = ;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(root),
                    "capabilities": { "textDocument": { "diagnostic": {} } },
                    "initializationOptions": { "trusted": true },
                }),
            )))
            .unwrap();
        let initialize = receive_response(&client, &RequestId::from(1)).unwrap();
        assert_eq!(
            initialize["capabilities"]["diagnosticProvider"]["identifier"],
            json!("dotfmt")
        );
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "typescript",
                        "version": 1,
                        "text": text,
                    }
                }),
            )))
            .unwrap();

        let mut saw_refresh = false;
        let mut saw_push = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut id = 100;
        let (result_id, items) = loop {
            assert!(
                Instant::now() < deadline,
                "pull never saw both dotfmt and tsc diagnostics"
            );
            client
                .sender
                .send(Message::Request(Request::new(
                    RequestId::from(id),
                    DocumentDiagnosticRequest::METHOD.into(),
                    json!({ "textDocument": { "uri": uri } }),
                )))
                .unwrap();
            let response = loop {
                let message = client
                    .receiver
                    .recv_timeout(Duration::from_secs(5))
                    .expect("pull response");
                match message {
                    Message::Response(response) if response.id == RequestId::from(id) => {
                        break response.response_result.expect("pull result");
                    }
                    Message::Request(request)
                        if request.method == "workspace/diagnostic/refresh" =>
                    {
                        saw_refresh = true;
                    }
                    Message::Notification(notification)
                        if notification.method == "textDocument/publishDiagnostics" =>
                    {
                        saw_push = true;
                    }
                    _ => {}
                }
            };
            if response["kind"] == json!("full") {
                let items = response["items"].as_array().cloned().unwrap_or_default();
                let dotfmt = items.iter().any(|item| item["source"] == json!("dotfmt"));
                let tsc = items
                    .iter()
                    .any(|item| item["source"] == json!("dotfmt(tsc)"));
                if dotfmt && tsc {
                    break (response["resultId"].as_str().unwrap().to_owned(), items);
                }
            }
            id += 1;
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(saw_refresh, "tsc completion did not ask for a refresh");
        assert!(!saw_push, "the pull client received push diagnostics");
        assert!(
            items
                .iter()
                .all(|item| item["severity"].as_u64() == Some(1)),
            "non-error diagnostics were reported: {items:?}"
        );

        id += 1;
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(id),
                DocumentDiagnosticRequest::METHOD.into(),
                json!({
                    "textDocument": { "uri": uri },
                    "previousResultId": result_id,
                }),
            )))
            .unwrap();
        let unchanged = receive_response(&client, &RequestId::from(id)).unwrap();
        assert_eq!(unchanged["kind"], json!("unchanged"));
        assert_eq!(unchanged["resultId"], json!(result_id));

        client
            .sender
            .send(Message::Notification(Notification::new(
                DidCloseTextDocument::METHOD.into(),
                json!({ "textDocument": { "uri": uri } }),
            )))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < deadline,
                "closed document kept its diagnostics"
            );
            id += 1;
            client
                .sender
                .send(Message::Request(Request::new(
                    RequestId::from(id),
                    DocumentDiagnosticRequest::METHOD.into(),
                    json!({ "textDocument": { "uri": uri } }),
                )))
                .unwrap();
            let response = receive_response(&client, &RequestId::from(id)).unwrap();
            if response["kind"] == json!("full")
                && response["items"].as_array().is_some_and(Vec::is_empty)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn pull_diagnostics_report_unsupported_documents_as_empty() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("notes.txt");
        let uri = uri::from_path(&path);
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(temporary.path()),
                    "capabilities": { "textDocument": { "diagnostic": {} } },
                }),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "plaintext",
                        "version": 1,
                        "text": "hello\n",
                    }
                }),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                DocumentDiagnosticRequest::METHOD.into(),
                json!({ "textDocument": { "uri": uri } }),
            )))
            .unwrap();
        let report = receive_response(&client, &RequestId::from(2)).unwrap();
        assert_eq!(report["kind"], json!("full"));
        assert_eq!(report["items"], json!([]));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(3),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(3));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn push_mode_still_publishes_diagnostics_without_pull() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        write_fake_tsc(
            root,
            "echo \"src/a.ts(1,7): error TS2322: Type 'string' is not assignable to type 'number'.\"",
        );
        let (server, receiver) = server_with_options(root, json!({ "trusted": true }));
        let (_path, uri) = open_typescript(&server, root, "const value: number = 'x';\n");
        let params = wait_for_tsc_diagnostics(&receiver, &uri);
        assert_eq!(
            params.diagnostics[0].code,
            Some(NumberOrString::String("TS2322".into()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn per_folder_type_aware_controls_tsc_for_each_root() {
        let temporary = tempfile::tempdir().unwrap();
        let root_a = temporary.path().join("a");
        let root_b = temporary.path().join("b");
        for root in [&root_a, &root_b] {
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
            std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
            write_fake_tsc(
                root,
                "echo \"src/a.ts(1,1): error TS2322: Type 'string' is not assignable.\"",
            );
        }
        let (server, receiver) =
            server_with_roots(&[&root_a, &root_b], json!({ "trusted": true }), json!({}));
        server
            .settings
            .configure_folder(&root_a, &json!({ "dotfmt.typeAware": false }));
        let (_path_a, _uri_a) = open_typescript(&server, &root_a, "const value: number = 'x';\n");
        let (_path_b, uri_b) = open_typescript(&server, &root_b, "const value: number = 'x';\n");
        wait_for_tsc_diagnostics(&receiver, &uri_b);
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !root_a.join("marker.log").exists(),
            "a folder with typeAware=false ran tsc"
        );
        assert!(
            root_b.join("marker.log").exists(),
            "the typeAware folder never ran tsc"
        );
    }

    #[cfg(unix)]
    #[test]
    fn changing_one_folder_does_not_clear_another_folders_diagnostics() {
        let temporary = tempfile::tempdir().unwrap();
        let root_a = temporary.path().join("a");
        let root_b = temporary.path().join("b");
        for root in [&root_a, &root_b] {
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(root.join("tsconfig.json"), "{}\n").unwrap();
            std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
            write_fake_tsc(
                root,
                "echo \"src/a.ts(1,1): error TS2322: Type 'string' is not assignable.\"",
            );
        }
        let (server, receiver) =
            server_with_roots(&[&root_a, &root_b], json!({ "trusted": true }), json!({}));
        let (_path_a, uri_a) = open_typescript(&server, &root_a, "const value: number = 'x';\n");
        let (_path_b, uri_b) = open_typescript(&server, &root_b, "const value: number = 'x';\n");
        wait_for_tsc_diagnostics(&receiver, &uri_a);
        wait_for_tsc_diagnostics(&receiver, &uri_b);
        assert!(
            !server
                .diagnostics
                .merged(&uri_b, None)
                .diagnostics
                .is_empty()
        );

        assert!(
            server
                .settings
                .configure_folder(&root_a, &json!({ "dotfmt.diagnostics.debounceMs": 1000 }),)
        );
        server.reload_folder(&root_a);
        let deadline = Instant::now() + Duration::from_millis(500);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            if let Ok(Message::Notification(notification)) = receiver.recv_timeout(remaining)
                && notification.method == "textDocument/publishDiagnostics"
            {
                let params: lsp_types::PublishDiagnosticsParams =
                    serde_json::from_value(notification.params).unwrap();
                assert_ne!(
                    params.uri, uri_b,
                    "reloading one folder republished another folder's URI"
                );
            }
        }
        assert!(
            !server
                .diagnostics
                .merged(&uri_b, None)
                .diagnostics
                .is_empty(),
            "reloading one folder cleared another folder's tsc entries"
        );
    }

    #[test]
    fn removing_a_workspace_folder_discards_debounced_diagnostics() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let text = "const = ;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (server, receiver) =
            server_with_options(root, json!({ "diagnostics": { "debounceMs": 200 } }));
        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "typescript",
                    "version": 1,
                    "text": text
                }
            }),
        ));

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("initial syntax diagnostics were never published");
            let Ok(Message::Notification(notification)) = receiver.recv_timeout(remaining) else {
                continue;
            };
            if notification.method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params: lsp_types::PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            if params.uri == uri && !params.diagnostics.is_empty() {
                break;
            }
        }

        server.notify(Notification::new(
            DidChangeWorkspaceFolders::METHOD.into(),
            json!({
                "event": {
                    "added": [],
                    "removed": [{ "uri": uri::from_path(root), "name": "root" }]
                }
            }),
        ));
        assert!(server.workspace.roots().is_empty());

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .expect("removal never cleared the diagnostics");
            let Ok(Message::Notification(notification)) = receiver.recv_timeout(remaining) else {
                continue;
            };
            if notification.method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params: lsp_types::PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            if params.uri == uri && params.diagnostics.is_empty() {
                break;
            }
        }

        let deadline = Instant::now() + Duration::from_millis(500);
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            let Ok(Message::Notification(notification)) = receiver.recv_timeout(remaining) else {
                continue;
            };
            if notification.method != "textDocument/publishDiagnostics" {
                continue;
            }
            let params: lsp_types::PublishDiagnosticsParams =
                serde_json::from_value(notification.params).unwrap();
            if params.uri == uri {
                assert!(
                    params.diagnostics.is_empty(),
                    "a removed folder republished diagnostics: {:?}",
                    params.diagnostics
                );
            }
        }
    }

    #[test]
    fn native_overlay_from_configuration_changes_width_and_quotes() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(
            root.join("dotfmt.dotfile"),
            "typescript { width = 120\n quote_style = double }\n",
        )
        .unwrap();
        let text = "const long = { first: 111111, second: 222222, third: 333333, fourth: 444444 };\nconst text = \"hello\";\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);

        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(root),
                    "capabilities": { "workspace": { "configuration": true } },
                }),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        let request = receive_request(&client, "workspace/configuration").expect("pull");
        client
            .sender
            .send(Message::Response(Response::new_ok(
                request.id,
                json!([
                    {
                        "format": {
                            "global": { "width": 40 },
                            "typescript": { "quote_style": "single" }
                        }
                    },
                    {}
                ]),
            )))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < deadline,
                "native overlay was never applied"
            );
            client
                .sender
                .send(Message::Request(Request::new(
                    RequestId::from(50),
                    DOCTOR_REQUEST.into(),
                    json!(null),
                )))
                .unwrap();
            let doctor = receive_response(&client, &RequestId::from(50)).unwrap();
            if doctor["default"]["hasFormat"] == json!(true)
                && doctor["folders"][0]["hasFormat"] == json!(false)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));

        client
            .sender
            .send(Message::Notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "typescript",
                        "version": 1,
                        "text": text
                    }
                }),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(51),
                Formatting::METHOD.into(),
                json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
            )))
            .unwrap();
        let edits: Vec<TextEdit> =
            serde_json::from_value(receive_response(&client, &RequestId::from(51)).unwrap())
                .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(formatted.contains("const text = 'hello';"), "{formatted}");
        assert!(
            formatted.contains("const long = {\n  first:"),
            "native width did not wrap the object: {formatted}"
        );

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(52),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(52));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn empty_native_strings_in_a_full_pull_inherit_and_format() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "css {}\n").unwrap();
        let text = ".card{color:red;}\n";
        let path = root.join("a.css");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);

        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "rootUri": uri::from_path(root),
                    "capabilities": { "workspace": { "configuration": true } },
                    "initializationOptions": {
                        "globalConfig": root.join(".dotfmt-test-global.dotfile")
                    },
                }),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();
        let request = receive_request(&client, "workspace/configuration").expect("pull");
        client
            .sender
            .send(Message::Response(Response::new_ok(
                request.id,
                json!([
                    {
                        "format": {
                            "css": { "block_selector_linebreak": "", "quotes": "" }
                        }
                    },
                    {}
                ]),
            )))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < deadline,
                "empty native strings were never applied"
            );
            client
                .sender
                .send(Message::Request(Request::new(
                    RequestId::from(50),
                    DOCTOR_REQUEST.into(),
                    json!(null),
                )))
                .unwrap();
            let doctor = receive_response(&client, &RequestId::from(50)).unwrap();
            if doctor["default"]["hasFormat"] == json!(true)
                && doctor["folders"][0]["hasFormat"] == json!(false)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));

        client
            .sender
            .send(Message::Notification(Notification::new(
                DidOpenTextDocument::METHOD.into(),
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "css",
                        "version": 1,
                        "text": text
                    }
                }),
            )))
            .unwrap();
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(51),
                Formatting::METHOD.into(),
                json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": 2, "insertSpaces": true }
                }),
            )))
            .unwrap();
        let edits: Vec<TextEdit> =
            serde_json::from_value(receive_response(&client, &RequestId::from(51)).unwrap())
                .unwrap();
        assert_eq!(
            apply_edits(text, &edits),
            ".card {\n  color: red;\n}\n",
            "empty native strings produced a configuration error"
        );

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(52),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(52));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn invalid_native_overlay_logs_and_falls_back() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript { width = 120 }\n").unwrap();
        let text =
            "const long = { first: 111111, second: 222222, third: 333333, fourth: 444444 };\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        let (server, receiver) = server_with_options(root, Value::Null);
        assert!(server.configure_default(&json!({ "format": "not-an-object" })));
        let log = loop {
            match receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("overlay log")
            {
                Message::Notification(notification)
                    if notification.method == "window/logMessage" =>
                {
                    break notification;
                }
                _ => continue,
            }
        };
        assert!(
            log.params["message"]
                .as_str()
                .unwrap()
                .contains("dotfmt.format"),
            "{}",
            log.params["message"]
        );
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = server
            .format_document(&uri, &document, &[], false, None)
            .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(
            formatted.contains("const long = { first:"),
            "a rejected overlay changed formatting: {formatted}"
        );
    }

    #[test]
    fn per_folder_native_overlays_differ() {
        let temporary = tempfile::tempdir().unwrap();
        let root_a = temporary.path().join("a");
        let root_b = temporary.path().join("b");
        let text =
            "const long = { first: 111111, second: 222222, third: 333333, fourth: 444444 };\n";
        for root in [&root_a, &root_b] {
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(root.join("dotfmt.dotfile"), "typescript { width = 120 }\n").unwrap();
            std::fs::write(root.join("a.ts"), text).unwrap();
        }
        let (server, _receiver) = server_with_roots(&[&root_a, &root_b], Value::Null, json!({}));
        server.configure_folder(&root_a, &json!({ "format": { "global": { "width": 40 } } }));
        server.configure_folder(
            &root_b,
            &json!({ "format": { "global": { "width": 120 } } }),
        );

        let mut outputs = Vec::new();
        for (root, uri) in [
            (&root_a, uri::from_path(&root_a.join("a.ts"))),
            (&root_b, uri::from_path(&root_b.join("a.ts"))),
        ] {
            let document = Document::new(text.into(), "typescript".into(), 1);
            server
                .documents
                .lock()
                .unwrap()
                .open(uri.clone(), document.clone());
            let edits = server
                .format_document(&uri, &document, &[], false, None)
                .unwrap();
            outputs.push((root, apply_edits(text, &edits)));
        }
        assert!(
            outputs[0].1.contains("const long = {\n  first:"),
            "folder a did not apply its width: {}",
            outputs[0].1
        );
        assert!(
            outputs[1].1.contains("const long = { first:"),
            "folder b inherited folder a's overlay: {}",
            outputs[1].1
        );
    }

    #[test]
    fn an_empty_format_extra_folder_inherits_the_default_overlay() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript { width = 120 }\n").unwrap();
        let text =
            "const long = { first: 111111, second: 222222, third: 333333, fourth: 444444 };\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        let server = test_server(root);
        assert!(server.configure_default(&json!({ "format": { "global": { "width": 40 } } })));
        server.configure_folder(root, &json!({ "formatExtra": {} }));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = server
            .format_document(&uri, &document, &[], false, None)
            .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(
            formatted.contains("const long = {\n  first:"),
            "an empty formatExtra folder stopped inheriting the default overlay: {formatted}"
        );
    }

    #[test]
    fn a_nested_root_does_not_inherit_a_parent_overlay() {
        let temporary = tempfile::tempdir().unwrap();
        let outer = temporary.path().join("work");
        let nested = outer.join("app");
        let text =
            "const long = { first: 111111, second: 222222, third: 333333, fourth: 444444 };\n";
        for root in [&outer, &nested] {
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(root.join("dotfmt.dotfile"), "typescript { width = 120 }\n").unwrap();
            std::fs::write(root.join("a.ts"), text).unwrap();
        }
        let (server, _receiver) = server_with_roots(&[&outer, &nested], Value::Null, json!({}));
        server.configure_folder(&outer, &json!({ "format": { "global": { "width": 40 } } }));

        let uri = uri::from_path(&nested.join("a.ts"));
        let document = Document::new(text.into(), "typescript".into(), 1);
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = server
            .format_document(&uri, &document, &[], false, None)
            .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(
            formatted.contains("const long = { first:"),
            "the nested root inherited the parent folder overlay: {formatted}"
        );
    }

    #[test]
    fn format_extra_is_overridden_by_format() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript { width = 120 }\n").unwrap();
        let text =
            "const long = { first: 111111, second: 222222, third: 333333, fourth: 444444 };\n";
        let path = root.join("a.ts");
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let document = Document::new(text.into(), "typescript".into(), 1);
        let (server, _receiver) = server_with_options(root, Value::Null);
        assert!(server.configure_default(&json!({
            "formatExtra": { "global": { "width": 40 } },
            "format": { "global": { "width": 120 } }
        })));
        server
            .documents
            .lock()
            .unwrap()
            .open(uri.clone(), document.clone());
        let edits = server
            .format_document(&uri, &document, &[], false, None)
            .unwrap();
        let formatted = apply_edits(text, &edits);
        assert!(
            formatted.contains("const long = { first:"),
            "formatExtra overrode format: {formatted}"
        );
    }

    #[test]
    fn configuration_pulls_are_per_folder_and_ignore_did_change_payloads() {
        let temporary = tempfile::tempdir().unwrap();
        let root_a = temporary.path().join("a");
        let root_b = temporary.path().join("b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();
        let folders: Vec<Value> = [&root_a, &root_b]
            .into_iter()
            .enumerate()
            .map(|(index, root)| {
                json!({ "uri": uri::from_path(root), "name": format!("root-{index}") })
            })
            .collect();
        let (server, client) = Connection::memory();
        let serving = std::thread::spawn(move || run(&server));
        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(1),
                "initialize".into(),
                json!({
                    "processId": null,
                    "capabilities": { "workspace": { "configuration": true } },
                    "workspaceFolders": folders,
                }),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(1)).unwrap();
        client
            .sender
            .send(Message::Notification(Notification::new(
                "initialized".into(),
                json!({}),
            )))
            .unwrap();

        let request = receive_request(&client, "workspace/configuration").expect("pull");
        let items = request.params["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["section"], json!("dotfmt"));
        assert!(items[0].get("scopeUri").is_none());
        assert_eq!(items[1]["scopeUri"], json!(uri::from_path(&root_a)));
        assert_eq!(items[2]["scopeUri"], json!(uri::from_path(&root_b)));
        client
            .sender
            .send(Message::Response(Response::new_ok(
                request.id,
                json!([
                    {},
                    { "dotfmt.typeAware": false },
                    {}
                ]),
            )))
            .unwrap();

        let folders = |client: &Connection| {
            client
                .sender
                .send(Message::Request(Request::new(
                    RequestId::from(50),
                    "dotfmt/doctor".into(),
                    json!(null),
                )))
                .unwrap();
            let doctor = receive_response(client, &RequestId::from(50)).unwrap();
            doctor["folders"].as_array().cloned().unwrap_or_default()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < deadline,
                "folder settings were never pulled"
            );
            let folders = folders(&client);
            if folders[0]["typeAware"] == json!(false) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        client
            .sender
            .send(Message::Notification(Notification::new(
                DidChangeConfiguration::METHOD.into(),
                json!({ "settings": { "dotfmt.typeAware": false } }),
            )))
            .unwrap();
        let request = receive_request(&client, "workspace/configuration").expect("repull");
        assert_eq!(request.params["items"].as_array().unwrap().len(), 3);
        client
            .sender
            .send(Message::Response(Response::new_ok(
                request.id,
                json!([
                    {},
                    { "dotfmt.typeAware": false },
                    { "dotfmt.diagnostics.syntax": false }
                ]),
            )))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < deadline,
                "re-pulled settings were never applied"
            );
            let folders = folders(&client);
            if folders[1]["syntax"] == json!(false) {
                assert_eq!(folders[0]["typeAware"], json!(false));
                assert_eq!(folders[1]["typeAware"], json!(true));
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }

        client
            .sender
            .send(Message::Request(Request::new(
                RequestId::from(2),
                "shutdown".into(),
                json!(null),
            )))
            .unwrap();
        let _ = receive_response(&client, &RequestId::from(2));
        client
            .sender
            .send(Message::Notification(Notification::new(
                "exit".into(),
                json!(null),
            )))
            .unwrap();
        serving.join().unwrap().unwrap();
    }

    #[test]
    fn did_open_requests_a_missing_folder_configuration() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        std::fs::write(root.join("dotfmt.dotfile"), "typescript {}\n").unwrap();
        let text = "const value=1;\n";
        let path = root.join("src/a.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let uri = uri::from_path(&path);
        let (sender, receiver) = crossbeam_channel::unbounded();
        let params: InitializeParams = serde_json::from_value(json!({
            "processId": null,
            "rootUri": uri::from_path(root),
            "capabilities": { "workspace": { "configuration": true } },
        }))
        .unwrap();
        let server = Arc::new(Server::new(sender, &params));
        let responder = {
            let client = Arc::clone(&server.client);
            let receiver = receiver.clone();
            let expected = uri::from_path(root);
            std::thread::spawn(move || {
                let request = loop {
                    match receiver
                        .recv_timeout(Duration::from_secs(5))
                        .expect("configuration request")
                    {
                        Message::Request(request)
                            if request.method == "workspace/configuration" =>
                        {
                            break request;
                        }
                        _ => continue,
                    }
                };
                assert_eq!(
                    request.params["items"][0]["scopeUri"],
                    json!(expected),
                    "the folder request did not carry its scopeUri"
                );
                client.response(Response::new_ok(
                    request.id,
                    json!([{ "dotfmt.diagnostics.syntax": false }]),
                ));
            })
        };
        server.notify(Notification::new(
            DidOpenTextDocument::METHOD.into(),
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "typescript",
                    "version": 1,
                    "text": text,
                }
            }),
        ));
        responder.join().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && server.settings_for_root(root).syntax_diagnostics {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!server.settings_for_root(root).syntax_diagnostics);
    }
}
