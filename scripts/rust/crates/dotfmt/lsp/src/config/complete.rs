use std::collections::BTreeSet;

use dotfile_lang::QUOTES;
use dotfmt_core::config::is_list;
use dotfmt_core::language::Language;
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation, InsertTextFormat,
    MarkupContent, MarkupKind, TextEdit,
};

use crate::documents::Document;

use super::schema::{Spec, Type, schema};
use super::syntax::{Block, Files, Kind, Span, Tree, normalize};

const LANGUAGE_LISTS: [&str; 2] = ["included_languages", "excluded_languages"];

pub struct Request<'a> {
    pub document: &'a Document,
    pub tree: &'a Tree,
    pub offset: usize,
    pub trigger: Option<char>,
    pub snippets: bool,
}

pub fn complete(request: &Request<'_>) -> Vec<CompletionItem> {
    let text = request.document.text();
    let offset = request.offset;
    if request.tree.in_comment(offset) {
        return Vec::new();
    }
    let block = request.tree.innermost(offset);
    if let Some(block) = block
        && matches!(block.kind, Kind::Files(_) | Kind::List)
    {
        return if LANGUAGE_LISTS.contains(&block.name.as_str()) && request.trigger.is_none() {
            languages(request, block)
        } else {
            Vec::new()
        };
    }
    let line_start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    let line_end = text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index);
    let start = block
        .map(|block| block.open + 1)
        .filter(|open| *open > line_start && *open <= offset)
        .unwrap_or(line_start);
    let line = Line {
        before: &text[start..offset],
        after: &text[offset..line_end],
    };
    match line.before.find('=') {
        Some(equals) => block.map_or_else(Vec::new, |block| values(request, block, &line, equals)),
        None if request.trigger.is_some() => Vec::new(),
        None => names(request, block, &line),
    }
}

struct Line<'a> {
    before: &'a str,
    after: &'a str,
}

fn names(request: &Request<'_>, block: Option<&Block>, line: &Line<'_>) -> Vec<CompletionItem> {
    let prefix = line.before.trim_start();
    if prefix.contains(|ch: char| ch.is_whitespace() || matches!(ch, '{' | '}' | '#')) {
        return Vec::new();
    }
    let begin = request.offset - prefix.len();
    let tail = line
        .after
        .find(|ch: char| ch.is_whitespace() || matches!(ch, '=' | '{' | '}' | '#'))
        .unwrap_or(line.after.len());
    let span = begin..request.offset + tail;
    let rest = line.after[tail..].trim_start();
    let bare = rest.starts_with(['=', '{']);
    let mut items = Vec::new();
    match block {
        None => {
            let tree = request.tree;
            let declared: BTreeSet<Language> = tree
                .blocks
                .iter()
                .filter(|block| block.name_span.start != begin)
                .filter_map(|block| match block.kind {
                    Kind::Language(language) => Some(language),
                    _ => None,
                })
                .collect();
            let global = tree.blocks.iter().find(|block| block.kind == Kind::Global);
            if global.is_none() && !bare {
                items.push(block_item(
                    request,
                    &span,
                    "global",
                    "",
                    "global block",
                    false,
                ));
            }
            for language in Language::ALL {
                if !declared.contains(&language) {
                    let detail = extensions(language);
                    items.push(block_item(
                        request,
                        &span,
                        language.name(),
                        language.name(),
                        &detail,
                        bare,
                    ));
                }
            }
            for files in [Files::Included, Files::Excluded] {
                let present = tree
                    .blocks
                    .iter()
                    .chain(global.into_iter().flat_map(Block::blocks))
                    .any(|block| {
                        block.kind == Kind::Files(files) && block.name_span.start != begin
                    });
                if !present {
                    items.push(files_item(request, &span, files, false, bare));
                }
            }
        }
        Some(block) => {
            let language = match block.kind {
                Kind::Global => None,
                Kind::Language(language) => Some(language),
                _ => return Vec::new(),
            };
            let present: BTreeSet<&str> = block
                .settings()
                .filter(|setting| setting.key_span.start != begin)
                .map(|setting| setting.key.as_str())
                .chain(
                    block
                        .blocks()
                        .filter(|nested| nested.name_span.start != begin)
                        .map(|nested| nested.name.as_str()),
                )
                .collect();
            let specs: Vec<(&str, &Spec)> = match language {
                None => schema()
                    .global()
                    .iter()
                    .map(|(key, spec)| (key.as_str(), spec))
                    .collect(),
                Some(language) => schema().language(language).collect(),
            };
            for (key, spec) in specs {
                if !present.contains(key) {
                    items.push(setting_item(request, &span, key, spec, bare));
                }
            }
            for files in [Files::Included, Files::Excluded] {
                let present = block.blocks().any(|nested| {
                    nested.kind == Kind::Files(files) && nested.name_span.start != begin
                });
                if !present {
                    items.push(files_item(request, &span, files, language.is_some(), bare));
                }
            }
        }
    }
    for (index, item) in items.iter_mut().enumerate() {
        item.sort_text = Some(format!("{index:03}"));
    }
    items
}

fn values(
    request: &Request<'_>,
    block: &Block,
    line: &Line<'_>,
    equals: usize,
) -> Vec<CompletionItem> {
    let language = match block.kind {
        Kind::Global => None,
        Kind::Language(language) => Some(language),
        _ => return Vec::new(),
    };
    let key = normalize(&line.before[..equals]);
    let typed = &line.before[equals + 1..];
    if typed.trim_start().starts_with(QUOTES) {
        return Vec::new();
    }
    let Some(spec) = schema().setting(language, &key) else {
        return Vec::new();
    };
    let stop = line.after.find(['#', '}']).unwrap_or(line.after.len());
    let begin = request.offset - typed.trim_start().len();
    let end = request.offset + line.after[..stop].trim_end().len();
    if is_list(&key) && spec.kind == Type::Array
        || request.trigger == Some(' ') && !typed.trim().is_empty()
    {
        return Vec::new();
    }
    let default = spec.default();
    let mut values = spec.values();
    if values.is_empty() {
        values.extend(default.clone());
    }
    let kind = if spec.kind == Type::String && !spec.values().is_empty() {
        CompletionItemKind::ENUM_MEMBER
    } else {
        CompletionItemKind::VALUE
    };
    values
        .iter()
        .enumerate()
        .map(|(index, value)| CompletionItem {
            label: value.clone(),
            kind: Some(kind),
            detail: (default.as_ref() == Some(value)).then(|| "default".to_owned()),
            sort_text: Some(format!("{index:03}")),
            text_edit: Some(edit(request, &(begin..end), dotfile_lang::value(value))),
            ..CompletionItem::default()
        })
        .collect()
}

fn languages(request: &Request<'_>, block: &Block) -> Vec<CompletionItem> {
    let text = request.document.text();
    let offset = request.offset;
    let separator = |ch: char| ch.is_whitespace() || matches!(ch, '{' | '}' | '#');
    let begin = text[block.open + 1..offset]
        .rfind(separator)
        .map_or(block.open + 1, |index| block.open + 2 + index);
    let end = text[offset..]
        .find(separator)
        .map_or(text.len(), |index| offset + index);
    let line = text[..begin].rfind('\n').map_or(0, |index| index + 1);
    if !text[line.max(block.open + 1)..begin].trim().is_empty() {
        return Vec::new();
    }
    let listed: BTreeSet<Language> = block
        .items()
        .filter(|item| item.span.start != begin)
        .filter_map(|item| Language::parse(&item.text).ok())
        .collect();
    Language::ALL
        .into_iter()
        .filter(|language| !listed.contains(language))
        .enumerate()
        .map(|(index, language)| CompletionItem {
            label: language.name().to_owned(),
            kind: Some(CompletionItemKind::ENUM_MEMBER),
            detail: Some(extensions(language)),
            sort_text: Some(format!("{index:03}")),
            text_edit: Some(edit(request, &(begin..end), language.name().to_owned())),
            ..CompletionItem::default()
        })
        .collect()
}

fn setting_item(
    request: &Request<'_>,
    span: &Span,
    key: &str,
    spec: &Spec,
    bare: bool,
) -> CompletionItem {
    let default = spec.default();
    if spec.kind == Type::Array {
        let mut item = block_item(request, span, key, key, &spec.summary(), bare);
        item.kind = Some(CompletionItemKind::PROPERTY);
        item.documentation = Some(markdown(&spec.description));
        return item;
    }
    let mut values = spec.values();
    if spec.kind == Type::Boolean && default.as_deref() == Some("true") {
        values.reverse();
    }
    let (text, format) = if bare {
        (key.to_owned(), InsertTextFormat::PLAIN_TEXT)
    } else if !request.snippets {
        (format!("{key} = "), InsertTextFormat::PLAIN_TEXT)
    } else if values.len() > 1 {
        let choices: Vec<String> = values.iter().map(|value| escape(value, ",|")).collect();
        (
            format!("{key} = ${{1|{}|}}", choices.join(",")),
            InsertTextFormat::SNIPPET,
        )
    } else if let Some(default) = &default {
        (
            format!(
                "{key} = ${{1:{}}}",
                escape(&dotfile_lang::value(default), "}")
            ),
            InsertTextFormat::SNIPPET,
        )
    } else {
        (format!("{key} = $1"), InsertTextFormat::SNIPPET)
    };
    let detail = match &default {
        Some(default) => format!("{}, default {default}", spec.summary()),
        None => spec.summary(),
    };
    CompletionItem {
        label: key.to_owned(),
        kind: Some(CompletionItemKind::PROPERTY),
        detail: Some(detail),
        documentation: Some(markdown(&spec.description)),
        insert_text_format: Some(format),
        text_edit: Some(edit(request, span, text)),
        ..CompletionItem::default()
    }
}

fn files_item(
    request: &Request<'_>,
    span: &Span,
    files: Files,
    language: bool,
    bare: bool,
) -> CompletionItem {
    let mut item = block_item(
        request,
        span,
        files.name(),
        files.name(),
        "file patterns",
        bare,
    );
    item.documentation = schema()
        .files(files, language)
        .map(|spec| markdown(&spec.description));
    item
}

fn block_item(
    request: &Request<'_>,
    span: &Span,
    label: &str,
    name: &str,
    detail: &str,
    bare: bool,
) -> CompletionItem {
    let head = if name.is_empty() {
        String::new()
    } else {
        format!("{name} ")
    };
    let (text, format) = if bare {
        (name.to_owned(), InsertTextFormat::PLAIN_TEXT)
    } else if request.snippets {
        (format!("{head}{{\n\t$0\n}}"), InsertTextFormat::SNIPPET)
    } else {
        (format!("{head}{{\n}}"), InsertTextFormat::PLAIN_TEXT)
    };
    CompletionItem {
        label: label.to_owned(),
        kind: Some(CompletionItemKind::MODULE),
        detail: Some(detail.to_owned()),
        insert_text_format: Some(format),
        text_edit: Some(edit(request, span, text)),
        ..CompletionItem::default()
    }
}

fn edit(request: &Request<'_>, span: &Span, text: String) -> CompletionTextEdit {
    CompletionTextEdit::Edit(TextEdit {
        range: request.document.lsp_range(span),
        new_text: text,
    })
}

fn markdown(text: &str) -> Documentation {
    Documentation::MarkupContent(MarkupContent {
        kind: MarkupKind::Markdown,
        value: text.to_owned(),
    })
}

pub fn extensions(language: Language) -> String {
    language
        .extensions()
        .iter()
        .take(6)
        .map(|extension| format!(".{extension}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn escape(text: &str, special: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\\' || ch == '$' || special.contains(ch) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}
