#![forbid(unsafe_code)]

pub mod edit;
mod parse;
mod quote;

use std::fmt;
use std::ops::Range;

pub use parse::parse;
pub use quote::{item, key, value};

pub type Span = Range<usize>;

pub const COMMENT_OPEN: &str = "#-";
pub const COMMENT_CLOSE: &str = "-#";
pub const QUOTES: [char; 3] = ['"', '\'', '`'];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    pub span: Span,
    pub quoted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub name: Text,
    pub line: usize,
    pub span: Span,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Item,
    Setting { equals: usize, value: Text },
    Block(Block),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub open: usize,
    pub close: Option<usize>,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub span: Span,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub span: Span,
    pub line: usize,
    pub kind: ErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    UnexpectedClose,
    Unclosed(String),
    Outside,
    Unnamed,
    MissingKey,
    AssignedBlock(String),
    UnterminatedQuote,
    AfterQuote,
    UnterminatedComment,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    pub nodes: Vec<Node>,
    pub comments: Vec<Comment>,
    pub errors: Vec<Error>,
}

impl Document {
    pub fn strict(self) -> Result<Vec<Node>, Error> {
        match self.errors.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(self.nodes),
        }
    }
}

impl Node {
    pub fn block(&self) -> Option<&Block> {
        match &self.kind {
            Kind::Block(block) => Some(block),
            _ => None,
        }
    }

    pub fn value(&self) -> Option<&Text> {
        match &self.kind {
            Kind::Setting { value, .. } => Some(value),
            _ => None,
        }
    }

    pub fn split(&self) -> (&str, &str) {
        (
            &self.name.text,
            self.value().map_or("", |value| value.text.as_str()),
        )
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedClose => formatter.write_str("unexpected }"),
            Self::Unclosed(name) if name.is_empty() => {
                formatter.write_str("missing } for the unnamed block")
            }
            Self::Unclosed(name) => write!(formatter, "missing }} for {name}"),
            Self::Outside => formatter.write_str("entry outside a block"),
            Self::Unnamed => formatter.write_str("block name missing"),
            Self::MissingKey => formatter.write_str("expected a key before ="),
            Self::AssignedBlock(name) => {
                write!(formatter, "a block takes no =, write {name} {{")
            }
            Self::UnterminatedQuote => formatter.write_str("unterminated quoted value"),
            Self::AfterQuote => formatter.write_str("unexpected text after quoted value"),
            Self::UnterminatedComment => {
                write!(formatter, "unterminated comment, expected {COMMENT_CLOSE}")
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "line {}: {}", self.line, self.kind)
    }
}

impl std::error::Error for Error {}

pub fn is_pattern_block(name: &str) -> bool {
    matches!(
        name.replace('-', "_").as_str(),
        "include" | "exclude" | "included_files" | "excluded_files" | "whitelist" | "blacklist"
    )
}
