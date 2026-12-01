//! Native Tailwind context and sort-only document edits for the editor layer.
//!
//! Everything here is pure Rust: project stylesheet discovery comes from
//! `dotfmt_tailwind::project`, ordering from the native engine, and the editor
//! language id never invokes Node. `dotfmt.sortTailwind` uses the scanners in
//! this module to rewrite only class lists; it does not run the full formatter.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dotfmt_core::language::Language;
use dotfmt_tailwind::engine::NativeEngine;
use dotfmt_tailwind::matcher::{Matchers, Pattern};
use dotfmt_tailwind::{Config, Mode, OrderSource, Sorter};
use serde_json::{Value, json};

/// Where the editor's class order comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Project,
    Builtin,
    Fallback,
}

impl Order {
    pub fn name(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Builtin => "builtin",
            Self::Fallback => "fallback",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub stylesheet: Option<PathBuf>,
    pub config_file: Option<PathBuf>,
    pub version: Option<String>,
    pub order: Option<Order>,
    /// The design system is missing something the project's JavaScript would
    /// have contributed (`@plugin`/`@config`/`tailwind.config.*`), so the
    /// reported order is not the project's own.
    pub design_incomplete: bool,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

impl Status {
    pub fn json(&self) -> Value {
        let mut value = json!({
            "orderSource": self.order.unwrap_or(Order::Builtin).name(),
        });
        if let Some(stylesheet) = &self.stylesheet {
            value["stylesheet"] = json!(stylesheet.display().to_string());
        }
        if let Some(config_file) = &self.config_file {
            value["config"] = json!(config_file.display().to_string());
        }
        if let Some(version) = &self.version {
            value["version"] = json!(version);
        }
        if self.design_incomplete {
            value["designIncomplete"] = json!(true);
        }
        if !self.warnings.is_empty() {
            value["warnings"] = json!(self.warnings);
        }
        if let Some(error) = &self.error {
            value["error"] = json!(error);
        }
        value
    }
}

pub struct Context {
    pub sorter: Option<Sorter>,
    pub status: Status,
}

/// Resolve the native Tailwind design system for `source` under `root`.
///
/// `project::project_order_for` discovers and parses the project stylesheet
/// with the pure-Rust parser; a missing project is not an error under
/// `tailwind_order = auto`. Under `tailwind_order = project` a missing or broken
/// project leaves `sorter` empty and records an error for the caller.
pub fn context(root: &Path, source: &Path, config: Config) -> Context {
    let mut status = Status::default();
    let discovered = dotfmt_tailwind::project::project_order_for(
        root,
        Some(source),
        config.stylesheet.as_deref(),
        config.stylesheet_base.as_deref(),
        config.config_file.as_deref(),
        config.config_base.as_deref(),
        config.order,
        config.version,
        &[],
    );
    let engine = match discovered {
        Ok(order) => {
            status.design_incomplete = order.discovery.is_design_incomplete();
            status.stylesheet = order.discovery.stylesheet;
            status.config_file = order.discovery.config;
            status.version = order.discovery.tailwind_version;
            status.warnings = order.discovery.warnings;
            // The engine carries the resolved `ThemeModel.version` (after the
            // `tailwind_version` override), so the status never re-parses a
            // version string. A native v3 table cannot read the project's
            // `tailwind.config.js`, so it is reported as a fallback.
            let v3 = order.engine.design().version() == Some(3);
            status.order = Some(if v3 {
                Order::Fallback
            } else if matches!(config.order, OrderSource::Rust) {
                Order::Builtin
            } else if status.stylesheet.is_some() {
                Order::Project
            } else {
                Order::Builtin
            });
            Some(order.engine)
        }
        Err(error) => {
            status.order = Some(Order::Fallback);
            if matches!(config.order, OrderSource::Project) {
                status.error = Some(error.to_string());
            } else {
                status
                    .warnings
                    .push(format!("using the built-in order: {error}"));
            }
            None
        }
    };
    let sorter = if matches!(config.mode, Mode::Off) {
        None
    } else {
        match engine {
            Some(engine) => Some(Sorter::native(engine, config.clone())),
            None if matches!(config.order, OrderSource::Project) => None,
            None => {
                status.order = Some(Order::Fallback);
                Some(Sorter::native(
                    Arc::new(NativeEngine::default_v4()),
                    config.clone(),
                ))
            }
        }
    };
    Context { sorter, status }
}

/// Sort only Tailwind class lists, leaving all other layout untouched.
pub fn sort_only(text: &str, language: Language, sorter: &Sorter) -> String {
    // Compiled once per pass, exactly like the formatter: `tailwind_functions`
    // and `tailwind_attributes` accept `/regex/` patterns.
    let names = Names::new(sorter.config());
    let replacements = match language {
        Language::Css => css_replacements(text, sorter),
        Language::Html => html_replacements(text, sorter, &names),
        Language::TypeScript | Language::Javascript => script_replacements(text, sorter, &names),
        _ => Vec::new(),
    };
    apply(text, replacements)
}

/// The configured class-attribute and Tailwind-function patterns.
#[derive(Debug)]
struct Names {
    attributes: Matchers,
    functions: Matchers,
    /// Entries [`Matchers::new`] rejected, compared as literal names.
    attribute_literals: Vec<String>,
    function_literals: Vec<String>,
}

impl Names {
    fn new(config: &Config) -> Self {
        let (attributes, attribute_literals) = compile(&config.attributes);
        let (functions, function_literals) = compile(&config.functions);
        Self {
            attributes,
            functions,
            attribute_literals,
            function_literals,
        }
    }

    fn attribute(&self, name: &str) -> bool {
        literals_match(&self.attributes, &self.attribute_literals, name)
    }

    fn function(&self, word: &str) -> bool {
        literals_match(&self.functions, &self.function_literals, word)
    }
}

/// Compile configured patterns, keeping uncompilable entries as literals.
///
/// [`Config::apply_setting`] already rejects invalid patterns with a
/// configuration diagnostic, so this path only runs for a hand-built `Config`
/// or an editor buffer validated elsewhere. Dropping the whole setting would
/// silently stop sorting; matching the offending entry literally is what the
/// editor did before patterns existed, and is never a silent downgrade of a
/// pattern that *does* compile.
fn compile(patterns: &[String]) -> (Matchers, Vec<String>) {
    let Ok(matchers) = Matchers::new(patterns) else {
        let (valid, invalid): (Vec<String>, Vec<String>) = patterns
            .iter()
            .cloned()
            .partition(|raw| Pattern::parse(raw).is_ok());
        return (Matchers::new(&valid).unwrap_or_default(), invalid);
    };
    (matchers, Vec::new())
}

fn literals_match(matchers: &Matchers, literals: &[String], name: &str) -> bool {
    // A plain `matches()` on the literal name: the editor sees a partial buffer
    // and does not expand patterns against harvested identifiers.
    matchers.matches(name) || literals.iter().any(|literal| literal == name)
}

#[derive(Clone, Debug)]
struct Replacement {
    start: usize,
    end: usize,
    value: String,
}

fn apply(text: &str, mut replacements: Vec<Replacement>) -> String {
    replacements.sort_by_key(|replacement| (replacement.start, replacement.end));
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    for replacement in replacements {
        if replacement.start < cursor
            || replacement.end > text.len()
            || replacement.start > replacement.end
        {
            continue;
        }
        output.push_str(&text[cursor..replacement.start]);
        output.push_str(&replacement.value);
        cursor = replacement.end;
    }
    output.push_str(&text[cursor..]);
    output
}

fn sorted_value(value: &str, sorter: &Sorter) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || is_dynamic(trimmed) {
        return None;
    }
    let sorted = sorter.sort_list(trimmed);
    (sorted != trimmed).then_some(sorted)
}

fn is_dynamic(value: &str) -> bool {
    value.contains("{{")
        || value.contains("}}")
        || value.contains('{')
        || value.contains('}')
        || value.contains('$')
        || value.contains('`')
        || value.contains("/*")
        || value.contains("//")
}

// ---------------------------------------------------------------------------
// CSS `@apply`
// ---------------------------------------------------------------------------

fn css_replacements(text: &str, sorter: &Sorter) -> Vec<Replacement> {
    let bytes = text.as_bytes();
    let mut replacements = Vec::new();
    let mut offset = 0;
    let mut statement_start = true;
    while offset < text.len() {
        let rest = &text[offset..];
        if rest.starts_with("/*") {
            offset = block_comment_end(text, offset);
            continue;
        }
        if rest.starts_with("//") {
            offset = line_comment_end(text, offset);
            continue;
        }
        let byte = bytes[offset];
        match byte {
            b'"' | b'\'' => {
                offset = string_end(text, offset);
                statement_start = false;
            }
            b'\\' => {
                offset += 1;
                if offset < text.len() {
                    offset += text[offset..].chars().next().map_or(1, char::len_utf8);
                }
                statement_start = false;
            }
            b'@' if statement_start => {
                let Some((name, name_end)) = at_keyword(text, offset) else {
                    offset += 1;
                    continue;
                };
                if name.eq_ignore_ascii_case("apply")
                    && let Some((start, end, _next)) = apply_argument_span(text, name_end)
                    && let Some(value) = sort_apply_arguments(&text[start..end], sorter)
                {
                    replacements.push(Replacement { start, end, value });
                }
                offset = name_end;
                statement_start = false;
            }
            b';' | b'{' | b'}' => {
                offset += 1;
                statement_start = true;
            }
            _ => {
                if !byte.is_ascii_whitespace() {
                    statement_start = false;
                }
                offset += text[offset..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    replacements
}

/// The argument span of `@apply`, trimmed, and the offset just after `@apply`.
fn apply_argument_span(text: &str, start: usize) -> Option<(usize, usize, usize)> {
    let bytes = text.as_bytes();
    let mut offset = start;
    let mut depth = 0usize;
    while offset < text.len() {
        let rest = &text[offset..];
        if rest.starts_with("/*") {
            offset = block_comment_end(text, offset);
            continue;
        }
        if rest.starts_with("//") {
            offset = line_comment_end(text, offset);
            continue;
        }
        match bytes[offset] {
            b'"' | b'\'' => offset = string_end(text, offset),
            b'[' | b'(' | b'{' => {
                depth += 1;
                offset += 1;
            }
            b']' | b')' => {
                depth = depth.saturating_sub(1);
                offset += 1;
            }
            b'}' if depth == 0 => break,
            b';' if depth == 0 => break,
            _ => {
                offset += text[offset..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    let arguments = &text[start..offset];
    let leading = arguments.len() - arguments.trim_start().len();
    let trailing = arguments.trim_end().len();
    if trailing <= leading {
        return None;
    }
    Some((start + leading, start + trailing, offset))
}

fn sort_apply_arguments(arguments: &str, sorter: &Sorter) -> Option<String> {
    if arguments.contains("/*") || arguments.contains("//") {
        // Comments are handled by the formatter's @apply pass; a sort-only
        // command must never move or mangle them.
        return None;
    }
    let mut tokens = dotfmt_tailwind::split_classes(arguments);
    let important = tokens
        .last()
        .is_some_and(|token| token.eq_ignore_ascii_case("!important"));
    if important {
        tokens.pop();
    }
    if tokens.is_empty() || tokens.iter().all(|token| token.starts_with("--")) {
        return None;
    }
    let original = tokens.join(" ");
    let sorted = sorter.sort_list(&original);
    let mut value = sorted;
    if important {
        value.push_str(" !important");
    }
    (value != arguments).then_some(value)
}

fn block_comment_end(text: &str, start: usize) -> usize {
    text[start + 2..]
        .find("*/")
        .map_or(text.len(), |end| start + 2 + end + 2)
}

fn line_comment_end(text: &str, start: usize) -> usize {
    text[start..]
        .find('\n')
        .map_or(text.len(), |end| start + end + 1)
}

fn string_end(text: &str, start: usize) -> usize {
    let quote = text.as_bytes()[start];
    let mut offset = start + 1;
    while offset < text.len() {
        match text.as_bytes()[offset] {
            b'\\' => offset += 2,
            byte if byte == quote => return offset + 1,
            _ => {
                offset += text[offset..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    text.len()
}

fn at_keyword(text: &str, start: usize) -> Option<(&str, usize)> {
    let mut end = start + 1;
    while end < text.len() {
        let character = text[end..].chars().next()?;
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            end += character.len_utf8();
        } else {
            break;
        }
    }
    (end > start + 1).then_some((&text[start + 1..end], end))
}

// ---------------------------------------------------------------------------
// HTML / Vue / Svelte / Astro templates
// ---------------------------------------------------------------------------

fn html_replacements(text: &str, sorter: &Sorter, names: &Names) -> Vec<Replacement> {
    let mut replacements = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        let Some(open) = text[offset..].find('<').map(|found| offset + found) else {
            break;
        };
        let rest = &text[open..];
        if rest.starts_with("<!--") {
            offset = rest.find("-->").map_or(text.len(), |end| open + end + 3);
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            offset = rest.find("]]>").map_or(text.len(), |end| open + end + 3);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") || rest.starts_with("</") {
            offset = tag_end(text, open);
            continue;
        }
        let name_start = open + 1;
        let mut name_end = name_start;
        while name_end < text.len()
            && !text[name_end..].chars().next().is_some_and(|character| {
                character.is_whitespace() || matches!(character, '>' | '/')
            })
        {
            name_end += text[name_end..].chars().next().map_or(1, char::len_utf8);
        }
        let name = &text[name_start..name_end];
        let tag_end_offset = tag_end(text, open);
        if name.eq_ignore_ascii_case("style") {
            let content_start = text[name_end..]
                .find('>')
                .map_or(text.len(), |end| name_end + end + 1);
            let close = text[content_start..]
                .to_ascii_lowercase()
                .find("</style")
                .map_or(text.len(), |end| content_start + end);
            for replacement in css_replacements(&text[content_start..close], sorter) {
                replacements.push(Replacement {
                    start: content_start + replacement.start,
                    end: content_start + replacement.end,
                    value: replacement.value,
                });
            }
            offset = close;
            continue;
        }
        scan_attributes(
            text,
            name_end,
            tag_end_offset,
            sorter,
            names,
            &mut replacements,
        );
        offset = tag_end_offset;
    }
    replacements
}

fn tag_end(text: &str, start: usize) -> usize {
    let mut offset = start + 1;
    while offset < text.len() {
        match text.as_bytes()[offset] {
            b'"' | b'\'' => offset = string_end(text, offset),
            b'>' => return offset + 1,
            _ => {
                offset += text[offset..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    text.len()
}

fn scan_attributes(
    text: &str,
    start: usize,
    end: usize,
    sorter: &Sorter,
    names: &Names,
    replacements: &mut Vec<Replacement>,
) {
    let mut offset = start;
    while offset < end {
        while offset < end && text.as_bytes()[offset].is_ascii_whitespace() {
            offset += 1;
        }
        if offset >= end || matches!(text.as_bytes()[offset], b'>' | b'/') {
            break;
        }
        let name_start = offset;
        while offset < end
            && !text[offset..].chars().next().is_some_and(|character| {
                character.is_whitespace() || matches!(character, '=' | '>' | '/')
            })
        {
            offset += text[offset..].chars().next().map_or(1, char::len_utf8);
        }
        let name = &text[name_start..offset];
        while offset < end && text.as_bytes()[offset].is_ascii_whitespace() {
            offset += 1;
        }
        if offset >= end || text.as_bytes()[offset] != b'=' {
            continue;
        }
        offset += 1;
        while offset < end && text.as_bytes()[offset].is_ascii_whitespace() {
            offset += 1;
        }
        if offset >= end {
            break;
        }
        let (value_start, value_end) = match text.as_bytes()[offset] {
            quote @ (b'"' | b'\'') => {
                let start = offset + 1;
                let raw_end = string_end(text, offset);
                let close = if raw_end > start && text.as_bytes()[raw_end - 1] == quote {
                    raw_end - 1
                } else {
                    raw_end
                };
                offset = raw_end;
                (start, close)
            }
            _ => {
                let start = offset;
                while offset < end
                    && !text[offset..].chars().next().is_some_and(|character| {
                        character.is_whitespace() || matches!(character, '>' | '/')
                    })
                {
                    offset += text[offset..].chars().next().map_or(1, char::len_utf8);
                }
                (start, offset)
            }
        };
        if !class_attribute(name, names) {
            continue;
        }
        let Some(value) = sorted_value(&text[value_start..value_end], sorter) else {
            continue;
        };
        replacements.push(Replacement {
            start: value_start,
            end: value_end,
            value,
        });
    }
}

fn class_attribute(name: &str, names: &Names) -> bool {
    let lower = name.to_ascii_lowercase();
    // Bindings are expressions, not static class strings.
    if matches!(lower.as_str(), ":class" | "v-bind:class" | "[ngclass]") {
        return false;
    }
    names.attribute(name)
        || matches!(
            lower.as_str(),
            "class" | "classname" | "ngclass" | "class:list"
        )
}

// ---------------------------------------------------------------------------
// TypeScript / JavaScript / JSX
// ---------------------------------------------------------------------------

fn script_replacements(text: &str, sorter: &Sorter, names: &Names) -> Vec<Replacement> {
    let bytes = text.as_bytes();
    let mut replacements = Vec::new();
    let mut offset = 0;
    while offset < text.len() {
        let rest = &text[offset..];
        if rest.starts_with("//") {
            offset = line_comment_end(text, offset);
            continue;
        }
        if rest.starts_with("/*") {
            offset = block_comment_end(text, offset);
            continue;
        }
        let byte = bytes[offset];
        if matches!(byte, b'"' | b'\'') {
            offset = string_end(text, offset);
            continue;
        }
        if byte == b'`' {
            offset = string_end(text, offset);
            continue;
        }
        if byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$') {
            let start = offset;
            while offset < text.len()
                && (text.as_bytes()[offset].is_ascii_alphanumeric()
                    || matches!(text.as_bytes()[offset], b'_' | b'$'))
            {
                offset += 1;
            }
            let word = &text[start..offset];
            let mut after = offset;
            while after < text.len() && text.as_bytes()[after].is_ascii_whitespace() {
                after += 1;
            }
            if class_attribute(word, names) && after < text.len() && text.as_bytes()[after] == b'='
            {
                if let Some((value_start, value_end, next)) =
                    script_attribute_value(text, after + 1)
                {
                    if let Some(value) = sorted_value(&text[value_start..value_end], sorter) {
                        replacements.push(Replacement {
                            start: value_start,
                            end: value_end,
                            value,
                        });
                    }
                    offset = next;
                    continue;
                }
                offset = after + 1;
                continue;
            }
            if names.function(word) && after < text.len() && text.as_bytes()[after] == b'(' {
                offset = scan_call(text, after, sorter, &mut replacements);
                continue;
            }
            continue;
        }
        offset += text[offset..].chars().next().map_or(1, char::len_utf8);
    }
    replacements
}

fn script_attribute_value(text: &str, start: usize) -> Option<(usize, usize, usize)> {
    let bytes = text.as_bytes();
    let mut offset = start;
    while offset < text.len() && bytes[offset].is_ascii_whitespace() {
        offset += 1;
    }
    if offset >= text.len() {
        return None;
    }
    match bytes[offset] {
        quote @ (b'"' | b'\'') => {
            let end = string_end(text, offset);
            let close = if end > offset + 1 && bytes[end - 1] == quote {
                end - 1
            } else {
                end
            };
            Some((offset + 1, close, end))
        }
        b'{' => {
            let mut inner = offset + 1;
            while inner < text.len() && bytes[inner].is_ascii_whitespace() {
                inner += 1;
            }
            if inner >= text.len() {
                return None;
            }
            let quote = bytes[inner];
            if !matches!(quote, b'"' | b'\'' | b'`') {
                return None;
            }
            let end = string_end(text, inner);
            let close = if end > inner + 1 && bytes[end - 1] == quote {
                end - 1
            } else {
                end
            };
            let mut after = end;
            while after < text.len() && bytes[after].is_ascii_whitespace() {
                after += 1;
            }
            (after < text.len() && bytes[after] == b'}').then_some((inner + 1, close, after + 1))
        }
        _ => None,
    }
}

fn scan_call(
    text: &str,
    open: usize,
    sorter: &Sorter,
    replacements: &mut Vec<Replacement>,
) -> usize {
    let bytes = text.as_bytes();
    let mut offset = open + 1;
    let mut depth = 1usize;
    while offset < text.len() {
        let rest = &text[offset..];
        if rest.starts_with("//") {
            offset = line_comment_end(text, offset);
            continue;
        }
        if rest.starts_with("/*") {
            offset = block_comment_end(text, offset);
            continue;
        }
        match bytes[offset] {
            b'(' | b'[' | b'{' => {
                depth += 1;
                offset += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                offset += 1;
                if depth == 0 {
                    return offset;
                }
            }
            quote @ (b'"' | b'\'' | b'`') => {
                let start = offset + 1;
                let end = string_end(text, offset);
                let close = if end > start && bytes[end - 1] == quote {
                    end - 1
                } else {
                    end
                };
                if let Some(value) = sorted_value(&text[start..close], sorter) {
                    replacements.push(Replacement {
                        start,
                        end: close,
                        value,
                    });
                }
                offset = end;
            }
            _ => {
                offset += text[offset..].chars().next().map_or(1, char::len_utf8);
            }
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorter() -> Sorter {
        Sorter::native(Arc::new(NativeEngine::default_v4()), Config::default())
    }

    #[test]
    fn css_apply_is_sorted_without_touching_anything_else() {
        let text = ".card{color:red;@apply p-4   m-2 flex;}\n";
        assert_eq!(
            sort_only(text, Language::Css, &sorter()),
            ".card{color:red;@apply m-2 flex p-4;}\n"
        );
    }

    #[test]
    fn css_apply_keeps_important_last_and_skips_dynamic_forms() {
        let sorter = sorter();
        assert_eq!(
            sort_only("@apply p-4 m-2 !important;", Language::Css, &sorter),
            "@apply m-2 p-4 !important;"
        );
        assert_eq!(
            sort_only("@apply p-4 m-2 /* keep */;", Language::Css, &sorter),
            "@apply p-4 m-2 /* keep */;"
        );
        assert_eq!(
            sort_only("@apply --mixin p-4;", Language::Css, &sorter),
            "@apply --mixin p-4;"
        );
        assert_eq!(
            sort_only(
                ".a { content: \"@apply p-4 m-2;\"; }",
                Language::Css,
                &sorter
            ),
            ".a { content: \"@apply p-4 m-2;\"; }"
        );
    }

    #[test]
    fn html_class_attributes_and_style_blocks_are_sorted() {
        let text = concat!(
            "<div class=\"p-4 m-2 flex\">\n",
            "  <span :class=\"p-4 m-2\"></span>\n",
            "  <style>@apply p-4 m-2 flex;</style>\n",
            "</div>\n"
        );
        assert_eq!(
            sort_only(text, Language::Html, &sorter()),
            concat!(
                "<div class=\"m-2 flex p-4\">\n",
                "  <span :class=\"p-4 m-2\"></span>\n",
                "  <style>@apply m-2 flex p-4;</style>\n",
                "</div>\n"
            )
        );
    }

    #[test]
    fn jsx_class_attributes_and_configured_calls_are_sorted() {
        let text = concat!(
            "export const A = () => <div className=\"p-4 m-2 flex\" />;\n",
            "export const B = cn(\"p-4 m-2 flex\", active && \"grid flex\");\n",
        );
        assert_eq!(
            sort_only(text, Language::TypeScript, &sorter()),
            concat!(
                "export const A = () => <div className=\"m-2 flex p-4\" />;\n",
                "export const B = cn(\"m-2 flex p-4\", active && \"flex grid\");\n",
            )
        );
    }

    #[test]
    fn dynamic_values_are_left_alone() {
        let text = concat!(
            "<div class=\"{active ? 'p-4 m-2' : ''}\"></div>\n",
            "const x = `${p} p-4 m-2`;\n",
        );
        assert_eq!(sort_only(text, Language::Html, &sorter()), text);
        assert_eq!(sort_only(text, Language::TypeScript, &sorter()), text);
    }

    #[test]
    fn status_json_uses_the_documented_names() {
        let status = Status {
            stylesheet: Some(PathBuf::from("/tmp/globals.css")),
            config_file: None,
            version: Some("4.0.0".to_owned()),
            order: Some(Order::Project),
            design_incomplete: false,
            warnings: vec!["sample".into()],
            error: None,
        };
        assert_eq!(
            status.json(),
            json!({
                "orderSource": "project",
                "stylesheet": "/tmp/globals.css",
                "version": "4.0.0",
                "warnings": ["sample"],
            })
        );
    }

    #[test]
    fn status_json_marks_an_incomplete_design_system() {
        let status = Status {
            order: Some(Order::Fallback),
            design_incomplete: true,
            ..Status::default()
        };
        assert_eq!(
            status.json(),
            json!({ "orderSource": "fallback", "designIncomplete": true })
        );
    }

    /// The editor must agree with the formatter about `/regex/` patterns.
    #[test]
    fn configured_patterns_are_matched_as_patterns_not_literals() {
        let regex_attributes = Sorter::native(
            Arc::new(NativeEngine::default_v4()),
            Config {
                attributes: vec!["/^data-tw-/".into()],
                functions: vec!["/^tw(?:Merge|Join)$/".into()],
                ..Config::default()
            },
        );
        let html = "<div data-tw-class=\"p-4 m-2 flex\" data-other=\"p-4 m-2 flex\"></div>\n";
        assert_eq!(
            sort_only(html, Language::Html, &regex_attributes),
            "<div data-tw-class=\"m-2 flex p-4\" data-other=\"p-4 m-2 flex\"></div>\n"
        );
        let script = concat!(
            "twMerge(\"p-4 m-2 flex\");\n",
            "twJoinX(\"p-4 m-2 flex\");\n",
        );
        assert_eq!(
            sort_only(script, Language::TypeScript, &regex_attributes),
            concat!(
                "twMerge(\"m-2 flex p-4\");\n",
                "twJoinX(\"p-4 m-2 flex\");\n",
            )
        );
    }

    /// A pattern that does not compile (a hand-built `Config`; the settings
    /// parser rejects these) keeps working as a literal instead of dropping the
    /// whole setting.
    #[test]
    fn uncompilable_patterns_fall_back_to_literals() {
        let names = Names::new(&Config {
            attributes: vec!["/data-[tw/".into(), "data-class".into()],
            functions: vec!["/tw(/".into(), "cn".into()],
            ..Config::default()
        });
        assert!(
            names.attribute("/data-[tw/"),
            "the invalid entry stays literal"
        );
        assert!(names.attribute("data-class"));
        assert!(!names.attribute("data-other"));
        assert!(names.function("/tw(/"));
        assert!(names.function("cn"));
        assert!(!names.function("clsx"));
    }
}
