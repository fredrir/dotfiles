use malva::config::Quotes;

use crate::apply::{block_comment_end, string_end};
use crate::config::{Config, IGNORE_COMMENT_DIRECTIVE, IGNORE_FILE_COMMENT_DIRECTIVE};

/// The Tailwind directives whose preludes malva does not understand.
const PRELUDE_DIRECTIVES: &[&str] = &[
    "tailwind",
    "theme",
    "utility",
    "custom-variant",
    "variant",
    "source",
    "plugin",
    "config",
    "reference",
    "apply",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParamStyle {
    /// Collapse whitespace outside strings and comments.
    Collapse,
    /// Leave the prelude as-is; the `@apply` post-pass handles it later.
    Preserve,
}

#[derive(Debug)]
enum ReplacementKind {
    Import,
    Params(ParamStyle),
    /// The whole node was protected by `/* prettier-ignore */`.
    Raw,
}

#[derive(Debug)]
struct Replacement {
    token: String,
    kind: ReplacementKind,
    value: String,
}

/// A Tailwind stylesheet with unsupported preludes replaced by harmless
/// placeholders. Formatting happens on the shielded text; call [`restore`]
/// afterwards to put the original directives back.
///
/// [`restore`]: Shield::restore
#[derive(Debug)]
pub(crate) struct Shield {
    text: String,
    replacements: Vec<Replacement>,
}

impl Shield {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn restore(&self, formatted: &str, config: &Config) -> String {
        let mut output = formatted.to_owned();
        for replacement in &self.replacements {
            let Some(position) = output.find(&replacement.token) else {
                continue;
            };
            let token_len = replacement.token.len();
            let (start, end, value) = match replacement.kind {
                ReplacementKind::Import => {
                    let before = output.as_bytes().get(position.wrapping_sub(1)).copied();
                    let after = output.as_bytes().get(position + token_len).copied();
                    let quoted = position > 0
                        && matches!(
                            (before, after),
                            (Some(b'"'), Some(b'"')) | (Some(b'\''), Some(b'\''))
                        );
                    (
                        if quoted { position - 1 } else { position },
                        if quoted {
                            position + token_len + 1
                        } else {
                            position + token_len
                        },
                        normalize_import(&replacement.value, config),
                    )
                }
                ReplacementKind::Params(style) => (
                    position,
                    position + token_len,
                    normalize_params(&replacement.value, style),
                ),
                ReplacementKind::Raw => {
                    let at_placeholder = output
                        .as_bytes()
                        .get(position.wrapping_sub(1))
                        .is_some_and(|byte| *byte == b'@');
                    let semicolon = output[position + token_len..].starts_with(';');
                    if at_placeholder && semicolon {
                        (
                            position - 1,
                            position + token_len + 1,
                            replacement.value.clone(),
                        )
                    } else {
                        (position, position + token_len, replacement.value.clone())
                    }
                }
            };
            if start <= end && end <= output.len() {
                output.replace_range(start..end, &value);
            }
        }
        output
    }
}

/// Mask every Tailwind directive that malva cannot parse while leaving the
/// bodies for malva to format. `prettier-ignore`d nodes are protected whole.
pub(crate) fn shield(css: &str) -> Shield {
    if file_is_ignored(css) {
        return Shield {
            text: css.to_owned(),
            replacements: Vec::new(),
        };
    }
    let mut output = String::with_capacity(css.len());
    let mut replacements = Vec::new();
    let mut counter = 0usize;
    let mut cursor = 0usize;
    // At-rules are only special at statement starts. Tracking this keeps `@`
    // inside declaration values (for example `url(mailto:user@theme.com)`)
    // and inside selectors out of the shield.
    let mut statement_start = true;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;

    while cursor < css.len() {
        let rest = &css[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(css, cursor) else {
                output.push_str(rest);
                break;
            };
            output.push_str(&css[cursor..end]);
            cursor = end;
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == '"' || character == '\'' {
            let end = string_end(css, cursor);
            output.push_str(&css[cursor..end]);
            cursor = end;
            statement_start = false;
            continue;
        }
        if character == '\\' {
            output.push(character);
            cursor += character.len_utf8();
            if let Some(escaped) = css[cursor..].chars().next() {
                output.push(escaped);
                cursor += escaped.len_utf8();
            }
            statement_start = false;
            continue;
        }
        if character != '@' || !statement_start || parentheses != 0 || brackets != 0 {
            output.push(character);
            cursor += character.len_utf8();
            match character {
                '(' => {
                    parentheses += 1;
                    statement_start = false;
                }
                ')' => {
                    parentheses = parentheses.saturating_sub(1);
                    statement_start = false;
                }
                '[' => {
                    brackets += 1;
                    statement_start = false;
                }
                ']' => {
                    brackets = brackets.saturating_sub(1);
                    statement_start = false;
                }
                '{' | '}' | ';' if parentheses == 0 && brackets == 0 => {
                    statement_start = true;
                }
                _ if character.is_whitespace() => {}
                _ => statement_start = false,
            }
            continue;
        }

        let Some(name_end) = at_keyword_end(css, cursor) else {
            output.push(character);
            cursor += character.len_utf8();
            statement_start = false;
            continue;
        };
        let name = &css[cursor + 1..name_end];
        if !is_target(name) {
            output.push_str(&css[cursor..name_end]);
            cursor = name_end;
            statement_start = false;
            continue;
        }

        let span = at_rule_span(css, name_end);
        if is_ignored_before(css, cursor) {
            let token = next_token(css, &mut counter);
            output.push('@');
            output.push_str(&token);
            output.push(';');
            replacements.push(Replacement {
                token,
                kind: ReplacementKind::Raw,
                value: css[cursor..span.node_end].to_owned(),
            });
            cursor = span.node_end;
            statement_start = true;
            continue;
        }

        let params = &css[name_end..span.prelude_end];
        if !prelude_is_well_formed(params) {
            // Leave malformed directives to malva so real syntax errors are
            // reported instead of being hidden behind a placeholder.
            output.push_str(&css[cursor..name_end]);
            cursor = name_end;
            statement_start = false;
            continue;
        }

        if name.eq_ignore_ascii_case("import")
            && matches!(span.terminator, Terminator::Semicolon | Terminator::Eof)
            && import_needs_shield(params)
        {
            let token = next_token(css, &mut counter);
            output.push_str("@import \"");
            output.push_str(&token);
            output.push_str("\";");
            replacements.push(Replacement {
                token,
                kind: ReplacementKind::Import,
                value: params.to_owned(),
            });
            cursor = span.node_end;
            statement_start = true;
            continue;
        }
        if name.eq_ignore_ascii_case("import") {
            // Ordinary imports are parsed by malva; keep the at-rule here so
            // the prelude is formatted normally.
            output.push_str(&css[cursor..name_end]);
            cursor = name_end;
            statement_start = false;
            continue;
        }

        if !params.trim().is_empty() {
            let token = next_token(css, &mut counter);
            output.push('@');
            output.push_str(name);
            output.push(' ');
            output.push_str(&token);
            replacements.push(Replacement {
                token,
                kind: ReplacementKind::Params(if name.eq_ignore_ascii_case("apply") {
                    ParamStyle::Preserve
                } else {
                    ParamStyle::Collapse
                }),
                value: params.to_owned(),
            });
            if span.terminator == Terminator::Semicolon {
                output.push(';');
                cursor = span.node_end;
                statement_start = true;
            } else {
                cursor = span.prelude_end;
                statement_start = false;
            }
            continue;
        }

        output.push_str(&css[cursor..name_end]);
        cursor = name_end;
        statement_start = false;
    }

    Shield {
        text: output,
        replacements,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Terminator {
    Semicolon,
    Block,
    Close,
    Eof,
}

#[derive(Clone, Copy, Debug)]
struct AtRuleSpan {
    prelude_end: usize,
    node_end: usize,
    terminator: Terminator,
}

fn prelude_is_well_formed(raw: &str) -> bool {
    let mut cursor = 0usize;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    let mut braces = 0usize;
    while cursor < raw.len() {
        let rest = &raw[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(raw, cursor) else {
                return false;
            };
            cursor = end;
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == '"' || character == '\'' {
            let quote = character;
            let mut escaped = false;
            let mut index = cursor + quote.len_utf8();
            let mut closed = false;
            while index < raw.len() {
                let character = raw[index..].chars().next().expect("cursor is in bounds");
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == quote {
                    index += character.len_utf8();
                    closed = true;
                    break;
                }
                index += character.len_utf8();
            }
            if !closed {
                return false;
            }
            cursor = index;
            continue;
        }
        if character == '\\' {
            cursor += character.len_utf8();
            let Some(escaped) = raw[cursor..].chars().next() else {
                return false;
            };
            cursor += escaped.len_utf8();
            continue;
        }
        match character {
            '(' => parentheses += 1,
            ')' => {
                if parentheses == 0 {
                    return false;
                }
                parentheses -= 1;
            }
            '[' => brackets += 1,
            ']' => {
                if brackets == 0 {
                    return false;
                }
                brackets -= 1;
            }
            '{' => braces += 1,
            '}' => {
                if braces == 0 {
                    return false;
                }
                braces -= 1;
            }
            _ => {}
        }
        cursor += character.len_utf8();
    }
    parentheses == 0 && brackets == 0 && braces == 0
}

fn is_target(name: &str) -> bool {
    name.eq_ignore_ascii_case("import")
        || PRELUDE_DIRECTIVES
            .iter()
            .any(|target| name.eq_ignore_ascii_case(target))
}

fn at_keyword_end(css: &str, start: usize) -> Option<usize> {
    let mut cursor = start + 1;
    if cursor >= css.len() {
        return None;
    }
    let first = css[cursor..].chars().next()?;
    if !(first.is_ascii_alphabetic() || first == '-' || first == '_' || !first.is_ascii()) {
        return None;
    }
    while cursor < css.len() {
        let character = css[cursor..].chars().next()?;
        if character.is_ascii_alphanumeric()
            || character == '-'
            || character == '_'
            || !character.is_ascii()
        {
            cursor += character.len_utf8();
        } else {
            break;
        }
    }
    Some(cursor)
}

fn at_rule_span(css: &str, start: usize) -> AtRuleSpan {
    let mut cursor = start;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    while cursor < css.len() {
        let rest = &css[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(css, cursor) else {
                break;
            };
            cursor = end;
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == '"' || character == '\'' {
            cursor = string_end(css, cursor);
            continue;
        }
        if character == '\\' {
            cursor += character.len_utf8();
            if let Some(escaped) = css[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
            continue;
        }
        if parentheses == 0 && brackets == 0 {
            match character {
                ';' => {
                    return AtRuleSpan {
                        prelude_end: cursor,
                        node_end: cursor + 1,
                        terminator: Terminator::Semicolon,
                    };
                }
                '{' => {
                    return AtRuleSpan {
                        prelude_end: cursor,
                        node_end: block_end(css, cursor),
                        terminator: Terminator::Block,
                    };
                }
                '}' => {
                    return AtRuleSpan {
                        prelude_end: cursor,
                        node_end: cursor,
                        terminator: Terminator::Close,
                    };
                }
                _ => {}
            }
        }
        match character {
            '(' => parentheses += 1,
            ')' => parentheses = parentheses.saturating_sub(1),
            '[' => brackets += 1,
            ']' => brackets = brackets.saturating_sub(1),
            _ => {}
        }
        cursor += character.len_utf8();
    }
    AtRuleSpan {
        prelude_end: css.len(),
        node_end: css.len(),
        terminator: Terminator::Eof,
    }
}

fn block_end(css: &str, start: usize) -> usize {
    let mut cursor = start;
    let mut depth = 0usize;
    while cursor < css.len() {
        let rest = &css[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(css, cursor) else {
                return css.len();
            };
            cursor = end;
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == '"' || character == '\'' {
            cursor = string_end(css, cursor);
            continue;
        }
        if character == '\\' {
            cursor += character.len_utf8();
            if let Some(escaped) = css[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
            continue;
        }
        match character {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return cursor + 1;
                }
            }
            _ => {}
        }
        cursor += character.len_utf8();
    }
    css.len()
}

fn file_is_ignored(css: &str) -> bool {
    let css = css.strip_prefix('\u{feff}').unwrap_or(css);
    if !css.starts_with("/*") {
        return false;
    }
    let Some(end) = block_comment_end(css, 0) else {
        return false;
    };
    let content = css[2..end - 2].trim_start();
    content
        .strip_prefix(IGNORE_FILE_COMMENT_DIRECTIVE)
        .is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(|character: char| character.is_ascii_whitespace())
        })
}

fn is_ignored_before(css: &str, start: usize) -> bool {
    let mut end = start;
    loop {
        let before = css[..end].trim_end();
        let Some(comment) = before.strip_suffix("*/") else {
            return false;
        };
        let Some(comment_start) = comment.rfind("/*") else {
            return false;
        };
        let content = &comment[comment_start + 2..];
        if content
            .trim_start()
            .strip_prefix(IGNORE_COMMENT_DIRECTIVE)
            .is_some_and(|rest| {
                rest.is_empty()
                    || rest.starts_with(|character: char| character.is_ascii_whitespace())
            })
        {
            return true;
        }
        // A chain of comments between the directive and the node still
        // attaches to the node; keep looking for the directive.
        end = comment_start;
    }
}

fn next_token(css: &str, counter: &mut usize) -> String {
    loop {
        // The trailing `-x` prevents one placeholder from being a prefix of
        // another (`dotfmt-tw-1` vs `dotfmt-tw-10`).
        let token = format!("dotfmt-tw-{counter}-x");
        *counter += 1;
        if !css.contains(&token) {
            return token;
        }
    }
}

/// Malva understands ordinary imports, but not Tailwind's `source()`, `theme()`
/// and `prefix()` options, nor long chains of trailing functions. Only mask the
/// imports that need it so plain `@import` formatting stays untouched.
fn import_needs_shield(prelude: &str) -> bool {
    let Some((target, after_target)) = import_target(prelude) else {
        // Unknown import syntax is left to malva so invalid imports produce a
        // real syntax diagnostic instead of being hidden by a placeholder.
        return false;
    };
    if is_tailwind_import_target(target) {
        return true;
    }
    if target.is_empty() {
        return false;
    }
    let rest = &prelude[after_target..];
    let (functions, tailwind_option) = top_level_functions(rest);
    tailwind_option || functions >= 2
}

fn is_tailwind_import_target(target: &str) -> bool {
    target == "tailwindcss" || target.starts_with("tailwindcss/")
}

fn import_target(prelude: &str) -> Option<(&str, usize)> {
    let cursor = skip_space_and_comments(prelude, 0);
    let rest = prelude.get(cursor..)?;
    if rest.starts_with(['"', '\'']) {
        let end = string_end(prelude, cursor);
        if end <= cursor + 1 || !prelude[cursor..end].ends_with(rest[..1].chars().next()?) {
            return None;
        }
        return Some((&prelude[cursor + 1..end - 1], end));
    }
    if rest
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("url("))
    {
        let mut depth = 1usize;
        let mut index = cursor + 4;
        while index < prelude.len() {
            let rest = &prelude[index..];
            if rest.starts_with("/*") {
                index = block_comment_end(prelude, index)?;
                continue;
            }
            let character = rest.chars().next()?;
            if character == '"' || character == '\'' {
                index = string_end(prelude, index);
                continue;
            }
            if character == '\\' {
                index += character.len_utf8();
                let escaped = prelude[index..].chars().next()?;
                index += escaped.len_utf8();
                continue;
            }
            match character {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let end = index + 1;
                        let inner = prelude[cursor + 4..index].trim();
                        let inner = inner
                            .strip_prefix(['"', '\''])
                            .and_then(|inner| inner.strip_suffix(['"', '\'']))
                            .unwrap_or(inner);
                        return Some((inner, end));
                    }
                }
                _ => {}
            }
            index += character.len_utf8();
        }
        return None;
    }
    None
}

fn skip_space_and_comments(text: &str, mut cursor: usize) -> usize {
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("/*") {
            cursor = match block_comment_end(text, cursor) {
                Some(end) => end,
                None => return text.len(),
            };
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character.is_whitespace() {
            cursor += character.len_utf8();
        } else {
            break;
        }
    }
    cursor
}

/// Count function calls at the top level of an import prelude and report
/// whether any Tailwind-specific option function is present.
fn top_level_functions(text: &str) -> (usize, bool) {
    let mut cursor = 0usize;
    let mut depth = 0usize;
    let mut functions = 0usize;
    let mut tailwind_option = false;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(text, cursor) else {
                break;
            };
            cursor = end;
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == '"' || character == '\'' {
            cursor = string_end(text, cursor);
            continue;
        }
        if character == '\\' {
            cursor += character.len_utf8();
            if let Some(escaped) = text[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
            continue;
        }
        if character.is_ascii_alphabetic() || character == '_' || character == '-' {
            let start = cursor;
            while cursor < text.len() {
                let character = text[cursor..].chars().next().expect("cursor is in bounds");
                if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                    cursor += character.len_utf8();
                } else {
                    break;
                }
            }
            if text[cursor..].starts_with('(') {
                if depth == 0 {
                    functions += 1;
                    let name = &text[start..cursor];
                    tailwind_option |= ["source", "theme", "prefix"]
                        .iter()
                        .any(|option| name.eq_ignore_ascii_case(option));
                }
                depth += 1;
                cursor += 1;
            }
            continue;
        }
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        cursor += character.len_utf8();
    }
    (functions, tailwind_option)
}

fn quoted_target(quotes: Quotes) -> Option<char> {
    match quotes {
        Quotes::AlwaysDouble | Quotes::PreferDouble => Some('"'),
        Quotes::AlwaysSingle | Quotes::PreferSingle => Some('\''),
    }
}

fn normalize_params(raw: &str, style: ParamStyle) -> String {
    match style {
        ParamStyle::Preserve => raw.trim().to_owned(),
        ParamStyle::Collapse => collapse_whitespace(raw, None),
    }
}

fn normalize_import(raw: &str, config: &Config) -> String {
    let quote = quoted_target(config.quotes).map(|target| (target, true));
    collapse_whitespace(raw, quote)
}

fn collapse_whitespace(raw: &str, quote: Option<(char, bool)>) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut cursor = 0usize;
    let mut pending_space = false;
    while cursor < raw.len() {
        let rest = &raw[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(raw, cursor) else {
                if pending_space && !output.is_empty() {
                    output.push(' ');
                }
                output.push_str(rest);
                break;
            };
            if pending_space && !output.is_empty() {
                output.push(' ');
            }
            pending_space = false;
            output.push_str(&raw[cursor..end]);
            cursor = end;
            continue;
        }
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == '"' || character == '\'' {
            if pending_space && !output.is_empty() {
                output.push(' ');
            }
            pending_space = false;
            let end = string_end(raw, cursor);
            let string = &raw[cursor..end];
            if let Some((target, _)) = quote {
                output.push_str(&convert_quote(string, target));
            } else {
                output.push_str(string);
            }
            cursor = end;
            continue;
        }
        if character == '\\' {
            if pending_space && !output.is_empty() {
                output.push(' ');
            }
            pending_space = false;
            output.push(character);
            cursor += character.len_utf8();
            if let Some(escaped) = raw[cursor..].chars().next() {
                output.push(escaped);
                cursor += escaped.len_utf8();
            }
            continue;
        }
        if character.is_whitespace() {
            pending_space = true;
            cursor += character.len_utf8();
            continue;
        }
        if pending_space && !output.is_empty() {
            output.push(' ');
        }
        pending_space = false;
        output.push(character);
        cursor += character.len_utf8();
    }
    output.trim_end().to_owned()
}

fn convert_quote(raw: &str, target: char) -> String {
    if raw.len() < 2 {
        return raw.to_owned();
    }
    let source = raw.chars().next().expect("string starts in bounds");
    if source == target || !raw.ends_with(source) {
        return raw.to_owned();
    }
    let content = &raw[source.len_utf8()..raw.len() - source.len_utf8()];
    let mut escaped = false;
    let mut has_target = false;
    for character in content.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if character == target {
            has_target = true;
            break;
        }
    }
    if has_target {
        return raw.to_owned();
    }
    let mut output = String::with_capacity(raw.len());
    output.push(target);
    output.push_str(content);
    output.push(target);
    output
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use dotfmt_tailwind::{Config as TailwindConfig, OrderTable, Sorter};

    use super::*;
    use crate::dialect::Dialect;

    fn config() -> Config {
        Config {
            tailwind_sorter: Some(Sorter::new(
                Arc::new(OrderTable::from_pairs([
                    ("m-2".to_owned(), Some(1)),
                    ("flex".to_owned(), Some(2)),
                    ("p-4".to_owned(), Some(3)),
                ])),
                TailwindConfig::default(),
            )),
            ..Config::default()
        }
    }

    fn run(input: &str, dialect: Dialect) -> String {
        crate::format::format(Path::new("style.css"), input, &config(), dialect).unwrap()
    }

    fn assert_idempotent(input: &str, expected: &str) {
        let once = run(input, Dialect::Tailwind);
        assert_eq!(once, expected, "input: {input}");
        assert_eq!(run(&once, Dialect::Tailwind), once, "not idempotent");
    }

    #[test]
    fn every_tailwind_import_option_is_preserved_and_idempotent() {
        for (input, expected) in [
            (
                "@import \"tailwindcss\" layer(theme) supports(display: flex) screen;",
                "@import \"tailwindcss\" layer(theme) supports(display: flex) screen;",
            ),
            (
                "@import \"tailwindcss\" source(none) layer(theme);",
                "@import \"tailwindcss\" source(none) layer(theme);",
            ),
            (
                "@import \"tailwindcss\" layer(theme) theme(inline);",
                "@import \"tailwindcss\" layer(theme) theme(inline);",
            ),
            (
                "@import 'tailwindcss/utilities.css' theme(inline) source(none) prefix(tw) layer(utilities);",
                "@import \"tailwindcss/utilities.css\" theme(inline) source(none) prefix(tw) layer(utilities);",
            ),
            (
                "@import   \"tailwindcss/theme.css\"   prefix(tw)   layer(theme);",
                "@import \"tailwindcss/theme.css\" prefix(tw) layer(theme);",
            ),
            (
                "@import \"tailwindcss\" prefix(tw);",
                "@import \"tailwindcss\" prefix(tw);",
            ),
            (
                "@import \"tailwindcss\" source(\"../src\") screen;",
                "@import \"tailwindcss\" source(\"../src\") screen;",
            ),
            (
                "@import \"tailwindcss\" layer(theme) supports(display: grid) source(none);",
                "@import \"tailwindcss\" layer(theme) supports(display: grid) source(none);",
            ),
            (
                "@import \"tailwindcss\" important;",
                "@import \"tailwindcss\" important;",
            ),
            (
                "@import url(\"https://fonts.example.invalid/css2?family=Inter:wght@400;700&display=swap\");",
                "@import url(\"https://fonts.example.invalid/css2?family=Inter:wght@400;700&display=swap\");",
            ),
        ] {
            let input = format!("{input}\n");
            let expected = format!("{expected}\n");
            assert_idempotent(&input, &expected);
        }
    }

    #[test]
    fn tailwind_v4_directives_keep_their_semantics() {
        let input = r#"@custom-variant dark (&:where(.dark,  .dark *));
@custom-variant any-hover {
  @media (any-hover: hover) {
    &:hover { @slot; }
  }
}
@theme reference inline default static { --color-x: oklch(0.5 0.1 200); }
@theme prefix(tw) { --color-brand: red; }
@theme { @keyframes pulse { from { opacity: 0; } to { opacity: 1; } } }
@utility content-auto { content-visibility: auto; }
@utility tab-* { tab-size: --value(integer); }
@utility -inset-* { inset: calc(var(--spacing) * -1 * --value(integer)); }
@utility scrollbar-hidden { &::-webkit-scrollbar { display: none; } }
@source inline("{hover:,focus:,}bg-red-{50,{100..900..100},950}");
@source not inline("bg-debug-*");
@plugin "@tailwindcss/typography" { prose: true; }
@plugin "./plugins/theme.js" { prefix: "tw"; }
@config "../tailwind.config.js";
@reference "./app.css";
@variant hover { .link { color: red; } }
@variant hover,  focus;
"#;
        let once = run(input, Dialect::Tailwind);
        for needle in [
            "@custom-variant dark (&:where(.dark, .dark *));",
            "@custom-variant any-hover {",
            "@theme reference inline default static {",
            "@theme prefix(tw) {",
            "@keyframes pulse {",
            "@utility content-auto {",
            "@utility tab-* {",
            "@utility -inset-* {",
            "@source inline(\"{hover:,focus:,}bg-red-{50,{100..900..100},950}\");",
            "@source not inline(\"bg-debug-*\");",
            "@plugin \"@tailwindcss/typography\" {",
            "@plugin \"./plugins/theme.js\" {",
            "@config \"../tailwind.config.js\";",
            "@reference \"./app.css\";",
            "@variant hover {",
            "@variant hover, focus;",
        ] {
            assert!(once.contains(needle), "missing {needle:?} in:\n{once}");
        }
        assert_eq!(run(&once, Dialect::Tailwind), once, "not idempotent");
    }

    #[test]
    fn ordinary_imports_are_left_to_malva_while_tailwind_imports_are_shielded() {
        let input = "@import url( \"font.woff2\" );\n@import \"tailwindcss\";\n";
        let output = run(input, Dialect::Tailwind);
        assert!(output.contains("@import url(\"font.woff2\");"), "{output}");
        assert!(output.contains("@import \"tailwindcss\";"), "{output}");
        assert_eq!(run(&output, Dialect::Tailwind), output, "not idempotent");
    }

    #[test]
    fn at_signs_inside_values_and_urls_are_not_shielded() {
        let input = "a{background:url(mailto:user@theme.com);--utility:@apply p-4 m-2;}\n";
        let output = run(input, Dialect::Tailwind);
        assert!(output.contains("url(mailto:user@theme.com)"), "{output}");
        assert!(output.contains("--utility: @apply p-4 m-2;"), "{output}");
        assert_eq!(run(&output, Dialect::Tailwind), output, "not idempotent");

        let data_url = "a{background:url(data:text/plain;user@theme.com);}\n";
        let output = run(data_url, Dialect::Tailwind);
        assert!(
            output.contains("url(data:text/plain;user@theme.com)"),
            "{output}"
        );
        assert_eq!(run(&output, Dialect::Tailwind), output, "not idempotent");
    }

    #[test]
    fn an_import_at_end_of_file_gets_a_semicolon() {
        assert_idempotent(
            "@import \"tailwindcss\" source(none)\n",
            "@import \"tailwindcss\" source(none);\n",
        );
        assert_idempotent("@import \"tailwindcss\"\n", "@import \"tailwindcss\";\n");
    }

    #[test]
    fn a_file_level_ignore_skips_the_shield_entirely() {
        let input = "/* prettier-ignore-file */\n@import \"tailwindcss\" source(none)\n";
        let output = run(input, Dialect::Tailwind);
        assert_eq!(output, input);
        assert_eq!(run(&output, Dialect::Tailwind), output, "not idempotent");
    }

    #[test]
    fn malformed_tailwind_preludes_are_reported_as_syntax_errors() {
        for input in [
            "@import \"tailwindcss\" source(none;\n",
            "@import;\n",
            "@import ;\n",
        ] {
            let error =
                crate::format::format(Path::new("style.css"), input, &config(), Dialect::Tailwind)
                    .expect_err("malformed prelude must not be shielded away");
            assert_eq!(
                error.kind,
                dotfmt_core::diagnostic::DiagnosticKind::Syntax,
                "{error:?}"
            );
        }
    }

    #[test]
    fn legacy_tailwind_directives_are_normalized() {
        assert_idempotent(
            "@tailwind   base;\n@tailwind   utilities;\n",
            "@tailwind base;\n@tailwind utilities;\n",
        );
    }

    #[test]
    fn comments_and_strings_are_not_shielded() {
        let input = "/* @theme { --x: 1; } */\n.a { content: \"@import \\\"tailwindcss\\\";\"; }\n";
        let output = run(input, Dialect::Tailwind);
        assert!(output.contains("/* @theme { --x: 1; } */"));
        assert!(output.contains("content: \"@import \\\"tailwindcss\\\";\""));
        assert_eq!(run(&output, Dialect::Tailwind), output);
    }

    #[test]
    fn prettier_ignore_protects_tailwind_at_rules_byte_for_byte() {
        let input = r#"/* prettier-ignore */
@import "tailwindcss"   source(none)    layer(theme);
/* prettier-ignore */
@theme{--color-raw:oklch(0.5  0.1 200);}
/* prettier-ignore */
@utility tab-*{tab-size:--value(integer);}
"#;
        let output = run(input, Dialect::Tailwind);
        assert!(output.contains("@import \"tailwindcss\"   source(none)    layer(theme);"));
        assert!(output.contains("@theme{--color-raw:oklch(0.5  0.1 200);}"));
        assert!(output.contains("@utility tab-*{tab-size:--value(integer);}"));
        assert_eq!(run(&output, Dialect::Tailwind), output);
    }

    #[test]
    fn apply_comments_important_and_tilde_strings_are_post_processed() {
        assert_idempotent(
            ".a { @apply p-4 /* keep */ m-2 flex; }\n",
            ".a {\n  @apply /* keep */ m-2 flex p-4;\n}\n",
        );
        assert_idempotent(
            ".a { @apply p-4 m-2 !important; }\n",
            ".a {\n  @apply m-2 p-4 !important;\n}\n",
        );
        assert_idempotent(
            ".a { @apply ~\"p-4 m-2\"; }\n",
            ".a {\n  @apply ~\"m-2 p-4\";\n}\n",
        );
        assert_idempotent(
            ".a { @apply --button-base; }\n",
            ".a {\n  @apply --button-base;\n}\n",
        );
        assert_idempotent(
            ".a { @apply p-4\n  /* note */\n  m-2; }\n",
            ".a {\n  @apply /* note */ m-2 p-4;\n}\n",
        );
    }

    #[test]
    fn preserve_whitespace_keeps_apply_separators_by_position() {
        let mut config = config();
        config.tailwind.preserve_whitespace = true;
        let input = ".a { @apply p-4   m-2\t\tflex\n    m-2; }\n";
        let once = crate::format::format(Path::new("style.css"), input, &config, Dialect::Tailwind)
            .unwrap();
        assert_eq!(once, ".a {\n  @apply m-2\t\tflex\n    p-4;\n}\n");
        let twice =
            crate::format::format(Path::new("style.css"), &once, &config, Dialect::Tailwind)
                .unwrap();
        assert_eq!(once, twice, "not idempotent");
    }

    #[test]
    fn preserve_whitespace_sorts_prefixed_classes_without_collapsing_runs() {
        let sorter = Sorter::new(
            Arc::new(OrderTable::from_pairs([
                ("tw:m-2".to_owned(), Some(1)),
                ("tw:flex".to_owned(), Some(2)),
                ("tw:p-4".to_owned(), Some(3)),
            ])),
            TailwindConfig::default(),
        );
        let mut config = Config {
            tailwind_sorter: Some(sorter),
            ..Config::default()
        };
        config.tailwind.preserve_whitespace = true;
        let input = ".a { @apply tw:p-4   tw:m-2  tw:flex; }\n";
        let once = crate::format::format(Path::new("style.css"), input, &config, Dialect::Tailwind)
            .unwrap();
        assert_eq!(once, ".a {\n  @apply tw:m-2   tw:flex  tw:p-4;\n}\n");
        let twice =
            crate::format::format(Path::new("style.css"), &once, &config, Dialect::Tailwind)
                .unwrap();
        assert_eq!(once, twice, "not idempotent");
    }

    #[test]
    fn preserve_whitespace_works_with_plain_css_dialect() {
        let mut config = config();
        config.tailwind.preserve_whitespace = true;
        let input = ".a { @apply p-4   m-2\t\tflex; }\n";
        let once =
            crate::format::format(Path::new("style.css"), input, &config, Dialect::Css).unwrap();
        assert_eq!(once, ".a {\n  @apply m-2   flex\t\tp-4;\n}\n");
        let twice =
            crate::format::format(Path::new("style.css"), &once, &config, Dialect::Css).unwrap();
        assert_eq!(once, twice, "not idempotent");
    }

    #[test]
    fn apply_normalization_survives_tailwind_being_off() {
        let mut off = config();
        off.tailwind.mode = dotfmt_tailwind::Mode::Off;
        let output = crate::format::format(
            Path::new("style.css"),
            "a{@apply p-4 /* keep */ m-2;}\n",
            &off,
            Dialect::Css,
        )
        .unwrap();
        assert_eq!(output, "a {\n  @apply p-4 /* keep */ m-2;\n}\n");
    }

    #[test]
    fn auto_detection_only_turns_css_into_tailwind() {
        let input = "@import \"tailwindcss/theme.css\" layer(theme) supports(display: flex) screen prefix(tw);\n.a { @apply p-4 m-2; }\n";
        let auto = run(input, Dialect::Css);
        assert!(auto.contains("@apply m-2 p-4;"));
        let mut explicit = config();
        explicit.dialect = Dialect::Css;
        assert!(
            crate::format::format(Path::new("style.css"), input, &explicit, Dialect::Css).is_err()
        );
    }
}
