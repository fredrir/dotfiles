use std::ops::Range;
use std::path::Path;

use dot_code_core::block::{self, Bracket, Pairs};
use oxc_allocator::Allocator;
use oxc_ast::AstKind;
use oxc_ast_visit::Visit;
use oxc_parser::config::TokensParserConfig;
use oxc_parser::{Kind, Parser, Token};
use oxc_span::{GetSpan, Span};

use crate::path;

const SUBSTITUTION: usize = "${".len();
const SEPARATOR: char = ',';

pub fn enclosing_blocks(
    source: &str,
    file: &Path,
    language: &str,
    selections: &[Range<usize>],
) -> Option<Vec<Option<Range<usize>>>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, crate::source_type(file, language))
        .with_config(TokensParserConfig)
        .parse();
    if parsed.fatal_error {
        return None;
    }
    let mut regions = brackets(&parsed.tokens);
    let mut elements = Elements(Vec::new());
    elements.visit_program(&parsed.program);
    regions.append(&mut elements.0);
    Some(
        selections
            .iter()
            .map(|selection| {
                block::enclosing(&regions, selection)
                    .into_iter()
                    .map(|region| {
                        let path = path::enclosing(&parsed.program, &region);
                        construct(source, &path, region)
                    })
                    .find(|range| range != selection)
            })
            .collect(),
    )
}

fn brackets(tokens: &[Token]) -> Vec<Range<usize>> {
    let mut pairs = Pairs::default();
    for token in tokens {
        let (start, end) = (token.start() as usize, token.end() as usize);
        match token.kind() {
            Kind::LParen => pairs.open(Bracket::Round, start),
            Kind::LBrack => pairs.open(Bracket::Square, start),
            Kind::LCurly => pairs.open(Bracket::Curly, start),
            Kind::RParen => pairs.close(Bracket::Round, end),
            Kind::RBrack => pairs.close(Bracket::Square, end),
            Kind::RCurly => pairs.close(Bracket::Curly, end),
            Kind::TemplateHead => pairs.open(Bracket::Curly, end - SUBSTITUTION),
            Kind::TemplateMiddle => {
                pairs.close(Bracket::Curly, start + 1);
                pairs.open(Bracket::Curly, end - SUBSTITUTION);
            }
            Kind::TemplateTail => pairs.close(Bracket::Curly, start + 1),
            _ => {}
        }
    }
    pairs.regions()
}

struct Elements(Vec<Range<usize>>);

impl<'a> Visit<'a> for Elements {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if is_element(kind) {
            self.0.push(range(kind.span()));
        }
    }
}

fn construct(source: &str, path: &[AstKind], region: Range<usize>) -> Range<usize> {
    let holder = path.len().checked_sub(1);
    let Some(mut index) = holder.filter(|index| !matches!(path[*index], AstKind::Program(_)))
    else {
        return region;
    };
    while !is_element(path[index])
        && let Some(parent) = owner(path, index)
    {
        index = parent;
    }
    let whole = range(path[index].span());
    if is_signature(path[index]) && source[whole.clone()].ends_with(SEPARATOR) {
        return whole.start..whole.end - SEPARATOR.len_utf8();
    }
    whole
}

fn owner(path: &[AstKind], index: usize) -> Option<usize> {
    let parent = index.checked_sub(1)?;
    let (outer, inner) = (path[parent], path[index]);
    match outer {
        AstKind::Program(_) => None,
        AstKind::TSTypeAnnotation(_) => parent
            .checked_sub(1)
            .filter(|index| matches!(path[*index], AstKind::TSPropertySignature(_))),
        _ => (outer.span() == inner.span() || owns(outer, inner)).then_some(parent),
    }
}

fn owns(outer: AstKind, inner: AstKind) -> bool {
    match outer {
        AstKind::IfStatement(_) => {
            matches!(inner, AstKind::BlockStatement(_) | AstKind::IfStatement(_))
        }
        AstKind::ForStatement(_)
        | AstKind::ForInStatement(_)
        | AstKind::ForOfStatement(_)
        | AstKind::WhileStatement(_)
        | AstKind::DoWhileStatement(_)
        | AstKind::WithStatement(_)
        | AstKind::CatchClause(_) => matches!(inner, AstKind::BlockStatement(_)),
        AstKind::TryStatement(_) => {
            matches!(inner, AstKind::BlockStatement(_) | AstKind::CatchClause(_))
        }
        AstKind::SwitchCase(case) => {
            matches!(inner, AstKind::BlockStatement(_)) && case.consequent.len() == 1
        }
        AstKind::Function(_) => {
            matches!(
                inner,
                AstKind::FunctionBody(_) | AstKind::FormalParameters(_)
            )
        }
        AstKind::TSFunctionType(_)
        | AstKind::TSConstructorType(_)
        | AstKind::TSMethodSignature(_)
        | AstKind::TSCallSignatureDeclaration(_)
        | AstKind::TSConstructSignatureDeclaration(_) => {
            matches!(inner, AstKind::FormalParameters(_))
        }
        AstKind::Class(_) => matches!(inner, AstKind::ClassBody(_)),
        AstKind::TSInterfaceDeclaration(_) => matches!(inner, AstKind::TSInterfaceBody(_)),
        AstKind::TSEnumDeclaration(_) => matches!(inner, AstKind::TSEnumBody(_)),
        AstKind::TSNamespaceDeclaration(_)
        | AstKind::TSExternalModuleDeclaration(_)
        | AstKind::TSGlobalDeclaration(_) => matches!(inner, AstKind::TSModuleBlock(_)),
        AstKind::TaggedTemplateExpression(_) => matches!(inner, AstKind::TemplateLiteral(_)),
        AstKind::JSXAttribute(_) => matches!(inner, AstKind::JSXExpressionContainer(_)),
        AstKind::VariableDeclaration(declaration) => declaration.declarations.len() == 1,
        AstKind::TSAsExpression(wrapper) => wrapper.expression.span() == inner.span(),
        AstKind::TSSatisfiesExpression(wrapper) => wrapper.expression.span() == inner.span(),
        AstKind::TSTypeAssertion(wrapper) => wrapper.expression.span() == inner.span(),
        AstKind::ComputedMemberExpression(member) => member.object.span() == inner.span(),
        AstKind::CallExpression(call) => call.callee.span() == inner.span(),
        AstKind::NewExpression(call) => call.callee.span() == inner.span(),
        AstKind::LabeledStatement(_)
        | AstKind::ArrowFunctionExpression(_)
        | AstKind::VariableDeclarator(_)
        | AstKind::ObjectProperty(_)
        | AstKind::BindingProperty(_)
        | AstKind::MethodDefinition(_)
        | AstKind::PropertyDefinition(_)
        | AstKind::AccessorProperty(_)
        | AstKind::TSTypeAliasDeclaration(_)
        | AstKind::AssignmentExpression(_)
        | AstKind::ExpressionStatement(_)
        | AstKind::ReturnStatement(_)
        | AstKind::ThrowStatement(_)
        | AstKind::ExportDeclaration(_)
        | AstKind::ExportDefaultDeclaration(_)
        | AstKind::TSExportAssignment(_)
        | AstKind::AwaitExpression(_)
        | AstKind::YieldExpression(_)
        | AstKind::SpreadElement(_)
        | AstKind::UnaryExpression(_)
        | AstKind::TSNonNullExpression(_)
        | AstKind::StaticMemberExpression(_)
        | AstKind::PrivateFieldExpression(_) => true,
        _ => false,
    }
}

fn is_element(kind: AstKind) -> bool {
    matches!(kind, AstKind::JSXElement(_) | AstKind::JSXFragment(_))
}

fn is_signature(kind: AstKind) -> bool {
    matches!(
        kind,
        AstKind::TSPropertySignature(_)
            | AstKind::TSMethodSignature(_)
            | AstKind::TSIndexSignature(_)
            | AstKind::TSCallSignatureDeclaration(_)
            | AstKind::TSConstructSignatureDeclaration(_)
    )
}

fn range(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}
