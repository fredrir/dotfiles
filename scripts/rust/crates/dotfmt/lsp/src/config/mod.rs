use std::path::Path;

use dotfmt_core::config::CONFIG_NAME;
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CompletionItem, Diagnostic,
    DiagnosticSeverity, DocumentSymbol, FoldingRange, Hover, Location, NumberOrString, Position,
    SymbolInformation, TextEdit, Uri,
};
use serde_json::{Value, json};

use crate::actions::{self, Capabilities};
use crate::documents::Document;
use crate::workspace::Workspace;

mod complete;
mod hover;
mod inherit;
mod outline;
mod schema;
mod syntax;
mod validate;

use inherit::Inherited;
pub use validate::Problem;

pub const LANGUAGE_ID: &str = "dotfmt";
pub const TRIGGERS: [&str; 4] = ["=", " ", "[", ","];

const PREFIX: &str = "dotfmt.";
const SUFFIX: &str = ".dotfile";

pub fn is_config(path: Option<&Path>, language_id: &str) -> bool {
    language_id == LANGUAGE_ID
        || path
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name == CONFIG_NAME
                    || (name.len() > CONFIG_NAME.len()
                        && name.starts_with(PREFIX)
                        && name.ends_with(SUFFIX))
            })
}

pub fn selector() -> Value {
    json!([
        { "language": LANGUAGE_ID },
        { "scheme": "file", "pattern": format!("**/{CONFIG_NAME}") },
        { "scheme": "file", "pattern": format!("**/{PREFIX}*{SUFFIX}") },
    ])
}

pub fn problems(text: &str, path: &Path, workspace: &Workspace) -> Vec<Problem> {
    let tree = syntax::parse(text);
    validate::validate(text, &tree, path, &Inherited::load(workspace, path))
}

pub fn diagnostic(problem: &Problem, range: lsp_types::Range) -> Diagnostic {
    Diagnostic {
        range,
        severity: Some(DiagnosticSeverity::ERROR),
        code: Some(NumberOrString::String("configuration".into())),
        source: Some("dotfmt".into()),
        message: problem.message.clone(),
        ..Diagnostic::default()
    }
}

pub fn quickfixes(
    document: &Document,
    uri: &Uri,
    path: &Path,
    workspace: &Workspace,
    range: lsp_types::Range,
    capabilities: Capabilities,
) -> Vec<CodeActionOrCommand> {
    let Some(selection) = document.range(range) else {
        return Vec::new();
    };
    problems(document.text(), path, workspace)
        .iter()
        .filter(|problem| {
            problem.span.start <= selection.end && selection.start <= problem.span.end
        })
        .filter_map(|problem| {
            let fix = problem.fix.as_ref()?;
            let (span, text) = fix.edit();
            let title = fix.title();
            let edit = TextEdit {
                range: document.lsp_range(&span),
                new_text: text.to_owned(),
            };
            Some(CodeActionOrCommand::CodeAction(CodeAction {
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic(problem, document.lsp_range(&problem.span))]),
                edit: Some(actions::workspace_edit(
                    document,
                    uri,
                    vec![edit],
                    &title,
                    false,
                    capabilities,
                )),
                is_preferred: Some(true),
                title,
                ..CodeAction::default()
            }))
        })
        .collect()
}

pub fn completion(
    document: &Document,
    position: Position,
    trigger: Option<char>,
    snippets: bool,
) -> Vec<CompletionItem> {
    let Some(offset) = document.offset(position) else {
        return Vec::new();
    };
    complete::complete(&complete::Request {
        document,
        tree: &syntax::parse(document.text()),
        offset,
        trigger,
        snippets,
    })
}

pub fn hover(
    document: &Document,
    position: Position,
    path: &Path,
    workspace: &Workspace,
) -> Option<Hover> {
    let offset = document.offset(position)?;
    let tree = syntax::parse(document.text());
    hover::hover(document, &tree, offset, &Inherited::load(workspace, path))
}

pub fn symbols(document: &Document) -> Vec<DocumentSymbol> {
    outline::symbols(document, &syntax::parse(document.text()))
}

pub fn flat_symbols(document: &Document, uri: &Uri) -> Vec<SymbolInformation> {
    fn flatten(
        symbols: Vec<DocumentSymbol>,
        container: Option<&str>,
        uri: &Uri,
        flat: &mut Vec<SymbolInformation>,
    ) {
        for symbol in symbols {
            #[allow(deprecated)]
            flat.push(SymbolInformation {
                name: symbol.name.clone(),
                kind: symbol.kind,
                tags: None,
                deprecated: None,
                location: Location::new(uri.clone(), symbol.range),
                container_name: container.map(str::to_owned),
            });
            flatten(
                symbol.children.unwrap_or_default(),
                Some(&symbol.name),
                uri,
                flat,
            );
        }
    }
    let mut flat = Vec::new();
    flatten(symbols(document), None, uri, &mut flat);
    flat
}

pub fn folding(document: &Document) -> Vec<FoldingRange> {
    outline::folding(document, &syntax::parse(document.text()))
}
