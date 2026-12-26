use std::path::Path;

pub use dotfile_lang::{Kind, Node, item, key, value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub block: String,
    pub section: String,
    pub number: usize,
    pub key: String,
    pub value: Option<String>,
    pub opens: bool,
}

impl Entry {
    pub fn split(&self) -> (&str, &str) {
        (&self.key, self.value.as_deref().unwrap_or_default())
    }

    pub fn flat(&self) -> Result<(), String> {
        if self.section.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "line {}: {} takes no nested block: {}",
                self.number,
                if self.block.is_empty() {
                    "the unnamed block"
                } else {
                    &self.block
                },
                self.section
            ))
        }
    }
}

pub fn tree(text: &str) -> Result<Vec<Node>, String> {
    dotfile_lang::parse(text)
        .strict()
        .map_err(|error| error.to_string())
}

pub fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for node in tree(text)? {
        let name = node.name.text.clone();
        flatten(node, &name, "", &mut entries);
    }
    Ok(entries)
}

fn flatten(node: Node, block: &str, section: &str, entries: &mut Vec<Entry>) {
    let entry = |key: String, value: Option<String>, opens: bool| Entry {
        block: block.to_string(),
        section: section.to_string(),
        number: node.line,
        key,
        value,
        opens,
    };
    match node.kind {
        Kind::Item => entries.push(entry(node.name.text, None, false)),
        Kind::Setting { value, .. } => {
            entries.push(entry(node.name.text, Some(value.text), false));
        }
        Kind::Block(inner) => {
            entries.push(entry(String::new(), None, true));
            for child in inner.nodes {
                let nested = match &child.kind {
                    Kind::Block(_) if section.is_empty() => child.name.text.clone(),
                    Kind::Block(_) => format!("{section}/{}", child.name.text),
                    _ => section.to_string(),
                };
                flatten(child, block, &nested, entries);
            }
        }
    }
}

pub fn read(path: &Path) -> Result<Vec<Entry>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}
