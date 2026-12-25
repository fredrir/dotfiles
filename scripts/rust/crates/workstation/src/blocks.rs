use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub block: String,
    pub section: String,
    pub number: usize,
    pub text: String,
    pub opens: bool,
}

impl Entry {
    pub fn split(&self) -> (&str, &str) {
        split(&self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub number: usize,
    pub text: String,
    pub children: Option<Vec<Node>>,
}

impl Node {
    pub fn split(&self) -> (&str, &str) {
        split(&self.text)
    }
}

fn split(text: &str) -> (&str, &str) {
    text.split_once('=')
        .map_or((text.trim(), ""), |(key, value)| (key.trim(), value.trim()))
}

#[derive(Clone, Copy)]
pub enum Comments {
    Inline,
    Lines,
    None,
}

#[derive(Clone, Copy)]
pub struct Syntax {
    pub comments: Comments,
    pub unnamed: bool,
    pub sections: bool,
}

pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    parse_with_comments(text, Comments::Inline)
}

pub fn parse_with_comments(text: &str, comments: Comments) -> Result<Vec<Entry>, String> {
    parse_with(
        text,
        Syntax {
            comments,
            unnamed: false,
            sections: false,
        },
    )
}

pub fn parse_with(text: &str, syntax: Syntax) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    let mut block: Option<&str> = None;
    let mut section: Option<&str> = None;
    for (offset, raw) in text.lines().enumerate() {
        let number = offset + 1;
        let line = code(raw, syntax.comments);
        if line.is_empty() {
            continue;
        }
        let nestable = syntax.sections && section.is_none();
        let compact = line.strip_suffix("{}").filter(|name| {
            (block.is_none() || nestable)
                && (name.is_empty() || name.ends_with(char::is_whitespace))
        });
        if line == "}" {
            if section.take().is_none() && block.take().is_none() {
                return Err(format!("line {number}: unexpected }}"));
            }
        } else if let Some(name) = line.strip_suffix('{').or(compact) {
            if block.is_some() && !nestable {
                return Err(format!("line {number}: nested block"));
            }
            let name = name.trim();
            if name.is_empty() && (block.is_some() || !syntax.unnamed) {
                return Err(format!("line {number}: block name missing"));
            }
            entries.push(Entry {
                block: block.unwrap_or(name).to_string(),
                section: block.map_or("", |_| name).to_string(),
                number,
                text: String::new(),
                opens: true,
            });
            if compact.is_none() {
                if block.is_some() {
                    section = Some(name);
                } else {
                    block = Some(name);
                }
            }
        } else {
            let name = block.ok_or_else(|| format!("line {number}: entry outside a block"))?;
            entries.push(Entry {
                block: name.to_string(),
                section: section.unwrap_or_default().to_string(),
                number,
                text: line.to_string(),
                opens: false,
            });
        }
    }
    match (block, section) {
        (Some(""), None) => Err("missing } for the unnamed block".to_string()),
        (Some(block), None) => Err(format!("missing }} for {block}")),
        (_, Some(section)) => Err(format!("missing }} for {section}")),
        (None, None) => Ok(entries),
    }
}

pub fn parse_tree(text: &str, comments: Comments) -> Result<Vec<Node>, String> {
    let mut roots = Vec::new();
    let mut open: Vec<Node> = Vec::new();
    for (offset, raw) in text.lines().enumerate() {
        let number = offset + 1;
        let line = code(raw, comments);
        if line.is_empty() {
            continue;
        }
        let compact = line
            .strip_suffix("{}")
            .filter(|name| name.is_empty() || name.ends_with(char::is_whitespace));
        let node = if line == "}" {
            open.pop()
                .ok_or_else(|| format!("line {number}: unexpected }}"))?
        } else if let Some(name) = line.strip_suffix('{').or(compact) {
            let name = name.trim();
            if name.is_empty() && !open.is_empty() {
                return Err(format!("line {number}: block name missing"));
            }
            let node = Node {
                number,
                text: name.to_string(),
                children: Some(Vec::new()),
            };
            if compact.is_none() {
                open.push(node);
                continue;
            }
            node
        } else if open.is_empty() {
            return Err(format!("line {number}: entry outside a block"));
        } else {
            Node {
                number,
                text: line.to_string(),
                children: None,
            }
        };
        match open.last_mut() {
            Some(parent) => parent.children.get_or_insert_default().push(node),
            None => roots.push(node),
        }
    }
    match open.last() {
        Some(node) if node.text.is_empty() => Err("missing } for the unnamed block".to_string()),
        Some(node) => Err(format!("missing }} for {}", node.text)),
        None => Ok(roots),
    }
}

fn code(raw: &str, comments: Comments) -> &str {
    match comments {
        Comments::Inline => raw.split('#').next().unwrap_or_default().trim(),
        Comments::Lines if raw.trim_start().starts_with('#') => "",
        _ => raw.trim(),
    }
}

pub fn read(path: &Path) -> Result<Vec<Entry>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}
