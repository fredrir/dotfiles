use crate::{
    Block, COMMENT_CLOSE, COMMENT_OPEN, Comment, Document, Error, ErrorKind, Kind, Node, QUOTES,
    Span, Text, is_pattern_block,
};

pub fn parse(source: &str) -> Document {
    let mut parser = Parser {
        source,
        offset: if source.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        },
        line: 1,
        document: Document::default(),
    };
    let nodes = parser.nodes(Scope::Top).0;
    parser.document.nodes = nodes;
    parser.document
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Top,
    Block,
    Patterns,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Head(Scope),
    Value,
}

struct Parser<'a> {
    source: &'a str,
    offset: usize,
    line: usize,
    document: Document,
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.source[self.offset..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.offset += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
        }
        Some(ch)
    }

    fn blanks(&mut self) {
        while self
            .peek()
            .is_some_and(|ch| ch != '\n' && ch.is_whitespace())
        {
            self.bump();
        }
    }

    fn error(&mut self, span: Span, line: usize, kind: ErrorKind) {
        self.document.errors.push(Error { span, line, kind });
    }

    fn skip(&mut self) -> bool {
        loop {
            while self.peek().is_some_and(char::is_whitespace) {
                self.bump();
            }
            if self.peek() != Some('#') {
                return self.peek().is_some();
            }
            self.comment();
        }
    }

    fn comment(&mut self) {
        let start = self.offset;
        let line = self.line;
        let end = if self.rest().starts_with(COMMENT_OPEN) {
            let body = start + COMMENT_OPEN.len();
            match self.source[body..].find(COMMENT_CLOSE) {
                Some(length) => body + length + COMMENT_CLOSE.len(),
                None => {
                    self.error(start..body, line, ErrorKind::UnterminatedComment);
                    self.source.len()
                }
            }
        } else {
            let text = self.rest();
            start + text.find('\n').unwrap_or(text.len())
        };
        while self.offset < end {
            self.bump();
        }
        let span = start..start + self.source[start..end].trim_end().len();
        self.document.comments.push(Comment { span, line });
    }

    fn nodes(&mut self, scope: Scope) -> (Vec<Node>, Option<usize>) {
        let mut nodes = Vec::new();
        while self.skip() {
            if self.peek() == Some('}') {
                let close = self.offset;
                self.bump();
                if scope != Scope::Top {
                    return (nodes, Some(close));
                }
                self.error(close..close + 1, self.line, ErrorKind::UnexpectedClose);
                continue;
            }
            nodes.extend(self.node(scope));
        }
        (nodes, None)
    }

    fn node(&mut self, scope: Scope) -> Option<Node> {
        let start = self.offset;
        let line = self.line;
        let name = self.text(Part::Head(scope));
        let node = match self.peek() {
            Some('{') if scope != Scope::Patterns => self.block(scope, name, line),
            Some('=') if scope != Scope::Patterns => self.setting(scope, name, line)?,
            _ => Node {
                span: start..name.span.end,
                name,
                line,
                kind: Kind::Item,
            },
        };
        if scope == Scope::Top && node.block().is_none() {
            self.error(node.span, line, ErrorKind::Outside);
            return None;
        }
        Some(node)
    }

    fn setting(&mut self, scope: Scope, name: Text, line: usize) -> Option<Node> {
        let start = name.span.start;
        let equals = self.offset;
        self.bump();
        self.blanks();
        if self.opens_line() {
            self.error(
                equals..equals + 1,
                line,
                ErrorKind::AssignedBlock(name.text.clone()),
            );
            return Some(self.block(scope, name, line));
        }
        let value = self.text(Part::Value);
        if name.text.is_empty() {
            self.error(equals..equals + 1, line, ErrorKind::MissingKey);
            return None;
        }
        let end = if value.text.is_empty() && !value.quoted {
            equals + 1
        } else {
            value.span.end
        };
        Some(Node {
            span: start..end,
            name,
            line,
            kind: Kind::Setting { equals, value },
        })
    }

    fn block(&mut self, scope: Scope, name: Text, line: usize) -> Node {
        let open = self.offset;
        self.bump();
        let label = if name.text.is_empty() && !name.quoted {
            open..open + 1
        } else {
            name.span.clone()
        };
        if name.text.is_empty() && scope != Scope::Top {
            self.error(label.clone(), line, ErrorKind::Unnamed);
        }
        let inner = if is_pattern_block(&name.text) {
            Scope::Patterns
        } else {
            Scope::Block
        };
        let (nodes, close) = self.nodes(inner);
        if close.is_none() {
            self.error(label.clone(), line, ErrorKind::Unclosed(name.text.clone()));
        }
        Node {
            span: label.start..self.offset,
            name,
            line,
            kind: Kind::Block(Block { open, close, nodes }),
        }
    }

    fn text(&mut self, part: Part) -> Text {
        match self.peek() {
            Some(quote) if QUOTES.contains(&quote) => self.quoted(quote, part),
            _ => self.plain(part),
        }
    }

    fn quoted(&mut self, quote: char, part: Part) -> Text {
        let start = self.offset;
        let line = self.line;
        self.bump();
        let mut text = String::new();
        loop {
            match self.peek() {
                None | Some('\n') => {
                    self.error(start..self.offset, line, ErrorKind::UnterminatedQuote);
                    return Text {
                        text,
                        span: start..self.offset,
                        quoted: true,
                    };
                }
                Some('\\') => {
                    self.bump();
                    match self.peek() {
                        Some(ch) if ch == quote || ch == '\\' => {
                            self.bump();
                            text.push(ch);
                        }
                        _ => text.push('\\'),
                    }
                }
                Some(ch) => {
                    self.bump();
                    if ch == quote {
                        break;
                    }
                    text.push(ch);
                }
            }
        }
        let span = start..self.offset;
        self.blanks();
        let ends = match (part, self.peek()) {
            (_, None | Some('\n' | '#' | '}')) => true,
            (Part::Head(scope), Some('=' | '{')) => scope != Scope::Patterns,
            _ => false,
        };
        if !ends {
            let trailing = self.plain(Part::Value).span;
            self.error(trailing, line, ErrorKind::AfterQuote);
        }
        Text {
            text,
            span,
            quoted: true,
        }
    }

    fn plain(&mut self, part: Part) -> Text {
        let start = self.offset;
        let mut previous = self.source[..start].chars().next_back();
        let mut escaped = false;
        let mut protected = false;
        let mut braces = 0usize;
        while let Some(ch) = self.peek() {
            let spaced = !protected && previous.is_none_or(char::is_whitespace);
            if ch == '\n' || (!escaped && ch == '#' && spaced) {
                break;
            }
            if !escaped {
                match ch {
                    '}' if braces > 0 => braces -= 1,
                    '}' if !protected => break,
                    '=' if braces == 0 && matches!(part, Part::Head(Scope::Top | Scope::Block)) => {
                        break;
                    }
                    '{' => {
                        if braces == 0 && self.opens(part, start, spaced) {
                            break;
                        }
                        braces += 1;
                    }
                    _ => {}
                }
            }
            protected = escaped && ch.is_whitespace();
            escaped = !escaped && ch == '\\';
            previous = Some(ch);
            self.bump();
        }
        let raw = &self.source[start..self.offset];
        let mut length = raw.trim_end().len();
        let slashes = raw[..length].len() - raw[..length].trim_end_matches('\\').len();
        if slashes % 2 == 1 {
            length += raw[length..].chars().next().map_or(0, char::len_utf8);
        }
        Text {
            text: raw[..length].to_owned(),
            span: start..start + length,
            quoted: false,
        }
    }

    fn opens(&self, part: Part, start: usize, spaced: bool) -> bool {
        match part {
            Part::Value | Part::Head(Scope::Patterns) => false,
            Part::Head(Scope::Top) => true,
            Part::Head(Scope::Block) => {
                spaced
                    || self.offset == start
                    || self.opens_line()
                    || is_pattern_block(&self.source[start..self.offset])
            }
        }
    }

    fn opens_line(&self) -> bool {
        self.rest().strip_prefix('{').is_some_and(|rest| {
            let line = rest.split('\n').next().unwrap_or_default().trim();
            line.is_empty() || line.starts_with('#')
        })
    }
}
