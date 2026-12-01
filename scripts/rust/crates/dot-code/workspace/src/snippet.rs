use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::siblings::slash_separated;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Params {
    pub path: PathBuf,
    #[serde(default)]
    pub root: Option<PathBuf>,
    pub text: String,
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize,
)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize,
)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub severity: Severity,
    pub range: Range,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hover: Vec<String>,
}

const SECTIONS: [(Severity, &str); 2] =
    [(Severity::Error, "Errors"), (Severity::Warning, "Warnings")];

pub fn markdown(params: &Params) -> String {
    let Params {
        path,
        root,
        text,
        diagnostics,
    } = params;
    let header = root
        .as_deref()
        .and_then(|root| path.strip_prefix(root).ok())
        .map(slash_separated)
        .filter(|relative| !relative.is_empty())
        .unwrap_or_else(|| path.display().to_string());
    let language = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.rsplit_once('.'))
        .map_or("", |(_, extension)| extension);
    let fence = "`".repeat(longest_backtick_run(text).max(2) + 1);
    let newline = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let problems = problems(diagnostics);
    format!("---\n## **{header}:**\n{fence}{language}\n{text}{newline}{fence}\n{problems}---\n\n")
}

fn problems(diagnostics: &[Diagnostic]) -> String {
    let mut sorted: Vec<&Diagnostic> = diagnostics.iter().collect();
    sorted.sort_by(|a, b| {
        (a.range, &a.message, &a.source, &a.code).cmp(&(b.range, &b.message, &b.source, &b.code))
    });
    sorted.dedup();
    SECTIONS
        .iter()
        .filter_map(|(severity, title)| {
            let items: Vec<String> = sorted
                .iter()
                .filter(|diagnostic| diagnostic.severity == *severity)
                .map(|diagnostic| item(diagnostic))
                .collect();
            (!items.is_empty()).then(|| format!("### {title}:\n\n{}\n\n", items.join("\n\n")))
        })
        .collect()
}

fn item(diagnostic: &Diagnostic) -> String {
    let mut message = diagnostic.message.trim_end().to_owned();
    if let Some(origin) = origin(diagnostic) {
        message.push(' ');
        message.push_str(&origin);
    }
    let mut item = format!("- {}: {}", lines(diagnostic.range), indent(&message));
    let mut seen: Vec<&str> = Vec::new();
    for block in &diagnostic.hover {
        let block = block.trim();
        if block.is_empty() || seen.contains(&block) {
            continue;
        }
        seen.push(block);
        item.push_str("\n\n  ");
        item.push_str(&indent(block));
    }
    item
}

fn lines(range: Range) -> String {
    let start = range.start.line + 1;
    let end = if range.end.line > range.start.line && range.end.character == 0 {
        range.end.line
    } else {
        range.end.line + 1
    };
    if end > start {
        format!("Line {start}-{end}")
    } else {
        format!("Line {start}")
    }
}

fn origin(diagnostic: &Diagnostic) -> Option<String> {
    let source = diagnostic.source.as_deref().unwrap_or_default();
    let code = match (diagnostic.code.as_deref(), diagnostic.href.as_deref()) {
        (Some(code), Some(href)) => format!("[{code}]({href})"),
        (Some(code), None) => format!("({code})"),
        (None, _) => String::new(),
    };
    let origin = format!("{source}{code}");
    (!origin.is_empty()).then_some(origin)
}

fn indent(text: &str) -> String {
    let mut lines = text.lines().map(str::trim_end);
    let first = lines.next().unwrap_or_default().to_owned();
    lines.fold(first, |mut indented, line| {
        indented.push('\n');
        if !line.is_empty() {
            indented.push_str("  ");
            indented.push_str(line);
        }
        indented
    })
}

fn longest_backtick_run(text: &str) -> usize {
    text.split(|character| character != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
}
