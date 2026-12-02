use std::path::Path;

use dotfmt_core::config::Setting as Applied;
use dotfmt_core::language::Language;
use lsp_types::{Hover, HoverContents, MarkupContent, MarkupKind};

use crate::documents::Document;
use crate::uri;

use super::complete::extensions;
use super::inherit::Inherited;
use super::schema::{Spec, schema};
use super::syntax::{Block, Entry, Kind, Setting, Span, Tree};

pub fn hover(
    document: &Document,
    tree: &Tree,
    offset: usize,
    inherited: &Inherited,
) -> Option<Hover> {
    let (span, text) = tree
        .blocks
        .iter()
        .find_map(|block| locate(block, None, offset, inherited))?;
    Some(Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: text,
        }),
        range: Some(document.lsp_range(&span)),
    })
}

fn locate(
    block: &Block,
    parent: Option<&Block>,
    offset: usize,
    inherited: &Inherited,
) -> Option<(Span, String)> {
    let name = if block.name_span.is_empty() {
        block.open..block.open + 1
    } else {
        block.name_span.clone()
    };
    if touches(&name, offset) {
        return describe_block(block, parent, inherited).map(|text| (name, text));
    }
    if !block.contains(offset) {
        return None;
    }
    block.entries.iter().find_map(|entry| match entry {
        Entry::Block(nested) => locate(nested, Some(block), offset, inherited),
        Entry::Setting(setting) if touches(&setting.span, offset) => {
            describe_setting(block, setting, inherited).map(|text| (setting.span.clone(), text))
        }
        _ => None,
    })
}

fn touches(span: &Span, offset: usize) -> bool {
    span.start <= offset && offset <= span.end
}

fn describe_block(block: &Block, parent: Option<&Block>, inherited: &Inherited) -> Option<String> {
    match block.kind {
        Kind::Global => Some(
            "**global**\n\nSettings for every language; a language block overrides them".into(),
        ),
        Kind::Language(language) => {
            let mut lines = vec![format!("**{}**\n", language.name())];
            let aliases: Vec<String> = language
                .aliases()
                .iter()
                .filter(|alias| **alias != language.name())
                .map(|alias| format!("`{alias}`"))
                .collect();
            if !aliases.is_empty() {
                lines.push(format!("- Aliases: {}", aliases.join(", ")));
            }
            lines.push(format!("- Files: `{}`", extensions(language)));
            if let Some(enabled) = inherited.enabled(language) {
                lines.push(format!(
                    "- Inherited: {}",
                    if enabled { "enabled" } else { "disabled" }
                ));
            }
            Some(lines.join("\n"))
        }
        Kind::Files(files) => {
            let language = parent.is_some_and(|parent| matches!(parent.kind, Kind::Language(_)));
            let spec = schema().files(files, language)?;
            let mut lines = vec![format!("**{}**\n\n{}\n", files.name(), spec.description)];
            lines.extend(default(spec));
            Some(lines.join("\n"))
        }
        Kind::Unknown => None,
    }
}

fn describe_setting(block: &Block, setting: &Setting, inherited: &Inherited) -> Option<String> {
    let language = match block.kind {
        Kind::Global => None,
        Kind::Language(language) => Some(language),
        _ => return None,
    };
    let key = setting.key.as_str();
    let spec = schema().setting(language, key)?;
    let scope = language.map_or("global", Language::name);
    let mut lines = vec![
        format!("**{key}** ({scope})\n\n{}\n", spec.description),
        format!("- Type: {}", spec.summary()),
    ];
    lines.extend(default(spec));
    if let Some(applied) = inherited.setting(language, key) {
        lines.push(format!(
            "- Inherited: `{}` from {}",
            applied.value,
            source(applied)
        ));
    }
    if let Some(applied) = inherited.editor(language, key) {
        lines.push(format!(
            "- Editor setting `dotfmt.format.{scope}.{key}`: `{}` overrides this file",
            applied.value
        ));
    }
    Some(lines.join("\n"))
}

fn default(spec: &Spec) -> Option<String> {
    spec.default()
        .map(|default| format!("- Default: `{default}`"))
        .or_else(|| {
            spec.default_description
                .as_ref()
                .map(|description| format!("- Default: {description}"))
        })
}

fn source(applied: &Applied) -> String {
    let label = format!("{}:{}", tildify(&applied.source), applied.line);
    let target = uri::from_path(&applied.source);
    format!("[{label}]({}#L{})", target.as_str(), applied.line)
}

fn tildify(path: &Path) -> String {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .and_then(|home| path.strip_prefix(home).ok())
        .map_or_else(
            || path.display().to_string(),
            |rest| format!("~/{}", rest.display()),
        )
}
