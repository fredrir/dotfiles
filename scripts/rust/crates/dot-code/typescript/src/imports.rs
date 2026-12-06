use std::path::Path;

use dot_code_core::Edit;
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast::ast::{BindingIdentifier, ImportDeclaration, ImportDeclarationSpecifier, Statement};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::{SourceType, Span};

const COMMENT: &str = "//";
const JSX_FACTORY: &str = "React";

pub fn remove_unused_imports(source: &str, path: &Path, language: &str) -> Option<Vec<Edit>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type(path, language)).parse();
    if parsed.fatal_error || parsed.diagnostics.has_errors() {
        return None;
    }
    let semantic = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program)
        .semantic;
    let scoping = semantic.scoping();
    let jsx = semantic.nodes().iter().any(|node| {
        matches!(
            node.kind(),
            AstKind::JSXOpeningElement(_) | AstKind::JSXOpeningFragment(_)
        )
    });
    let unused = |local: &BindingIdentifier| {
        !(jsx && local.name == JSX_FACTORY)
            && local
                .symbol_id
                .get()
                .is_some_and(|symbol_id| scoping.symbol_is_unused(symbol_id))
    };
    let mut edits = Vec::new();
    for statement in &parsed.program.body {
        match statement {
            Statement::ImportDeclaration(declaration) => {
                edits.extend(declaration_edits(source, declaration, &unused));
            }
            Statement::TSImportEqualsDeclaration(declaration) if unused(&declaration.id) => {
                edits.push(delete_statement(source, declaration.span));
            }
            _ => {}
        }
    }
    Some(edits)
}

fn source_type(path: &Path, language: &str) -> SourceType {
    let typescript = language.starts_with("typescript");
    SourceType::from_path(path)
        .ok()
        .filter(|source_type| source_type.is_typescript() == typescript)
        .unwrap_or(match language {
            "typescript" => SourceType::ts(),
            "typescriptreact" => SourceType::tsx(),
            _ => SourceType::jsx(),
        })
}

fn declaration_edits(
    source: &str,
    declaration: &ImportDeclaration,
    unused: &impl Fn(&BindingIdentifier) -> bool,
) -> Vec<Edit> {
    let Some(specifiers) = declaration.specifiers.as_ref() else {
        return Vec::new();
    };
    let removed: Vec<bool> = specifiers
        .iter()
        .map(|specifier| unused(local(specifier)))
        .collect();
    if !removed.contains(&true) {
        return Vec::new();
    }
    if removed.iter().all(|removed| *removed) {
        return vec![delete_statement(source, declaration.span)];
    }

    let mut default = None;
    let mut namespace = None;
    let mut named = Vec::new();
    for (specifier, removed) in specifiers.iter().zip(removed) {
        match specifier {
            ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
                default = Some((specifier.span, removed));
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
                namespace = Some((specifier.span, removed));
            }
            ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
                named.push((specifier.span, removed));
            }
        }
    }
    let braces = named.first().zip(named.last()).map(|(first, last)| {
        let open = source[..first.0.start as usize].rfind('{').unwrap_or(0);
        let close = source[last.0.end as usize..declaration.source.span.start as usize]
            .find('}')
            .map_or(last.0.end as usize, |index| last.0.end as usize + index + 1);
        open..close
    });
    let rest = namespace
        .map(|(span, _)| span.start as usize..span.end as usize)
        .or(braces);
    let rest_removed = match namespace {
        Some((_, removed)) => removed,
        None => named.iter().all(|(_, removed)| *removed),
    };
    match (default, rest) {
        (Some((span, true)), Some(rest)) => {
            let mut edits = vec![Edit::delete(span.start as usize..rest.start)];
            edits.extend(named_edits(&named));
            edits
        }
        (Some((span, false)), Some(rest)) if rest_removed => {
            vec![Edit::delete(span.end as usize..rest.end)]
        }
        _ => named_edits(&named),
    }
}

fn named_edits(named: &[(Span, bool)]) -> Vec<Edit> {
    let Some(last_kept) = named.iter().rposition(|(_, removed)| !removed) else {
        return Vec::new();
    };
    let mut edits: Vec<Edit> = Vec::new();
    for (index, (span, removed)) in named.iter().enumerate().take(last_kept) {
        if !removed {
            continue;
        }
        let end = named[index + 1].0.start as usize;
        match edits.last_mut() {
            Some(edit) if edit.range.end == span.start as usize => edit.range.end = end,
            _ => edits.push(Edit::delete(span.start as usize..end)),
        }
    }
    if last_kept + 1 < named.len() {
        let end = named[named.len() - 1].0.end as usize;
        edits.push(Edit::delete(named[last_kept].0.end as usize..end));
    }
    edits
}

fn delete_statement(source: &str, span: Span) -> Edit {
    Edit::delete_statement(source, span.start as usize..span.end as usize, COMMENT)
}

fn local<'a>(specifier: &'a ImportDeclarationSpecifier<'a>) -> &'a BindingIdentifier<'a> {
    match specifier {
        ImportDeclarationSpecifier::ImportSpecifier(specifier) => &specifier.local,
        ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => &specifier.local,
        ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => &specifier.local,
    }
}
