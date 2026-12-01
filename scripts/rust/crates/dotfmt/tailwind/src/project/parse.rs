//! A small, tolerant CSS scanner for the Tailwind directives that matter to
//! the native engine. It never evaluates JavaScript and deliberately ignores
//! anything it does not understand.

use crate::project::{CustomVariant, ThemeModel, ThemeVariable, UtilityDefinition};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectiveReference {
    pub specifier: String,
    /// Everything after the specifier, e.g. `layer(theme) prefix(tw)`.
    pub options: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedStylesheet {
    pub model: ThemeModel,
    pub imports: Vec<DirectiveReference>,
    pub references: Vec<DirectiveReference>,
    pub plugins: Vec<DirectiveReference>,
    pub configs: Vec<DirectiveReference>,
    pub sources: Vec<DirectiveReference>,
    pub has_tailwind_import: bool,
    pub has_v3_marker: bool,
    pub has_v4_marker: bool,
    /// Non-fatal parser findings, such as an invalid class prefix. The
    /// project layer merges these into discovery warnings.
    pub warnings: Vec<String>,
}

/// Parse a stylesheet using an already detected Tailwind major version.
///
/// Passing `None` detects the version from strong Tailwind markers alone.
pub fn parse(text: &str, version: Option<u32>) -> ThemeModel {
    parse_with_metadata(text, version).model
}

/// Parse a stylesheet and retain directive metadata for discovery/warnings.
pub fn parse_with_metadata(text: &str, version: Option<u32>) -> ParsedStylesheet {
    let mut parsed = ParsedStylesheet::default();
    let rules = scan_at_rules(text);

    for rule in &rules {
        let name = rule.name.to_ascii_lowercase();
        match name.as_str() {
            "import" => {
                let Some(reference) = directive_reference(rule.prelude) else {
                    continue;
                };
                if is_tailwind_specifier(&reference.specifier) {
                    parsed.has_tailwind_import = true;
                    apply_import_options(
                        &mut parsed.model,
                        &reference.options,
                        import_sets_prefix(&reference.specifier),
                        &mut parsed.warnings,
                    );
                }
                parsed.imports.push(reference);
            }
            "reference" => {
                if let Some(reference) = directive_reference(rule.prelude) {
                    parsed.references.push(reference);
                }
                parsed.has_v4_marker = true;
            }
            "plugin" => {
                if let Some(reference) = directive_reference(rule.prelude) {
                    parsed.plugins.push(reference);
                }
                parsed.has_v4_marker = true;
            }
            "config" => {
                if let Some(reference) = directive_reference(rule.prelude) {
                    parsed.configs.push(reference);
                }
                parsed.has_v4_marker = true;
            }
            "source" => {
                if let Some(reference) = directive_reference(rule.prelude) {
                    parsed.sources.push(reference);
                }
                parsed.has_v4_marker = true;
            }
            "media" => {
                if let Some(body) = rule.body {
                    let (media_prefix, media_important) =
                        media_options(rule.prelude, &mut parsed.warnings);
                    if media_important {
                        parsed.model.important = true;
                        parsed.has_v4_marker = true;
                    }
                    if media_prefix.is_some() {
                        parsed.has_v4_marker = true;
                    }
                    // Tailwind's `@media prefix(...)`/`@media important`
                    // wrappers rewrite nested `@theme` blocks. Plain media
                    // queries do not contribute project theme.
                    if media_prefix.is_some() || media_important {
                        for nested in scan_at_rules(body) {
                            if nested.name.eq_ignore_ascii_case("theme") {
                                parsed.has_v4_marker = true;
                                parse_theme(
                                    &nested,
                                    &mut parsed.model,
                                    &mut parsed.warnings,
                                    media_prefix.as_deref(),
                                );
                            }
                        }
                    }
                }
            }
            "theme" => {
                parsed.has_v4_marker = true;
                parse_theme(rule, &mut parsed.model, &mut parsed.warnings, None);
            }
            "utility" => {
                parsed.has_v4_marker = true;
                parse_utility(rule, &mut parsed.model);
            }
            "custom-variant" => {
                parsed.has_v4_marker = true;
                parse_custom_variant(rule, &mut parsed.model);
            }
            "variant" => {
                parsed.has_v4_marker = true;
            }
            "tailwind" => {
                parsed.has_v3_marker = true;
            }
            _ => {}
        }
    }

    parsed.model.version = version.or(if parsed.has_tailwind_import || parsed.has_v4_marker {
        Some(4)
    } else if parsed.has_v3_marker {
        Some(3)
    } else {
        None
    });
    parsed
}

/// Cheap marker used by the project scanner.
pub fn has_tailwind_import(text: &str) -> bool {
    scan_at_rules(text).iter().any(|rule| {
        rule.name.eq_ignore_ascii_case("import")
            && directive_reference(rule.prelude)
                .is_some_and(|reference| is_tailwind_specifier(&reference.specifier))
    })
}

fn is_tailwind_specifier(specifier: &str) -> bool {
    specifier == "tailwindcss" || specifier.starts_with("tailwindcss/")
}

/// Tailwind honors `prefix(...)` only on the main entry and its theme file.
/// `@import "tailwindcss/utilities.css" prefix(tw)` must not enable a prefix.
fn import_sets_prefix(specifier: &str) -> bool {
    matches!(
        specifier,
        "tailwindcss" | "tailwindcss/index.css" | "tailwindcss/theme.css"
    )
}

fn prefix_value(word: &str) -> Option<&str> {
    word.strip_prefix("prefix(")
        .and_then(|rest| rest.strip_suffix(')'))
}

fn is_valid_prefix(prefix: &str) -> bool {
    !prefix.is_empty() && prefix.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn record_prefix(model: &mut ThemeModel, prefix: &str, warnings: &mut Vec<String>) {
    if is_valid_prefix(prefix) {
        model.prefix = Some(prefix.to_owned());
    } else {
        warnings.push(format!(
            "invalid Tailwind prefix `{prefix}`; prefixes must be lowercase ASCII letters (a-z)"
        ));
    }
}

fn apply_import_options(
    model: &mut ThemeModel,
    options: &str,
    sets_prefix: bool,
    warnings: &mut Vec<String>,
) {
    for word in strip_comments(options).split_whitespace() {
        if let Some(prefix) = prefix_value(word)
            && sets_prefix
        {
            record_prefix(model, prefix, warnings);
        }
        if word.eq_ignore_ascii_case("important") {
            model.important = true;
        }
    }
}

fn media_options(prelude: &str, warnings: &mut Vec<String>) -> (Option<String>, bool) {
    let mut prefix = None;
    let mut important = false;
    for word in strip_comments(prelude).split_whitespace() {
        if let Some(value) = prefix_value(word) {
            if is_valid_prefix(value) {
                prefix = Some(value.to_owned());
            } else {
                warnings.push(format!(
                    "invalid Tailwind prefix `{value}`; prefixes must be lowercase ASCII letters (a-z)"
                ));
            }
        } else if word.eq_ignore_ascii_case("important") {
            important = true;
        }
    }
    (prefix, important)
}

fn parse_theme(
    rule: &AtRule<'_>,
    model: &mut ThemeModel,
    warnings: &mut Vec<String>,
    media_prefix: Option<&str>,
) {
    let (options, own_prefix) = theme_options(rule.prelude, warnings);
    if let Some(prefix) = media_prefix {
        model.prefix = Some(prefix.to_owned());
    } else if let Some(prefix) = own_prefix {
        model.prefix = Some(prefix);
    }
    let Some(body) = rule.body else {
        return;
    };
    for (name, value) in declarations(body) {
        if !name.starts_with("--") {
            continue;
        }
        model.theme.push(ThemeVariable {
            name,
            value,
            options: options.clone(),
        });
    }
}

fn theme_options(prelude: &str, warnings: &mut Vec<String>) -> (Vec<String>, Option<String>) {
    let mut options = Vec::new();
    let mut prefix = None;
    for word in strip_comments(prelude).split_whitespace() {
        let lower = word.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "reference" | "inline" | "default" | "static"
        ) {
            options.push(lower);
        } else if let Some(value) = prefix_value(word) {
            if is_valid_prefix(value) {
                options.push(word.to_owned());
                prefix = Some(value.to_owned());
            } else {
                warnings.push(format!(
                    "invalid Tailwind prefix `{value}`; prefixes must be lowercase ASCII letters (a-z)"
                ));
            }
        }
    }
    (options, prefix)
}

fn parse_utility(rule: &AtRule<'_>, model: &mut ThemeModel) {
    let name = strip_comments(rule.prelude).trim().to_owned();
    if name.is_empty() {
        return;
    }
    let body = rule.body.unwrap_or_default().to_owned();
    let declarations = declarations(&body);
    model.utilities.push(UtilityDefinition {
        name,
        declarations,
        body,
    });
}

fn parse_custom_variant(rule: &AtRule<'_>, model: &mut ThemeModel) {
    let prelude = strip_comments(rule.prelude);
    let prelude = prelude.trim();
    if prelude.is_empty() {
        return;
    }
    let (name, rest) = split_name(prelude);
    if name.is_empty() {
        return;
    }
    if let Some(body) = rule.body {
        model.variants.push(CustomVariant {
            name: name.to_owned(),
            selector: None,
            body: Some(body.trim().to_owned()),
        });
    } else {
        model.variants.push(CustomVariant {
            name: name.to_owned(),
            selector: (!rest.is_empty()).then(|| rest.to_owned()),
            body: None,
        });
    }
}

fn split_name(prelude: &str) -> (&str, &str) {
    let end = prelude
        .find(|character: char| character.is_whitespace() || character == '(')
        .unwrap_or(prelude.len());
    let rest = prelude[end..].trim();
    (&prelude[..end], rest)
}

#[derive(Clone, Debug)]
struct AtRule<'a> {
    name: &'a str,
    prelude: &'a str,
    /// Contents between the braces, when the at-rule has a block.
    body: Option<&'a str>,
}

fn scan_at_rules(text: &str) -> Vec<AtRule<'_>> {
    let mut rules = Vec::new();
    let mut index = 0;
    while index < text.len() {
        index = skip_whitespace_and_comments(text, index);
        if index >= text.len() {
            break;
        }
        let byte = text.as_bytes()[index];
        if byte == b'/' && text.as_bytes().get(index + 1) == Some(&b'*') {
            index = skip_comment(text, index);
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            index = string_end(text, index);
            continue;
        }
        if byte != b'@' {
            index = next_char(text, index);
            continue;
        }

        let name_start = index + 1;
        let name_end = identifier_end(text, name_start);
        if name_end == name_start {
            index += 1;
            continue;
        }
        let name = &text[name_start..name_end];
        match scan_prelude(text, name_end) {
            PreludeEnd::Block(open) => {
                let close = find_matching_brace(text, open).unwrap_or(text.len());
                rules.push(AtRule {
                    name,
                    prelude: &text[name_end..open],
                    body: Some(&text[open + 1..close]),
                });
                index = if close < text.len() {
                    close + 1
                } else {
                    text.len()
                };
            }
            PreludeEnd::Statement(end) => {
                rules.push(AtRule {
                    name,
                    prelude: &text[name_end..end],
                    body: None,
                });
                index = end.saturating_add(1);
            }
            PreludeEnd::End(end) => {
                rules.push(AtRule {
                    name,
                    prelude: &text[name_end..end],
                    body: None,
                });
                index = if end > index {
                    end
                } else {
                    next_char(text, index)
                };
            }
        }
    }
    rules
}

#[derive(Clone, Copy, Debug)]
enum PreludeEnd {
    Block(usize),
    Statement(usize),
    End(usize),
}

fn scan_prelude(text: &str, start: usize) -> PreludeEnd {
    let mut index = start;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if byte == b'/' && text.as_bytes().get(index + 1) == Some(&b'*') {
            index = skip_comment(text, index);
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            index = string_end(text, index);
            continue;
        }
        if byte == b'\\' {
            index = next_char(text, next_char(text, index));
            continue;
        }
        match byte {
            b'(' => parentheses += 1,
            b')' => parentheses = parentheses.saturating_sub(1),
            b'[' => brackets += 1,
            b']' => brackets = brackets.saturating_sub(1),
            b'{' if parentheses == 0 && brackets == 0 => return PreludeEnd::Block(index),
            b';' if parentheses == 0 && brackets == 0 => {
                return PreludeEnd::Statement(index);
            }
            b'}' if parentheses == 0 && brackets == 0 => return PreludeEnd::End(index),
            _ => {}
        }
        index = next_char(text, index);
    }
    PreludeEnd::End(text.len())
}

fn find_matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut index = open + 1;
    let mut depth = 1usize;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if byte == b'/' && text.as_bytes().get(index + 1) == Some(&b'*') {
            index = skip_comment(text, index);
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            index = string_end(text, index);
            continue;
        }
        if byte == b'\\' {
            index = next_char(text, next_char(text, index));
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index = next_char(text, index);
    }
    None
}

fn declarations(body: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut index = 0;
    while index < body.len() {
        index = skip_whitespace_and_comments(body, index);
        if index >= body.len() {
            break;
        }
        match body.as_bytes()[index] {
            b'@' => {
                index = skip_at_rule(body, index);
                continue;
            }
            b'{' => {
                index = find_matching_brace(body, index)
                    .map_or(body.len(), |close| close.saturating_add(1));
                continue;
            }
            b'}' => {
                index += 1;
                continue;
            }
            _ => {}
        }

        let start = index;
        match scan_declaration(body, index) {
            DeclarationEnd::Statement(end) => {
                if let Some((name, value)) = split_declaration(&body[start..end]) {
                    result.push((name.trim().to_owned(), value.trim().to_owned()));
                }
                index = end.saturating_add(1);
            }
            DeclarationEnd::Nested(open) => {
                index = find_matching_brace(body, open)
                    .map_or(body.len(), |close| close.saturating_add(1));
            }
            DeclarationEnd::Close(end) => {
                if let Some((name, value)) = split_declaration(&body[start..end]) {
                    result.push((name.trim().to_owned(), value.trim().to_owned()));
                }
                index = if end > index { end } else { index + 1 };
            }
            DeclarationEnd::End(end) => {
                if let Some((name, value)) = split_declaration(&body[start..end]) {
                    result.push((name.trim().to_owned(), value.trim().to_owned()));
                }
                index = if end > index { end } else { index + 1 };
            }
        }
    }
    result.retain(|(name, value)| !name.is_empty() && !value.is_empty());
    result
}

#[derive(Clone, Copy, Debug)]
enum DeclarationEnd {
    Statement(usize),
    Nested(usize),
    Close(usize),
    End(usize),
}

fn scan_declaration(body: &str, start: usize) -> DeclarationEnd {
    let mut index = start;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    while index < body.len() {
        let byte = body.as_bytes()[index];
        if byte == b'/' && body.as_bytes().get(index + 1) == Some(&b'*') {
            index = skip_comment(body, index);
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            index = string_end(body, index);
            continue;
        }
        if byte == b'\\' {
            index = next_char(body, next_char(body, index));
            continue;
        }
        match byte {
            b'(' => parentheses += 1,
            b')' => parentheses = parentheses.saturating_sub(1),
            b'[' => brackets += 1,
            b']' => brackets = brackets.saturating_sub(1),
            b';' if parentheses == 0 && brackets == 0 => {
                return DeclarationEnd::Statement(index);
            }
            b'{' if parentheses == 0 && brackets == 0 => {
                return DeclarationEnd::Nested(index);
            }
            b'}' if parentheses == 0 && brackets == 0 => {
                return DeclarationEnd::Close(index);
            }
            _ => {}
        }
        index = next_char(body, index);
    }
    DeclarationEnd::End(body.len())
}

fn split_declaration(declaration: &str) -> Option<(String, String)> {
    let mut index = 0;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    while index < declaration.len() {
        let byte = declaration.as_bytes()[index];
        if byte == b'/' && declaration.as_bytes().get(index + 1) == Some(&b'*') {
            index = skip_comment(declaration, index);
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            index = string_end(declaration, index);
            continue;
        }
        if byte == b'\\' {
            index = next_char(declaration, next_char(declaration, index));
            continue;
        }
        match byte {
            b'(' => parentheses += 1,
            b')' => parentheses = parentheses.saturating_sub(1),
            b'[' => brackets += 1,
            b']' => brackets = brackets.saturating_sub(1),
            b':' if parentheses == 0 && brackets == 0 => {
                return Some((
                    declaration[..index].to_owned(),
                    declaration[index + 1..].to_owned(),
                ));
            }
            _ => {}
        }
        index = next_char(declaration, index);
    }
    None
}

fn skip_at_rule(body: &str, index: usize) -> usize {
    let name_start = index + 1;
    let name_end = identifier_end(body, name_start);
    if name_end == name_start {
        return next_char(body, index);
    }
    match scan_prelude(body, name_end) {
        PreludeEnd::Block(open) => {
            find_matching_brace(body, open).map_or(body.len(), |close| close.saturating_add(1))
        }
        PreludeEnd::Statement(end) => end.saturating_add(1),
        PreludeEnd::End(end) => {
            if end > index {
                end
            } else {
                next_char(body, index)
            }
        }
    }
}

fn directive_reference(prelude: &str) -> Option<DirectiveReference> {
    let cleaned = strip_comments(prelude);
    let text = cleaned.trim();
    if text.is_empty() {
        return None;
    }
    let (specifier, consumed) = if let Some(rest) = strip_prefix_ignore_ascii_case(text, "url(") {
        let offset = text.len() - rest.len();
        let inner_start = skip_whitespace(rest, 0);
        let inner = &rest[inner_start..];
        if inner.starts_with(['\'', '"']) {
            let (value, end) = quoted_value(inner, 0)?;
            let after = &inner[end..];
            let close = after.find(')')?;
            (value, offset + inner_start + end + close + 1)
        } else {
            let close = inner.find(')')?;
            (
                inner[..close].trim().to_owned(),
                offset + inner_start + close + 1,
            )
        }
    } else if text.starts_with(['\'', '"']) {
        quoted_value(text, 0)?
    } else {
        let end = text
            .find(|character: char| character.is_whitespace())
            .unwrap_or(text.len());
        (text[..end].to_owned(), end)
    };
    let options = text.get(consumed..).unwrap_or_default().trim().to_owned();
    Some(DirectiveReference {
        specifier: unescape_css(&specifier),
        options,
    })
}

fn quoted_value(text: &str, start: usize) -> Option<(String, usize)> {
    let quote = *text.as_bytes().get(start)?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let mut index = start + 1;
    let mut value = String::new();
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if byte == b'\\' {
            let end = next_char(text, index);
            value.push_str(&text[index..end]);
            index = end;
            continue;
        }
        if byte == quote {
            return Some((value, index + 1));
        }
        let end = next_char(text, index);
        value.push_str(&text[index..end]);
        index = end;
    }
    Some((value, text.len()))
}

fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        .then(|| &text[prefix.len()..])
}

fn unescape_css(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\\' {
            result.push(character);
            continue;
        }
        let Some(next) = chars.next() else {
            break;
        };
        if next.is_ascii_hexdigit() {
            let mut hex = String::from(next);
            while hex.len() < 6 {
                let Some(next) = chars.peek().copied() else {
                    break;
                };
                if !next.is_ascii_hexdigit() {
                    break;
                }
                hex.push(next);
                chars.next();
            }
            if let Some(character) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                result.push(character);
            }
            if chars
                .peek()
                .is_some_and(|character| character.is_whitespace())
            {
                chars.next();
            }
        } else if next != '\n' && next != '\r' {
            result.push(next);
        }
    }
    result
}

fn strip_comments(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if byte == b'/' && text.as_bytes().get(index + 1) == Some(&b'*') {
            index = skip_comment(text, index);
            result.push(' ');
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            let end = string_end(text, index);
            result.push_str(&text[index..end]);
            index = end;
            continue;
        }
        let end = next_char(text, index);
        result.push_str(&text[index..end]);
        index = end;
    }
    result
}

fn skip_whitespace_and_comments(text: &str, mut index: usize) -> usize {
    loop {
        index = skip_whitespace(text, index);
        if index < text.len()
            && text.as_bytes()[index] == b'/'
            && text.as_bytes().get(index + 1) == Some(&b'*')
        {
            index = skip_comment(text, index);
            continue;
        }
        return index;
    }
}

fn skip_whitespace(text: &str, mut index: usize) -> usize {
    while index < text.len() {
        let Some(character) = text[index..].chars().next() else {
            break;
        };
        if !character.is_whitespace() {
            break;
        }
        index += character.len_utf8();
    }
    index
}

fn skip_comment(text: &str, start: usize) -> usize {
    text[start + 2..]
        .find("*/")
        .map_or(text.len(), |offset| start + 2 + offset + 2)
}

fn string_end(text: &str, start: usize) -> usize {
    let quote = text.as_bytes()[start];
    let mut index = start + 1;
    while index < text.len() {
        let byte = text.as_bytes()[index];
        if byte == b'\\' {
            index = next_char(text, next_char(text, index));
            continue;
        }
        if byte == quote {
            return index + 1;
        }
        if byte == b'\n' || byte == b'\r' {
            return index;
        }
        index = next_char(text, index);
    }
    text.len()
}

fn identifier_end(text: &str, mut index: usize) -> usize {
    while index < text.len() {
        let Some(character) = text[index..].chars().next() else {
            break;
        };
        if character == '\\' {
            index = next_char(text, next_char(text, index));
            continue;
        }
        if character.is_ascii_alphanumeric()
            || character == '-'
            || character == '_'
            || !character.is_ascii()
        {
            index += character.len_utf8();
        } else {
            break;
        }
    }
    index
}

fn next_char(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map_or(text.len(), |character| index + character.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_theme_options_variables_and_resets() {
        let model = parse(
            r#"
@theme inline static prefix(tw) {
  --color-brand: oklch(0.5 0.2 30);
  --color-*: initial;
  --*: initial;
  --spacing: 0.25rem;
}
@theme reference {
  --font-sans: var(--font-body);
  --color-brand: blue;
  @keyframes spin { to { transform: rotate(1turn); } }
}
"#,
            Some(4),
        );
        assert_eq!(model.prefix.as_deref(), Some("tw"));
        assert!(model.theme.iter().any(|variable| {
            variable.name == "--color-brand"
                && variable.value == "oklch(0.5 0.2 30)"
                && variable.options.iter().any(|option| option == "inline")
                && variable.options.iter().any(|option| option == "static")
                && variable.options.iter().any(|option| option == "prefix(tw)")
        }));
        assert!(
            model
                .theme
                .iter()
                .any(|variable| variable.name == "--color-*" && variable.value == "initial")
        );
        assert!(
            model
                .theme
                .iter()
                .any(|variable| variable.name == "--*" && variable.value == "initial")
        );
        assert_eq!(
            model
                .theme
                .iter()
                .filter(|variable| variable.name == "--color-brand")
                .count(),
            2
        );
        assert!(
            !model
                .utilities
                .iter()
                .any(|utility| utility.name.contains("keyframes"))
        );
    }

    #[test]
    fn parses_static_functional_and_negative_utilities() {
        let model = parse(
            r#"
@utility tab-* {
  tab-size: --value(integer);
  @apply mx-2 inline-flex;
  &:hover { color: red; }
}
@utility -inset-* { inset: calc(var(--spacing) * -1); }
@utility a/b { content: "a"; }
"#,
            Some(4),
        );
        assert_eq!(model.utilities.len(), 3);
        let tab = &model.utilities[0];
        assert_eq!(tab.name, "tab-*");
        assert_eq!(
            tab.declarations,
            vec![("tab-size".to_owned(), "--value(integer)".to_owned())]
        );
        assert!(tab.body.contains("@apply mx-2 inline-flex"));
        assert!(tab.body.contains("&:hover"));
        assert_eq!(model.utilities[1].name, "-inset-*");
        assert_eq!(model.utilities[2].name, "a/b");
    }

    #[test]
    fn parses_custom_variants_shorthand_and_block() {
        let model = parse(
            r#"
@custom-variant dark (&:is(.dark *));
@custom-variant pointer-coarse {
  @media (pointer: coarse) { @slot; }
}
"#,
            Some(4),
        );
        assert_eq!(
            model.variants[0],
            CustomVariant {
                name: "dark".to_owned(),
                selector: Some("(&:is(.dark *))".to_owned()),
                body: None,
            }
        );
        assert_eq!(model.variants[1].name, "pointer-coarse");
        assert!(model.variants[1].selector.is_none());
        assert!(
            model.variants[1]
                .body
                .as_deref()
                .is_some_and(|body| body.contains("@media"))
        );
    }

    #[test]
    fn scanner_ignores_comments_strings_and_nested_braces() {
        let parsed = parse_with_metadata(
            r#"
/* @theme { --color-nope: red; } */
.foo { content: "@utility nope { color: red; }"; }
@utility real {
  color: red; /* } */
  content: "}";
  @media (min-width: 1px) { color: blue; }
}
@import "tailwindcss/theme.css" layer(theme) prefix(tw);
@import "./missing.css";
@import "tailwindcss" important;
"#,
            None,
        );
        assert_eq!(parsed.model.utilities.len(), 1);
        assert_eq!(parsed.model.utilities[0].name, "real");
        assert_eq!(parsed.model.prefix.as_deref(), Some("tw"));
        assert!(parsed.model.important);
        assert!(parsed.has_tailwind_import);
        assert_eq!(parsed.model.version, Some(4));
        assert_eq!(parsed.imports.len(), 3);
        assert_eq!(parsed.imports[1].specifier, "./missing.css");
    }

    #[test]
    fn detects_v3_only_without_v4_markers() {
        let v3 = parse_with_metadata("@tailwind base;\n@tailwind utilities;\n", None);
        assert!(v3.has_v3_marker);
        assert!(!v3.has_v4_marker);
        assert_eq!(v3.model.version, Some(3));

        let v4 = parse_with_metadata("@tailwind base;\n@theme { --color-x: red; }\n", None);
        assert_eq!(v4.model.version, Some(4));

        let package_override = parse_with_metadata("@import \"tailwindcss\";", Some(3));
        assert_eq!(package_override.model.version, Some(3));
    }

    #[test]
    fn prefix_is_honored_only_on_main_and_theme_imports() {
        for specifier in [
            "tailwindcss",
            "tailwindcss/index.css",
            "tailwindcss/theme.css",
        ] {
            let parsed =
                parse_with_metadata(&format!("@import \"{specifier}\" prefix(tw);"), Some(4));
            assert_eq!(parsed.model.prefix.as_deref(), Some("tw"), "{specifier}");
        }
        for specifier in ["tailwindcss/utilities.css", "tailwindcss/preflight.css"] {
            let parsed =
                parse_with_metadata(&format!("@import \"{specifier}\" prefix(tw);"), Some(4));
            assert_eq!(parsed.model.prefix, None, "{specifier}");
        }
        let parsed = parse_with_metadata(
            r#"
@import "tailwindcss/utilities.css" prefix(tw);
@import "tailwindcss/theme.css" prefix(xl);
"#,
            Some(4),
        );
        assert_eq!(parsed.model.prefix.as_deref(), Some("xl"));
    }

    #[test]
    fn media_prefix_applies_to_nested_theme_blocks() {
        let parsed = parse_with_metadata(
            r#"
@import "tailwindcss";
@media prefix(tw) {
  @theme {
    --color-brand-500: red;
  }
  @theme inline prefix(xl) {
    --color-other: blue;
  }
}
"#,
            Some(4),
        );
        assert_eq!(parsed.model.prefix.as_deref(), Some("tw"));
        assert!(parsed.has_v4_marker);
        assert!(
            parsed
                .model
                .theme
                .iter()
                .any(|variable| variable.name == "--color-brand-500")
        );
        assert!(
            parsed
                .model
                .theme
                .iter()
                .any(|variable| variable.name == "--color-other")
        );
    }

    #[test]
    fn invalid_prefixes_are_ignored_with_a_warning() {
        for css in [
            "@theme prefix(TW) { --color-x: red; }",
            "@theme prefix(tw-) { --color-x: red; }",
            "@theme prefix(\"tw\") { --color-x: red; }",
            "@import \"tailwindcss\" prefix(TW);",
            "@media prefix(TW) { @theme { --color-x: red; } }",
        ] {
            let parsed = parse_with_metadata(css, Some(4));
            assert_eq!(parsed.model.prefix, None, "{css}");
            assert!(
                parsed
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("invalid Tailwind prefix")),
                "{css}: {:?}",
                parsed.warnings
            );
        }
        let parsed = parse_with_metadata(
            "@theme prefix(tw) { --color-x: red; }\n@theme prefix(TW) { --color-y: blue; }",
            Some(4),
        );
        assert_eq!(parsed.model.prefix.as_deref(), Some("tw"));
        assert!(!parsed.warnings.is_empty());
    }

    #[test]
    fn records_plugin_config_reference_and_source_without_execution() {
        let parsed = parse_with_metadata(
            r#"
@import "tailwindcss";
@plugin "@tailwindcss/typography" { strategies: inherit; }
@config "./tailwind.config.js";
@source "../src/**/*.tsx";
@reference "./app.css";
"#,
            Some(4),
        );
        assert_eq!(parsed.plugins[0].specifier, "@tailwindcss/typography");
        assert_eq!(parsed.configs[0].specifier, "./tailwind.config.js");
        assert_eq!(parsed.sources[0].specifier, "../src/**/*.tsx");
        assert_eq!(parsed.references[0].specifier, "./app.css");
    }
}
