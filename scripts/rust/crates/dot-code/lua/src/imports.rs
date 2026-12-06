use std::collections::HashSet;
use std::ops::Range;

use dot_code_core::Edit;
use full_moon::ast::{Call, Expression, LocalAssignment, Prefix, Stmt, Suffix, Var};
use full_moon::node::Node;
use full_moon::tokenizer::TokenReference;
use selene_lib::lints::AstContext;

const COMMENT: &str = "--";
const REQUIRE: &str = "require";

pub fn remove_unused_imports(source: &str) -> Option<Vec<Edit>> {
    let ast = full_moon::parse(source).ok()?;
    let scopes = AstContext::from_ast(&ast).scope_manager;
    let unused: HashSet<(usize, usize)> = scopes
        .variables
        .iter()
        .filter(|(_, variable)| {
            variable.references.iter().all(|reference| {
                variable
                    .identifiers
                    .contains(&scopes.references[*reference].identifier)
            })
        })
        .flat_map(|(_, variable)| variable.identifiers.iter().copied())
        .collect();
    Some(
        ast.nodes()
            .stmts_with_semicolon()
            .filter_map(|(statement, semicolon)| match statement {
                Stmt::LocalAssignment(local) => {
                    local_edit(source, local, semicolon.as_ref(), &unused)
                }
                _ => None,
            })
            .collect(),
    )
}

fn local_edit(
    source: &str,
    local: &LocalAssignment,
    semicolon: Option<&TokenReference>,
    unused: &HashSet<(usize, usize)>,
) -> Option<Edit> {
    let names: Vec<_> = local.names().pairs().collect();
    let expressions: Vec<&Expression> = local.expressions().iter().collect();
    if names.len() != expressions.len() || !expressions.iter().all(|value| is_require(value)) {
        return None;
    }
    let removed: Vec<bool> = names
        .iter()
        .map(|name| {
            span(name.value()).is_some_and(|range| unused.contains(&(range.start, range.end)))
        })
        .collect();
    if !removed.contains(&true) {
        return None;
    }
    let statement = span(local)?;
    if removed.iter().all(|removed| *removed) {
        let end = semicolon
            .and_then(span)
            .map_or(statement.end, |range| range.end);
        return Some(Edit::delete_statement(
            source,
            statement.start..end,
            COMMENT,
        ));
    }

    let equal = span(local.equal_token()?)?;
    let mut kept_names = Vec::new();
    let mut kept_values = Vec::new();
    for ((name, value), removed) in names.iter().zip(&expressions).zip(&removed) {
        if *removed {
            continue;
        }
        let end = name
            .punctuation()
            .and_then(span)
            .map_or(equal.start, |range| range.start);
        kept_names.push(source[span(name.value())?.start..end].trim_end());
        kept_values.push(&source[span(*value)?]);
    }
    Some(Edit {
        range: statement,
        text: format!(
            "local {} = {}",
            kept_names.join(", "),
            kept_values.join(", ")
        ),
    })
}

fn is_require(expression: &Expression) -> bool {
    let (prefix, suffixes): (&Prefix, Vec<&Suffix>) = match expression {
        Expression::FunctionCall(call) => (call.prefix(), call.suffixes().collect()),
        Expression::Var(Var::Expression(var)) => (var.prefix(), var.suffixes().collect()),
        _ => return false,
    };
    let (Prefix::Name(name), [first, rest @ ..]) = (prefix, suffixes.as_slice()) else {
        return false;
    };
    name.token().to_string() == REQUIRE
        && matches!(first, Suffix::Call(Call::AnonymousCall(_)))
        && rest.iter().all(|suffix| matches!(suffix, Suffix::Index(_)))
}

fn span(node: &impl Node) -> Option<Range<usize>> {
    let (start, end) = node.range()?;
    Some(start.bytes()..end.bytes())
}
