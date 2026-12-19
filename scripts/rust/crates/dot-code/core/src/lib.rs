#![forbid(unsafe_code)]

pub mod block;

use std::ops::Range;

pub use serde_json::{Error as SettingsError, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn insert(offset: usize, text: String) -> Self {
        Self {
            range: offset..offset,
            text,
        }
    }

    pub fn delete(range: Range<usize>) -> Self {
        Self {
            range,
            text: String::new(),
        }
    }

    pub fn delete_statement(source: &str, range: Range<usize>, comment: &str) -> Self {
        let line_start = source[..range.start]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let line_end = source[range.end..]
            .find('\n')
            .map_or(source.len(), |index| range.end + index);
        let before = &source[line_start..range.start];
        let trailing = &source[range.end..line_end];
        let after = trailing.trim_start();
        if !after.is_empty() && !after.starts_with(comment) {
            return Self::delete(range.start..range.end + trailing.len() - after.len());
        }
        if before.trim().is_empty() {
            return Self::delete(line_start..(line_end + 1).min(source.len()));
        }
        Self::delete(line_start + before.trim_end().len()..range.end)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub title: &'static str,
    pub kind: &'static str,
    pub edits: Vec<Edit>,
    pub rename: Option<usize>,
    pub disabled: Option<&'static str>,
}

impl Action {
    pub fn new(title: &'static str, kind: &'static str, edits: Vec<Edit>) -> Self {
        Self {
            title,
            kind,
            edits,
            rename: None,
            disabled: None,
        }
    }

    pub fn disabled(title: &'static str, kind: &'static str, reason: &'static str) -> Self {
        Self {
            disabled: Some(reason),
            ..Self::new(title, kind, Vec::new())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Invoked,
    Automatic,
}

pub struct Request<'a> {
    pub source: &'a str,
    pub language: &'a str,
    pub selection: Range<usize>,
    pub trigger: Trigger,
    pub only: &'a [String],
}

impl Request<'_> {
    pub fn wants(&self, kind: &str) -> bool {
        self.only.is_empty() || self.only.iter().any(|parent| contains(parent, kind))
    }

    pub fn explains(&self) -> bool {
        self.trigger == Trigger::Invoked && !self.only.is_empty()
    }
}

pub fn contains(parent: &str, kind: &str) -> bool {
    parent.is_empty()
        || kind
            .strip_prefix(parent)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

pub fn apply(source: &str, edits: &[Edit]) -> String {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|edit| (edit.range.start, edit.range.end));
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0;
    for edit in sorted {
        output.push_str(&source[cursor..edit.range.start]);
        output.push_str(&edit.text);
        cursor = edit.range.end;
    }
    output.push_str(&source[cursor..]);
    output
}

pub trait Feature {
    fn section(&self) -> &'static str;
    fn languages(&self) -> &'static [&'static str];
    fn kinds(&self) -> &'static [&'static str];
    fn configure(&mut self, settings: Value) -> Result<(), SettingsError>;
    fn code_actions(&mut self, request: &Request) -> Vec<Action>;
}
