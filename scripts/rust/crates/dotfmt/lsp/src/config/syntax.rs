use std::ops::Range;

use dotfile_lang::{COMMENT_CLOSE, COMMENT_OPEN, Kind as Shape, Node, Text};
use dotfmt_core::config::is_list;
use dotfmt_core::language::Language;

pub type Span = Range<usize>;

pub const INCLUDED_FILES: &str = "included_files";
pub const EXCLUDED_FILES: &str = "excluded_files";

#[derive(Debug, Default)]
pub struct Tree {
    pub blocks: Vec<Block>,
    pub errors: Vec<Error>,
    pub comments: Vec<Comment>,
}

#[derive(Debug)]
pub struct Error {
    pub span: Span,
    pub message: String,
}

#[derive(Debug)]
pub struct Comment {
    pub span: Span,
    closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    Included,
    Excluded,
}

impl Files {
    pub fn name(self) -> &'static str {
        match self {
            Self::Included => INCLUDED_FILES,
            Self::Excluded => EXCLUDED_FILES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Global,
    Language(Language),
    Files(Files),
    List,
    Unknown,
}

#[derive(Debug)]
pub struct Block {
    pub name: String,
    pub name_span: Span,
    pub kind: Kind,
    pub open: usize,
    pub close: Option<usize>,
    pub span: Span,
    pub entries: Vec<Entry>,
}

#[derive(Debug)]
pub enum Entry {
    Setting(Setting),
    Block(Block),
    Item(Text),
}

#[derive(Clone, Debug)]
pub struct Setting {
    pub key: String,
    pub key_span: Span,
    pub value: Option<Text>,
    pub span: Span,
}

impl Block {
    pub fn settings(&self) -> impl Iterator<Item = &Setting> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Setting(setting) => Some(setting),
            _ => None,
        })
    }

    pub fn blocks(&self) -> impl Iterator<Item = &Block> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Block(block) => Some(block),
            _ => None,
        })
    }

    pub fn items(&self) -> impl Iterator<Item = &Text> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Item(item) => Some(item),
            _ => None,
        })
    }

    pub fn label(&self) -> Span {
        if self.name_span.is_empty() {
            self.open..self.open + 1
        } else {
            self.name_span.clone()
        }
    }

    pub fn contains(&self, offset: usize) -> bool {
        self.open < offset && self.close.is_none_or(|close| offset <= close)
    }

    pub fn innermost(&self, offset: usize) -> Option<&Block> {
        if !self.contains(offset) {
            return None;
        }
        self.blocks()
            .find_map(|block| block.innermost(offset))
            .or(Some(self))
    }
}

impl Tree {
    pub fn innermost(&self, offset: usize) -> Option<&Block> {
        self.blocks.iter().find_map(|block| block.innermost(offset))
    }

    pub fn in_comment(&self, offset: usize) -> bool {
        self.comments.iter().any(|comment| {
            comment.span.start < offset
                && (offset < comment.span.end || (offset == comment.span.end && !comment.closed))
        })
    }
}

pub fn normalize(name: &str) -> String {
    name.trim().replace('-', "_")
}

pub fn parse(source: &str) -> Tree {
    let document = dotfile_lang::parse(source);
    let mut tree = Tree {
        blocks: Vec::new(),
        errors: document
            .errors
            .into_iter()
            .map(|error| Error {
                span: error.span,
                message: error.kind.to_string(),
            })
            .collect(),
        comments: document
            .comments
            .into_iter()
            .map(|comment| {
                let text = &source[comment.span.clone()];
                Comment {
                    closed: text
                        .strip_prefix(COMMENT_OPEN)
                        .is_some_and(|body| body.ends_with(COMMENT_CLOSE)),
                    span: comment.span,
                }
            })
            .collect(),
    };
    for node in document.nodes {
        if let Entry::Block(block) = tree.entry(node, None) {
            tree.blocks.push(block);
        }
    }
    tree
}

impl Tree {
    fn error(&mut self, span: Span, message: &str) {
        self.errors.push(Error {
            span,
            message: message.to_owned(),
        });
    }

    fn entry(&mut self, node: Node, parent: Option<Kind>) -> Entry {
        let list = matches!(parent, Some(Kind::Files(_) | Kind::List));
        match node.kind {
            Shape::Item => {
                if !list {
                    self.error(
                        node.name.span.clone(),
                        "expected a setting in the form key = value",
                    );
                }
                Entry::Item(node.name)
            }
            Shape::Setting { equals, value } => {
                if list {
                    self.error(node.span.clone(), "expected one item per line");
                } else if node.name.text.chars().any(char::is_whitespace) {
                    self.error(
                        node.name.span.clone(),
                        "expected a setting in the form key = value",
                    );
                }
                let missing = value.text.is_empty() && !value.quoted;
                if missing {
                    self.error(equals..equals + 1, "missing setting value");
                }
                Entry::Setting(Setting {
                    key: normalize(&node.name.text),
                    key_span: node.name.span,
                    value: (!missing).then_some(value),
                    span: node.span,
                })
            }
            Shape::Block(inner) => {
                let name = normalize(&node.name.text);
                let kind = match name.as_str() {
                    "" if parent.is_none() => Kind::Global,
                    INCLUDED_FILES | "include" => Kind::Files(Files::Included),
                    EXCLUDED_FILES | "exclude" => Kind::Files(Files::Excluded),
                    name if parent.is_some() && is_list(name) => Kind::List,
                    name => Language::parse(name).map_or(Kind::Unknown, Kind::Language),
                };
                Entry::Block(Block {
                    name,
                    name_span: node.name.span,
                    kind,
                    open: inner.open,
                    close: inner.close,
                    span: node.span,
                    entries: inner
                        .nodes
                        .into_iter()
                        .map(|child| self.entry(child, Some(kind)))
                        .collect(),
                })
            }
        }
    }
}
