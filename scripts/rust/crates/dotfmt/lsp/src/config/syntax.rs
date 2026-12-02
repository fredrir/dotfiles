use std::ops::Range;

use dotfmt_core::language::Language;
use dotfmt_core::syntax::{QuoteMode, scan};

pub type Span = Range<usize>;

pub const INCLUDED_FILES: &str = "included_files";
pub const EXCLUDED_FILES: &str = "excluded_files";

#[derive(Debug, Default)]
pub struct Tree {
    pub blocks: Vec<Block>,
    pub errors: Vec<Error>,
    pub comments: Vec<Span>,
}

#[derive(Debug)]
pub struct Error {
    pub span: Span,
    pub message: &'static str,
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
    Pattern(Span),
}

#[derive(Clone, Debug)]
pub struct Setting {
    pub key: String,
    pub key_span: Span,
    pub value: Option<Value>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Value {
    pub text: String,
    pub span: Span,
    pub quoted: bool,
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
        self.comments
            .iter()
            .any(|comment| comment.start < offset && offset <= comment.end)
    }
}

pub fn normalize(name: &str) -> String {
    name.trim().replace('-', "_")
}

pub fn parse(source: &str) -> Tree {
    let mut parser = Parser {
        source,
        offset: if source.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        },
        tree: Tree::default(),
    };
    while parser.skip() {
        let start = parser.offset;
        parser.take_while(|ch| !matches!(ch, '{' | '}' | '\n' | '=' | '#'));
        if parser.peek() == Some('{') {
            let block = parser.block(start, false);
            parser.tree.blocks.push(block);
            continue;
        }
        if matches!(parser.peek(), Some('}')) && parser.offset == start {
            parser.bump();
        } else if parser.peek() == Some('=') {
            parser.take_while(|ch| ch != '\n');
        }
        let end = start + parser.source[start..parser.offset].trim_end().len();
        parser.error(start..end, "expected a block followed by '{'");
    }
    parser.tree
}

struct Parser<'a> {
    source: &'a str,
    offset: usize,
    tree: Tree,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.source[self.offset..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.offset += ch.len_utf8();
        Some(ch)
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&keep) {
            self.bump();
        }
    }

    fn error(&mut self, span: Span, message: &'static str) {
        self.tree.errors.push(Error { span, message });
    }

    fn skip(&mut self) -> bool {
        loop {
            self.take_while(char::is_whitespace);
            if self.peek() != Some('#') {
                return self.peek().is_some();
            }
            let start = self.offset;
            self.take_while(|ch| ch != '\n');
            let end = start + self.source[start..self.offset].trim_end().len();
            self.tree.comments.push(start..end);
        }
    }

    fn block(&mut self, start: usize, nested: bool) -> Block {
        let raw = &self.source[start..self.offset];
        let trimmed = raw.trim();
        let open = self.offset;
        let name_start = start + (raw.len() - raw.trim_start().len());
        let name_span = if trimmed.is_empty() {
            open..open
        } else {
            name_start..name_start + trimmed.len()
        };
        let name = normalize(trimmed);
        let kind = match name.as_str() {
            "" if !nested => Kind::Global,
            INCLUDED_FILES | "include" => Kind::Files(Files::Included),
            EXCLUDED_FILES | "exclude" => Kind::Files(Files::Excluded),
            name => Language::parse(name).map_or(Kind::Unknown, Kind::Language),
        };
        self.bump();
        let (entries, close) = if matches!(kind, Kind::Files(_)) {
            self.patterns()
        } else {
            self.settings()
        };
        if close.is_none() {
            let span = if name_span.is_empty() {
                open..open + 1
            } else {
                name_span.clone()
            };
            self.error(
                span,
                if matches!(kind, Kind::Files(_)) {
                    "unterminated file-pattern block"
                } else {
                    "unterminated configuration block"
                },
            );
        }
        Block {
            name,
            span: name_span.start..self.offset,
            name_span,
            kind,
            open,
            close,
            entries,
        }
    }

    fn settings(&mut self) -> (Vec<Entry>, Option<usize>) {
        let mut entries = Vec::new();
        loop {
            if !self.skip() {
                return (entries, None);
            }
            if self.peek() == Some('}') {
                let close = self.offset;
                self.bump();
                return (entries, Some(close));
            }
            let start = self.offset;
            self.take_while(|ch| !matches!(ch, '=' | '{' | '}' | '\n' | '#'));
            let trimmed = self.source[start..self.offset].trim();
            let key_span = start..start + trimmed.len();
            let valid = !trimmed.is_empty() && !trimmed.chars().any(char::is_whitespace);
            match self.peek() {
                Some('{') => entries.push(Entry::Block(self.block(start, true))),
                Some('=') => {
                    let equals = self.offset;
                    let key = normalize(trimmed);
                    self.bump();
                    let value = match self.value() {
                        Ok(value) => Some(value),
                        Err((span, message)) => {
                            if valid {
                                let span = if span.is_empty() {
                                    equals..equals + 1
                                } else {
                                    span
                                };
                                self.error(span, message);
                            }
                            None
                        }
                    };
                    if !valid {
                        let span = if key_span.is_empty() {
                            equals..equals + 1
                        } else {
                            key_span
                        };
                        self.error(span, "expected a setting in the form key = value");
                        continue;
                    }
                    let end = value.as_ref().map_or(equals + 1, |value| value.span.end);
                    entries.push(Entry::Setting(Setting {
                        key,
                        key_span,
                        value,
                        span: start..end,
                    }));
                }
                _ => self.error(key_span, "expected a setting in the form key = value"),
            }
        }
    }

    fn value(&mut self) -> Result<Value, (Span, &'static str)> {
        self.take_while(|ch| ch == ' ' || ch == '\t');
        let start = self.offset;
        if let Some(quote @ ('"' | '\'')) = self.peek() {
            self.bump();
            let mut text = String::new();
            loop {
                match self.bump() {
                    Some(ch) if ch == quote => break,
                    Some('\\') => match self.bump() {
                        Some(ch) if ch == quote || ch == '\\' => text.push(ch),
                        Some(ch) => {
                            text.push('\\');
                            text.push(ch);
                        }
                        None => return Err((start..self.offset, "unterminated quoted value")),
                    },
                    Some('\n') => {
                        self.offset -= 1;
                        return Err((start..self.offset, "unterminated quoted value"));
                    }
                    None => return Err((start..self.offset, "unterminated quoted value")),
                    Some(ch) => text.push(ch),
                }
            }
            let end = self.offset;
            self.take_while(|ch| ch == ' ' || ch == '\t' || ch == '\r');
            if self
                .peek()
                .is_some_and(|ch| !matches!(ch, '\n' | '#' | '}'))
            {
                let trailing = self.offset;
                self.take_while(|ch| !matches!(ch, '\n' | '#' | '}'));
                let stop = trailing + self.source[trailing..self.offset].trim_end().len();
                return Err((trailing..stop, "unexpected text after quoted value"));
            }
            return Ok(Value {
                text,
                span: start..end,
                quoted: true,
            });
        }
        self.take_while(|ch| !matches!(ch, '\n' | '}' | '#'));
        let raw = &self.source[start..self.offset];
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err((start..start, "missing setting value"));
        }
        let begin = start + (raw.len() - raw.trim_start().len());
        Ok(Value {
            text: trimmed.to_owned(),
            span: begin..begin + trimmed.len(),
            quoted: false,
        })
    }

    fn patterns(&mut self) -> (Vec<Entry>, Option<usize>) {
        let mut entries = Vec::new();
        loop {
            if !self.skip() {
                return (entries, None);
            }
            if self.peek() == Some('}') {
                let close = self.offset;
                self.bump();
                return (entries, Some(close));
            }
            let start = self.offset;
            let mut end = start;
            let mut separator = false;
            let mut previous_space = true;
            let mut braces = 0usize;
            for token in scan(&self.source[start..], QuoteMode::Start) {
                let ch = token.character;
                if ch == '\n' {
                    break;
                }
                if ch == '}' && token.is_structural() {
                    if braces > 0 {
                        braces -= 1;
                    } else if separator || !previous_space {
                        break;
                    }
                } else if ch == '{' && token.is_structural() {
                    braces += 1;
                }
                separator = ch.is_whitespace() && token.is_structural();
                previous_space = ch.is_whitespace();
                end = start + token.span.end;
            }
            self.offset = end;
            let length = self.source[start..end].trim_end().len();
            entries.push(Entry::Pattern(start..start + length));
        }
    }
}
