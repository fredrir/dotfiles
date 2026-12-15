use std::ops::Range;

use dot_code_core::{Action, Edit, Request, Trigger};
use oxc_ast::AstKind;
use oxc_ast::ast::{
    ArrowFunctionBody, ArrowFunctionExpression, BindingPattern, ClassElement, Declaration,
    ExportDefaultDeclarationKind, Expression, FormalParameters, Function, FunctionBody,
    FunctionType, MethodDefinition, MethodDefinitionKind, Program, PropertyDefinition, PropertyKey,
    PropertyKind, Statement, TSType, TSTypeAnnotation, TSTypeParameterDeclaration,
    VariableDeclaration,
};
use oxc_ast_visit::Visit;
use oxc_span::{GetSpan, Span};

use crate::layout::{self, Layout};
use crate::path::statements;

pub const ARROW: &str = "refactor.rewrite.function.dotCode.arrow";
pub const REGULAR: &str = "refactor.rewrite.function.dotCode.regular";

const TO_ARROW: &str = "Convert to arrow function";
const TO_REGULAR: &str = "Convert to regular function";

type Outcome = Result<Edit, &'static str>;

pub fn actions<'a>(program: &Program<'a>, path: &[AstKind<'a>], request: &Request) -> Vec<Action> {
    let Some((ancestors, callable)) = locate(path) else {
        return Vec::new();
    };
    let (title, kind, parameters) = match callable {
        Callable::Regular(function) => (TO_ARROW, ARROW, function.params.span),
        Callable::Arrow(arrow) => (TO_REGULAR, REGULAR, arrow.params.span),
    };
    let past_head = request.selection.end > parameters.start as usize;
    if !request.wants(kind) || (request.trigger == Trigger::Automatic && past_head) {
        return Vec::new();
    }
    let rewrite = Rewrite {
        program,
        source: request.source,
        tsx: request.language == "typescriptreact",
        ancestors: &ancestors,
        layout: Layout::detect(request.source, program),
    };
    let outcome = match callable {
        Callable::Regular(function) => rewrite.arrow(function),
        Callable::Arrow(arrow) => rewrite.regular(arrow),
    };
    match outcome {
        Ok(edit) => vec![Action::new(title, kind, vec![edit])],
        Err(reason) if request.explains() => vec![Action::disabled(title, kind, reason)],
        Err(_) => Vec::new(),
    }
}

#[derive(Clone, Copy)]
enum Callable<'a> {
    Regular(&'a Function<'a>),
    Arrow(&'a ArrowFunctionExpression<'a>),
}

impl<'a> Callable<'a> {
    fn value(expression: &'a Expression<'a>) -> Option<Self> {
        match expression {
            Expression::FunctionExpression(function) => Some(Self::Regular(function)),
            Expression::ArrowFunctionExpression(arrow) => Some(Self::Arrow(arrow)),
            _ => None,
        }
    }
}

fn locate<'a>(path: &[AstKind<'a>]) -> Option<(Vec<AstKind<'a>>, Callable<'a>)> {
    path.iter().enumerate().rev().find_map(|(index, kind)| {
        let callable = match *kind {
            AstKind::Function(function) => Callable::Regular(function),
            AstKind::ArrowFunctionExpression(arrow) => Callable::Arrow(arrow),
            holder => {
                let (callable, inner) = held(holder)?;
                return Some(([&path[..=index], &inner[..]].concat(), callable));
            }
        };
        Some((path[..index].to_vec(), callable))
    })
}

fn held<'a>(holder: AstKind<'a>) -> Option<(Callable<'a>, Vec<AstKind<'a>>)> {
    let mut inner = Vec::new();
    let callable = match holder {
        AstKind::MethodDefinition(method) => Callable::Regular(&method.value),
        AstKind::PropertyDefinition(property) => Callable::value(property.value.as_ref()?)?,
        AstKind::ObjectProperty(property) => Callable::value(&property.value)?,
        AstKind::VariableDeclarator(declarator) => Callable::value(declarator.init.as_ref()?)?,
        AstKind::VariableDeclaration(declaration) => lone(declaration, &mut inner)?,
        AstKind::ExportDeclaration(export) => match &export.declaration {
            Declaration::FunctionDeclaration(function) => Callable::Regular(function),
            Declaration::VariableDeclaration(declaration) => {
                inner.push(AstKind::VariableDeclaration(declaration));
                lone(declaration, &mut inner)?
            }
            _ => return None,
        },
        AstKind::ExportDefaultDeclaration(export) => match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                Callable::Regular(function)
            }
            other => Callable::value(other.as_expression()?)?,
        },
        _ => return None,
    };
    Some((callable, inner))
}

fn lone<'a>(
    declaration: &'a VariableDeclaration<'a>,
    inner: &mut Vec<AstKind<'a>>,
) -> Option<Callable<'a>> {
    let [declarator] = declaration.declarations.as_slice() else {
        return None;
    };
    inner.push(AstKind::VariableDeclarator(declarator));
    Callable::value(declarator.init.as_ref()?)
}

struct Rewrite<'r, 'a> {
    program: &'r Program<'a>,
    source: &'r str,
    tsx: bool,
    ancestors: &'r [AstKind<'a>],
    layout: Layout,
}

impl<'a> Rewrite<'_, 'a> {
    fn arrow(&self, function: &Function<'a>) -> Outcome {
        let source = self.source;
        let parent = self.ancestors.last().copied();
        let method = match parent {
            Some(AstKind::MethodDefinition(method)) if method.value.span == function.span => {
                Some(method)
            }
            _ => None,
        };
        let shorthand = match parent {
            Some(AstKind::ObjectProperty(property))
                if property.value.span() == function.span
                    && (property.method || property.kind != PropertyKind::Init) =>
            {
                Some(property)
            }
            _ => None,
        };
        if method.is_some_and(|method| method.kind != MethodDefinitionKind::Method)
            || shorthand.is_some_and(|property| property.kind != PropertyKind::Init)
        {
            return Err("Constructors and accessors stay methods");
        }
        let Some(body) = function.body.as_deref() else {
            return Err("Only functions with a body become arrow functions");
        };
        if function.generator {
            return Err("Generators cannot be arrow functions");
        }
        if function.return_type.as_deref().is_some_and(asserts) {
            return Err("Assertion functions must stay explicitly declared");
        }
        let mut captures = Captures {
            member: method.is_some(),
            ..Captures::default()
        };
        captures.visit_formal_parameters(&function.params);
        captures.visit_function_body(body);
        if function.this_param.is_some() {
            return Err(Capture::This.own());
        }
        if let Some(capture) = captures.found {
            return Err(capture.own());
        }
        let indent = layout::indentation(source, function.span.start as usize);
        let arrow = format!(
            "{}{} => {}",
            modifier(function.r#async),
            self.signature(
                function.type_parameters.as_deref(),
                &function.params,
                function.return_type.as_deref(),
                true,
            ),
            self.concise(body, indent)
                .unwrap_or_else(|| body.span.source_text(source).to_string()),
        );
        if let Some(method) = method {
            return self.field(method, function, &arrow);
        }
        if let Some(property) = shorthand {
            let name = key(source, property.span, &property.key, property.computed);
            return Ok(Edit {
                range: range(property.span),
                text: format!("{}: {arrow}", &source[name]),
            });
        }
        if function.r#type == FunctionType::FunctionDeclaration {
            return self.variable(function, &arrow);
        }
        if let Some(id) = &function.id {
            let mut mentions = Mentions::new(id.name.as_str(), false);
            mentions.visit_formal_parameters(&function.params);
            mentions.visit_function_body(body);
            if mentions.found {
                return Err("The function refers to itself by name");
            }
        }
        if matches!(parent, Some(AstKind::NewExpression(new)) if new.callee.span() == function.span)
        {
            return Err("Arrow functions cannot be constructed");
        }
        let text = if operand(parent, function.span) && !parenthesized(source, function.span) {
            format!("({arrow})")
        } else {
            arrow
        };
        Ok(Edit {
            range: range(function.span),
            text,
        })
    }

    fn variable(&self, function: &Function<'a>, arrow: &str) -> Outcome {
        let source = self.source;
        let terminator = self.layout.terminator();
        let Some(id) = &function.id else {
            return Ok(Edit {
                range: layout::with_terminator(source, function.span),
                text: format!("{arrow}{terminator}"),
            });
        };
        let name = id.name.as_str();
        let siblings = self
            .ancestors
            .iter()
            .rev()
            .find_map(|kind| statements(*kind))
            .unwrap_or_default();
        if siblings
            .iter()
            .filter(|statement| declares(statement, name))
            .count()
            > 1
        {
            return Err("Overloaded functions cannot become arrow functions");
        }
        let mut earlier = Mentions::new(name, true);
        for statement in siblings
            .iter()
            .take_while(|statement| statement.span().end <= function.span.start)
        {
            if !matches!(statement, Statement::ExportNamedDeclaration(_)) {
                earlier.visit_statement(statement);
            }
        }
        if earlier.found {
            return Err("Uses before the definition rely on function hoisting");
        }
        let constant = format!("const {name} = {arrow}{terminator}");
        Ok(match self.ancestors.last() {
            Some(AstKind::ExportDefaultDeclaration(export)) => {
                let newline = self.layout.newline;
                let indent = layout::indentation(source, export.span.start as usize);
                Edit {
                    range: layout::with_terminator(source, export.span),
                    text: format!(
                        "{constant}{newline}{newline}{indent}export default {name}{terminator}"
                    ),
                }
            }
            _ => Edit {
                range: layout::with_terminator(source, function.span),
                text: constant,
            },
        })
    }

    fn field(
        &self,
        method: &MethodDefinition<'a>,
        function: &Function<'a>,
        arrow: &str,
    ) -> Outcome {
        let source = self.source;
        if !method.decorators.is_empty() {
            return Err("Decorated methods stay methods");
        }
        let label = |other: &MethodDefinition| other.key.span().source_text(source);
        let overloaded = match self.ancestors.iter().rev().nth(1) {
            Some(AstKind::ClassBody(class)) => {
                class
                    .body
                    .iter()
                    .filter(|element| {
                        matches!(
                            element,
                            ClassElement::MethodDefinition(other)
                                if other.r#static == method.r#static
                                    && label(other) == label(method)
                        )
                    })
                    .count()
                    > 1
            }
            _ => false,
        };
        if overloaded {
            return Err("Overloaded methods cannot become arrow functions");
        }
        let name = key(source, method.span, &method.key, method.computed);
        Ok(Edit {
            range: layout::with_terminator(source, method.span),
            text: format!(
                "{}{} = {arrow}{}",
                without(&source[method.span.start as usize..name.start], "async"),
                source[name.start..function.span.start as usize].trim_end(),
                self.layout.terminator(),
            ),
        })
    }

    fn regular(&self, arrow: &ArrowFunctionExpression<'a>) -> Outcome {
        let source = self.source;
        let parent = self.ancestors.last().copied();
        let field = match parent {
            Some(AstKind::PropertyDefinition(property))
                if property.value.as_ref().map(GetSpan::span) == Some(arrow.span) =>
            {
                Some(property)
            }
            _ => None,
        };
        if field.is_none() {
            let mut captures = Captures::default();
            captures.visit_arrow_function_expression(arrow);
            if let Some(capture) = captures.found {
                return Err(capture.inherited());
            }
        }
        let signature = self.signature(
            arrow.type_parameters.as_deref(),
            &arrow.params,
            arrow.return_type.as_deref(),
            false,
        );
        let body = match &arrow.body {
            ArrowFunctionBody::FunctionBody(body) => body.span.source_text(source).to_string(),
            expression => self.block(arrow, expression.span()),
        };
        let function = |head: &str| format!("{}{head}{signature} {body}", modifier(arrow.r#async));
        if let Some(property) = field {
            return method(source, property, function);
        }
        let in_place = |text: String| Edit {
            range: range(arrow.span),
            text,
        };
        Ok(match parent {
            Some(AstKind::ObjectProperty(property)) if property.value.span() == arrow.span => {
                let name = key(source, property.span, &property.key, property.computed);
                Edit {
                    range: range(property.span),
                    text: function(&source[name]),
                }
            }
            Some(AstKind::VariableDeclarator(declarator)) => match self.constant() {
                Some(declaration) => Edit {
                    range: layout::with_terminator(source, declaration),
                    text: function(&format!(
                        "function {}",
                        declarator.id.span().source_text(source)
                    )),
                },
                None => in_place(function("function ")),
            },
            Some(AstKind::ExpressionStatement(statement))
                if statement.span.start == arrow.span.start =>
            {
                in_place(format!("({})", function("function ")))
            }
            Some(AstKind::ExportDefaultDeclaration(_)) => Edit {
                range: layout::with_terminator(source, arrow.span),
                text: function("function "),
            },
            _ => in_place(function("function ")),
        })
    }

    fn constant(&self) -> Option<Span> {
        let [
            ..,
            outer,
            AstKind::VariableDeclaration(declaration),
            AstKind::VariableDeclarator(declarator),
        ] = self.ancestors
        else {
            return None;
        };
        let plain = (statements(*outer).is_some()
            || matches!(outer, AstKind::ExportDeclaration(_)))
            && declaration.kind.is_const()
            && declaration.declarations.len() == 1
            && declarator.type_annotation.is_none()
            && matches!(declarator.id, BindingPattern::BindingIdentifier(_));
        plain.then_some(declaration.span)
    }

    fn signature(
        &self,
        generics: Option<&TSTypeParameterDeclaration>,
        parameters: &FormalParameters,
        returns: Option<&TSTypeAnnotation>,
        arrow: bool,
    ) -> String {
        let start = generics.map_or(parameters.span.start, |generics| generics.span.start) as usize;
        let end = returns.map_or(parameters.span.end, |returns| returns.span.end) as usize;
        let mut text = self.source[start..end].to_string();
        match generics.map(|generics| (generics, generics.params.as_slice())) {
            Some((generics, [parameter])) if parameter.constraint.is_none() => {
                let comma = if arrow && self.tsx { "," } else { "" };
                text.replace_range(
                    parameter.span.end as usize - start..generics.span.end as usize - 1 - start,
                    comma,
                );
            }
            None if !text.starts_with('(') => text = format!("({text})"),
            _ => {}
        }
        text
    }

    fn concise(&self, body: &FunctionBody<'a>, indent: &str) -> Option<String> {
        let source = self.source;
        let [Statement::ReturnStatement(statement)] = body.statements.as_slice() else {
            return None;
        };
        let argument = statement.argument.as_ref()?;
        if !body.directives.is_empty() {
            return None;
        }
        let after = statement.span.start as usize + "return".len();
        let written = &source[after..statement.span.end as usize];
        let written = written.strip_suffix(';').unwrap_or(written);
        let value = written.trim();
        let start = after + written.len() - written.trim_start().len();
        let kept = start..start + value.len();
        let stranded = self.program.comments.iter().any(|comment| {
            let comment = range(comment.span);
            body.span.start as usize <= comment.start
                && comment.end <= body.span.end as usize
                && !(kept.start <= comment.start && comment.end <= kept.end)
        });
        if stranded {
            return None;
        }
        let bare = start == argument.span().start as usize;
        let text = layout::reindent(value, &format!("{indent}{}", self.layout.unit), indent);
        Some(
            if bare
                && (text.starts_with('{') || matches!(argument, Expression::SequenceExpression(_)))
            {
                format!("({text})")
            } else {
                text
            },
        )
    }

    fn block(&self, arrow: &ArrowFunctionExpression<'a>, expression: Span) -> String {
        let source = self.source;
        let head = arrow
            .return_type
            .as_ref()
            .map_or(arrow.params.span.end, |returns| returns.span.end) as usize;
        let written = source[head..arrow.span.end as usize]
            .split_once("=>")
            .map_or(expression.source_text(source), |(_, written)| {
                written.trim()
            });
        let bare = expression.source_text(source);
        let unwrapped = written
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            .map(str::trim);
        let value = if unwrapped == Some(bare) && !bare.contains('\n') {
            bare
        } else {
            written
        };
        let indent = layout::indentation(source, arrow.span.start as usize);
        let inner = format!("{indent}{}", self.layout.unit);
        let newline = self.layout.newline;
        format!(
            "{{{newline}{inner}return {}{}{newline}{indent}}}",
            layout::reindent(value, indent, &inner),
            self.layout.terminator(),
        )
    }
}

fn method(
    source: &str,
    property: &PropertyDefinition,
    function: impl Fn(&str) -> String,
) -> Outcome {
    if !property.decorators.is_empty() {
        return Err("Decorated properties stay properties");
    }
    if property.type_annotation.is_some() {
        return Err("The property's type annotation would be lost");
    }
    let name = key(source, property.span, &property.key, property.computed);
    let optional = if property.optional { "?" } else { "" };
    Ok(Edit {
        range: layout::with_terminator(source, property.span),
        text: format!(
            "{}{}",
            without(
                &source[property.span.start as usize..name.start],
                "readonly"
            ),
            function(&format!("{}{optional}", &source[name.clone()])),
        ),
    })
}

fn range(span: Span) -> Range<usize> {
    span.start as usize..span.end as usize
}

fn modifier(r#async: bool) -> &'static str {
    if r#async { "async " } else { "" }
}

fn asserts(annotation: &TSTypeAnnotation) -> bool {
    matches!(&annotation.type_annotation, TSType::TSTypePredicate(predicate) if predicate.asserts)
}

fn key(source: &str, owner: Span, key: &PropertyKey, computed: bool) -> Range<usize> {
    let Range { start, end } = range(key.span());
    if !computed {
        return start..end;
    }
    let owner = range(owner);
    let open = source[owner.start..start]
        .rfind('[')
        .map_or(start, |index| owner.start + index);
    let close = source[end..owner.end]
        .find(']')
        .map_or(end, |index| end + index + 1);
    open..close
}

fn without(text: &str, word: &str) -> String {
    match text.find(word) {
        Some(index) => format!(
            "{}{}",
            &text[..index],
            text[index + word.len()..].trim_start()
        ),
        None => text.to_string(),
    }
}

fn declares(statement: &Statement, name: &str) -> bool {
    let declaration = match statement {
        Statement::ExportDeclaration(export) => Some(&export.declaration),
        other => other.as_declaration(),
    };
    matches!(
        declaration,
        Some(Declaration::FunctionDeclaration(function))
            if function.id.as_ref().is_some_and(|id| id.name.as_str() == name)
    )
}

fn operand(parent: Option<AstKind>, span: Span) -> bool {
    match parent {
        Some(AstKind::CallExpression(call)) => call.callee.span() == span,
        Some(AstKind::ConditionalExpression(conditional)) => conditional.test.span() == span,
        Some(AstKind::ComputedMemberExpression(member)) => member.object.span() == span,
        Some(
            AstKind::StaticMemberExpression(_)
            | AstKind::PrivateFieldExpression(_)
            | AstKind::TaggedTemplateExpression(_)
            | AstKind::BinaryExpression(_)
            | AstKind::LogicalExpression(_)
            | AstKind::PrivateInExpression(_)
            | AstKind::UnaryExpression(_)
            | AstKind::AwaitExpression(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSInstantiationExpression(_)
            | AstKind::Class(_),
        ) => true,
        _ => false,
    }
}

fn parenthesized(source: &str, span: Span) -> bool {
    source[..span.start as usize].trim_end().ends_with('(')
        && source[span.end as usize..].trim_start().starts_with(')')
}

#[derive(Clone, Copy)]
enum Capture {
    This,
    Arguments,
    Super,
    NewTarget,
}

impl Capture {
    fn own(self) -> &'static str {
        match self {
            Self::This => "The function uses its own this",
            Self::Arguments => "The function uses its own arguments",
            Self::Super => "The function uses super",
            Self::NewTarget => "The function uses new.target",
        }
    }

    fn inherited(self) -> &'static str {
        match self {
            Self::This => "The arrow function uses the enclosing this",
            Self::Arguments => "The arrow function uses the enclosing arguments",
            Self::Super => "The arrow function uses the enclosing super",
            Self::NewTarget => "The arrow function uses the enclosing new.target",
        }
    }
}

#[derive(Default)]
struct Captures {
    member: bool,
    rebound: usize,
    found: Option<Capture>,
}

impl<'a> Visit<'a> for Captures {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if matches!(kind, AstKind::Function(_) | AstKind::Class(_)) {
            self.rebound += 1;
        }
        if self.rebound > 0 || self.found.is_some() {
            return;
        }
        self.found = match kind {
            AstKind::ThisExpression(_) if !self.member => Some(Capture::This),
            AstKind::Super(_) if !self.member => Some(Capture::Super),
            AstKind::NewTarget(_) => Some(Capture::NewTarget),
            AstKind::IdentifierReference(identifier) if identifier.name == "arguments" => {
                Some(Capture::Arguments)
            }
            _ => None,
        };
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(kind, AstKind::Function(_) | AstKind::Class(_)) {
            self.rebound -= 1;
        }
    }
}

struct Mentions<'n> {
    name: &'n str,
    immediate: bool,
    deferred: usize,
    found: bool,
}

impl<'n> Mentions<'n> {
    fn new(name: &'n str, immediate: bool) -> Self {
        Self {
            name,
            immediate,
            deferred: 0,
            found: false,
        }
    }
}

impl<'a> Visit<'a> for Mentions<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => self.deferred += 1,
            AstKind::IdentifierReference(identifier)
                if identifier.name == self.name && !(self.immediate && self.deferred > 0) =>
            {
                self.found = true;
            }
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(
            kind,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
        ) {
            self.deferred -= 1;
        }
    }
}
