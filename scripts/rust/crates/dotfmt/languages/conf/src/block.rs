use std::borrow::Cow;

use dotfile_lang::{Document, Kind, Node, Span, Text};
use unicode_width::UnicodeWidthStr;

use crate::config::Config;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Comment,
    Open,
    Close,
    Entry,
    Bare,
}

struct Line<'a> {
    class: Class,
    block: &'a str,
    depth: usize,
    key: Cow<'a, str>,
    value: Cow<'a, str>,
    meaning: (&'a str, &'a str),
    comment: Option<String>,
    blanks: usize,
}

#[derive(Debug)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

fn parse(text: &str) -> Result<Document, Problem> {
    let document = dotfile_lang::parse(text);
    match document.errors.first() {
        Some(error) => Err(Problem {
            line: error.line,
            message: error.kind.to_string(),
        }),
        None => Ok(document),
    }
}

struct Reader<'a> {
    text: &'a str,
    comments: std::iter::Peekable<std::slice::Iter<'a, dotfile_lang::Comment>>,
    lines: Vec<Line<'a>>,
    end: usize,
}

fn read<'a>(text: &'a str, document: &'a Document) -> Vec<Line<'a>> {
    let mut reader = Reader {
        text,
        comments: document.comments.iter().peekable(),
        lines: Vec::new(),
        end: 0,
    };
    reader.nodes(&document.nodes, "", 0);
    reader.comments_before(text.len(), "", 0);
    reader.lines
}

impl<'a> Reader<'a> {
    fn nodes(&mut self, nodes: &'a [Node], block: &'a str, depth: usize) {
        for node in nodes {
            self.comments_before(node.span.start, block, depth);
            let name = node.name.text.as_str();
            let key = |write: fn(&str) -> String| written(self.text, &node.name, write);
            match &node.kind {
                Kind::Item => {
                    let key = if dotfile_lang::is_pattern_block(block) && !node.name.quoted {
                        Cow::Borrowed(name)
                    } else {
                        key(dotfile_lang::item)
                    };
                    self.push(
                        Class::Bare,
                        block,
                        depth,
                        &node.span,
                        (key, "".into()),
                        (name, ""),
                    );
                }
                Kind::Setting { value, .. } => {
                    let texts = (
                        key(dotfile_lang::key),
                        if value.text.is_empty() && !value.quoted {
                            "".into()
                        } else {
                            written(self.text, value, dotfile_lang::value)
                        },
                    );
                    let meaning = (name, value.text.as_str());
                    self.push(Class::Entry, block, depth, &node.span, texts, meaning);
                }
                Kind::Block(inner) => {
                    let key = if name.is_empty() {
                        "".into()
                    } else {
                        key(dotfile_lang::key)
                    };
                    let head = node.span.start..inner.open + 1;
                    self.push(
                        Class::Open,
                        name,
                        depth,
                        &head,
                        (key, "".into()),
                        (name, ""),
                    );
                    self.nodes(&inner.nodes, name, depth + 1);
                    let close = inner.close.unwrap_or(node.span.end);
                    self.comments_before(close, name, depth + 1);
                    self.push(
                        Class::Close,
                        name,
                        depth,
                        &(close..node.span.end),
                        ("".into(), "".into()),
                        ("", ""),
                    );
                }
            }
        }
    }

    fn push(
        &mut self,
        class: Class,
        block: &'a str,
        depth: usize,
        span: &Span,
        (key, value): (Cow<'a, str>, Cow<'a, str>),
        meaning: (&'a str, &'a str),
    ) {
        let blanks = self.newlines(span.start).saturating_sub(1);
        self.lines.push(Line {
            class,
            block,
            depth,
            key,
            value,
            meaning,
            comment: None,
            blanks,
        });
        self.end = span.end;
    }

    fn comments_before(&mut self, offset: usize, block: &'a str, depth: usize) {
        while let Some(comment) = self.comments.next_if(|comment| comment.span.start < offset) {
            let source = &self.text[comment.span.clone()];
            let trails = self.newlines(comment.span.start) == 0;
            if trails
                && let Some(line) = self.lines.last_mut()
                && line.class != Class::Comment
                && line.comment.is_none()
            {
                line.comment = Some(tidied(source));
                self.end = comment.span.end;
                continue;
            }
            self.push(
                Class::Comment,
                block,
                depth,
                &comment.span,
                (tidied(source).into(), "".into()),
                ("", ""),
            );
        }
    }

    fn newlines(&self, offset: usize) -> usize {
        self.text[self.end..offset].matches('\n').count()
    }
}

fn written<'a>(source: &'a str, text: &'a Text, write: fn(&str) -> String) -> Cow<'a, str> {
    let plain = write(&text.text);
    if text.quoted && plain != text.text {
        Cow::Borrowed(&source[text.span.clone()])
    } else {
        Cow::Owned(plain)
    }
}

fn tidied(comment: &str) -> String {
    comment
        .split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

fn indented(comment: &str, indent: &str) -> String {
    match comment.rsplit_once('\n') {
        Some((body, last)) if last.trim_start() == dotfile_lang::COMMENT_CLOSE => {
            format!("{indent}{body}\n{indent}{}", dotfile_lang::COMMENT_CLOSE)
        }
        _ => format!("{indent}{comment}"),
    }
}

pub fn format(text: &str, config: &Config) -> Result<String, Problem> {
    let document = parse(text)?;
    let lines = read(text, &document);
    if lines.is_empty() {
        return Ok(text.to_string());
    }
    let arranged = arrange(&lines, config);
    let widths = columns(&arranged, config);
    let rendered: Vec<_> = arranged
        .iter()
        .zip(&widths)
        .map(|(item, width)| render(item, *width, config))
        .collect();
    let comments = comment_columns(&arranged, &rendered, config.align);
    let mut out = String::with_capacity(text.len());
    if text.starts_with('\u{feff}') {
        out.push('\u{feff}');
    }
    for ((item, text), column) in arranged.iter().zip(&rendered).zip(comments) {
        out.push_str(text);
        if let Some(comment) = inline_comment(item) {
            let gap = column.map_or(1, |column| {
                column.saturating_sub(display_width(text)).max(1)
            });
            out.extend(std::iter::repeat_n(' ', gap));
            out.push_str(comment);
        }
        out.push('\n');
    }
    if !config.final_newline {
        out.pop();
    }
    Ok(out)
}

pub fn signature(text: &str) -> Result<Vec<(Class, String, String, String)>, Problem> {
    let document = parse(text)?;
    let unindented = |comment: &str| {
        comment
            .rsplit_once('\n')
            .map_or(comment.to_string(), |(body, last)| {
                format!("{body}\n{}", last.trim_start())
            })
    };
    Ok(read(text, &document)
        .iter()
        .map(|line| {
            let (key, value) = match line.class {
                Class::Comment => (unindented(&line.key), String::new()),
                _ => (line.meaning.0.to_string(), line.meaning.1.to_string()),
            };
            let value = match &line.comment {
                Some(comment) if value.is_empty() => comment.clone(),
                Some(comment) => format!("{value} {comment}"),
                None => value,
            };
            (line.class, line.block.to_string(), key, value)
        })
        .collect())
}

enum Item<'a> {
    Blank,
    Text(&'a Line<'a>),
    Compact(&'a Line<'a>, &'a Line<'a>),
}

fn arrange<'a>(lines: &'a [Line<'a>], config: &Config) -> Vec<Item<'a>> {
    let mut out = Vec::new();
    for line in lines {
        if line.class != Class::Close && !out.is_empty() {
            for _ in 0..line.blanks.min(config.blank_lines) {
                out.push(Item::Blank);
            }
        }
        if line.class == Class::Close
            && let Some(Item::Text(opener)) = out.last()
            && opener.class == Class::Open
            && opener.depth == line.depth
            && opener.comment.is_none()
        {
            let opener = *opener;
            out.pop();
            out.push(Item::Compact(opener, line));
        } else {
            out.push(Item::Text(line));
        }
    }
    out
}

fn columns(arranged: &[Item], config: &Config) -> Vec<Option<usize>> {
    let mut widths = vec![None; arranged.len()];
    if !config.align {
        return widths;
    }
    let mut start = 0;
    while start < arranged.len() {
        if !groupable(&arranged[start]) {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < arranged.len() && groupable(&arranged[end]) {
            end += 1;
        }
        let width = arranged[start..end]
            .iter()
            .filter_map(|item| match item {
                Item::Text(line) if line.class == Class::Entry => {
                    Some(line.key.chars().count().min(config.align_max))
                }
                _ => None,
            })
            .max();
        widths[start..end].fill(width);
        start = end;
    }
    widths
}

fn groupable(item: &Item) -> bool {
    match item {
        Item::Blank | Item::Compact(..) => false,
        Item::Text(line) => {
            line.depth > 0 && matches!(line.class, Class::Entry | Class::Bare | Class::Comment)
        }
    }
}

fn render(item: &Item<'_>, width: Option<usize>, config: &Config) -> String {
    let line = match item {
        Item::Blank => return String::new(),
        Item::Text(line) | Item::Compact(line, _) => line,
    };
    let indent = " ".repeat(config.indent * line.depth);
    let head = |braces: &str| {
        if line.key.is_empty() {
            format!("{indent}{braces}")
        } else {
            format!("{indent}{} {braces}", line.key)
        }
    };
    if matches!(item, Item::Compact(..)) {
        return head("{}");
    }
    match line.class {
        Class::Open => head("{"),
        Class::Close => format!("{indent}}}"),
        Class::Entry => {
            let pad = match width {
                Some(width) => (width + 2).saturating_sub(line.key.chars().count()).max(1),
                None => 1,
            };
            let mut text = format!("{indent}{}{}=", line.key, " ".repeat(pad));
            if !line.value.is_empty() {
                text.push(' ');
                text.push_str(&line.value);
            }
            text
        }
        Class::Comment => indented(&line.key, &indent),
        Class::Bare => format!("{indent}{}", line.key),
    }
}

fn inline_comment<'a>(item: &Item<'a>) -> Option<&'a str> {
    match item {
        Item::Text(line) | Item::Compact(_, line) => line.comment.as_deref(),
        Item::Blank => None,
    }
}

fn comment_depth(item: &Item<'_>) -> Option<usize> {
    match item {
        Item::Text(line) if matches!(line.class, Class::Entry | Class::Bare | Class::Comment) => {
            Some(line.depth)
        }
        Item::Compact(opener, _) => Some(opener.depth),
        _ => None,
    }
}

fn comment_columns(arranged: &[Item<'_>], rendered: &[String], align: bool) -> Vec<Option<usize>> {
    let mut columns = vec![None; arranged.len()];
    if !align {
        return columns;
    }
    let mut start = 0;
    while start < arranged.len() {
        let Some(depth) = comment_depth(&arranged[start]) else {
            start += 1;
            continue;
        };
        let mut end = start + 1;
        while end < arranged.len() && comment_depth(&arranged[end]) == Some(depth) {
            end += 1;
        }
        let column = (start..end)
            .filter(|&index| inline_comment(&arranged[index]).is_some())
            .map(|index| display_width(&rendered[index]) + 1)
            .max();
        columns[start..end].fill(column);
        start = end;
    }
    columns
}

fn display_width(text: &str) -> usize {
    text.split('\t')
        .enumerate()
        .fold(0, |column, (index, part)| {
            let column = if index == 0 {
                column
            } else {
                column + 8 - column % 8
            };
            column + UnicodeWidthStr::width(part)
        })
}
