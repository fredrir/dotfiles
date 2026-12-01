use std::collections::HashMap;
use std::sync::Arc;

use dotfmt_tailwind::{Config as TailwindConfig, Sorter};

use crate::config::{IGNORE_COMMENT_DIRECTIVE, IGNORE_FILE_COMMENT_DIRECTIVE};
use crate::dialect::Dialect;

pub(crate) fn sort_apply(
    css: &str,
    sorter: Option<&Sorter>,
    config: &TailwindConfig,
    apply_sort: bool,
    dialect: Dialect,
) -> String {
    if file_is_ignored(css, dialect) {
        return css.to_owned();
    }

    let mut output = String::with_capacity(css.len());
    let mut copied = 0;
    let mut cursor = 0;
    let mut depth = 0usize;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    let mut statement_start = true;
    let mut skip_statement = None;
    let sort_enabled = apply_sort && sorter.is_some();

    while cursor < css.len() {
        let rest = &css[cursor..];
        let character = rest.chars().next().expect("cursor is in bounds");

        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(css, cursor) else {
                break;
            };
            if skip_statement.is_none() && is_directive(&css[cursor..end], IGNORE_COMMENT_DIRECTIVE)
            {
                if dialect == Dialect::Sass {
                    output.push_str(&css[copied..]);
                    return output;
                }
                skip_statement = Some(depth);
            }
            cursor = end;
            continue;
        }

        if rest.starts_with("//") && has_line_comments(dialect) && parentheses == 0 && brackets == 0
        {
            let end = css[cursor..]
                .find('\n')
                .map_or(css.len(), |offset| cursor + offset);
            if skip_statement.is_none() && is_directive(&css[cursor..end], IGNORE_COMMENT_DIRECTIVE)
            {
                if dialect == Dialect::Sass {
                    output.push_str(&css[copied..]);
                    return output;
                }
                skip_statement = Some(depth);
            }
            cursor = end;
            continue;
        }

        if character == '"' || character == '\'' {
            cursor = string_end(css, cursor);
            statement_start = false;
            continue;
        }

        if is_interpolation(rest, dialect) {
            cursor = interpolation_end(css, cursor);
            statement_start = false;
            continue;
        }

        if character == '\\' {
            cursor += character.len_utf8();
            if let Some(escaped) = css[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
            statement_start = false;
            continue;
        }

        if rest.starts_with("@apply")
            && at_keyword_boundary(rest)
            && statement_start
            && parentheses == 0
            && brackets == 0
            && skip_statement.is_none()
        {
            let prelude_start = cursor + "@apply".len();
            let (prelude_end, prelude) = apply_prelude(css, prelude_start, dialect);
            if let Some(formatted) = format_prelude(
                prelude,
                sorter,
                sort_enabled,
                dialect,
                config.preserve_whitespace,
            ) {
                output.push_str(&css[copied..cursor]);
                output.push_str("@apply");
                if !formatted.is_empty() {
                    output.push(' ');
                    output.push_str(&formatted);
                }
                copied = prelude_end;
            }
            cursor = prelude_end;
            statement_start = false;
            continue;
        }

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
            '{' if parentheses == 0 && brackets == 0 => {
                depth += 1;
                statement_start = true;
            }
            '}' if parentheses == 0 && brackets == 0 => {
                depth = depth.saturating_sub(1);
                if skip_statement.is_some_and(|base| depth <= base) {
                    skip_statement = None;
                }
                statement_start = true;
            }
            ';' if parentheses == 0 && brackets == 0 => {
                if skip_statement.is_some_and(|base| depth <= base) {
                    skip_statement = None;
                }
                statement_start = true;
            }
            '\n' if dialect == Dialect::Sass && parentheses == 0 && brackets == 0 => {
                if skip_statement.is_some_and(|base| depth <= base) {
                    skip_statement = None;
                }
                statement_start = true;
            }
            _ if character.is_whitespace() => {}
            _ => statement_start = false,
        }
        cursor += character.len_utf8();
    }

    output.push_str(&css[copied..]);
    output
}

fn file_is_ignored(css: &str, dialect: Dialect) -> bool {
    if css.starts_with("/*") {
        return block_comment_end(css, 0)
            .is_some_and(|end| is_directive(&css[..end], IGNORE_FILE_COMMENT_DIRECTIVE));
    }
    if has_line_comments(dialect) && css.starts_with("//") {
        let end = css.find('\n').unwrap_or(css.len());
        return is_directive(&css[..end], IGNORE_FILE_COMMENT_DIRECTIVE);
    }
    false
}

fn is_directive(comment: &str, directive: &str) -> bool {
    let content = comment
        .strip_prefix("/*")
        .and_then(|content| content.strip_suffix("*/"))
        .or_else(|| comment.strip_prefix("//"))
        .unwrap_or(comment);
    content
        .trim_start()
        .strip_prefix(directive)
        .is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(|character: char| character.is_ascii_whitespace())
        })
}

pub(crate) fn block_comment_end(css: &str, start: usize) -> Option<usize> {
    css[start + 2..]
        .find("*/")
        .map(|offset| start + 2 + offset + 2)
}

pub(crate) fn string_end(css: &str, start: usize) -> usize {
    let quote = css[start..]
        .chars()
        .next()
        .expect("string starts in bounds");
    let mut escaped = false;
    for (offset, character) in css[start + quote.len_utf8()..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if character == quote {
            return start + quote.len_utf8() + offset + quote.len_utf8();
        }
    }
    css.len()
}

fn has_line_comments(dialect: Dialect) -> bool {
    matches!(dialect, Dialect::Scss | Dialect::Sass | Dialect::Less)
}

fn is_interpolation(rest: &str, dialect: Dialect) -> bool {
    match dialect {
        Dialect::Scss | Dialect::Sass => rest.starts_with("#{"),
        Dialect::Less => rest.starts_with("@{"),
        Dialect::Auto | Dialect::Css | Dialect::Tailwind => false,
    }
}

fn interpolation_end(css: &str, start: usize) -> usize {
    let mut depth = 0usize;
    for (offset, character) in css[start..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return start + offset + 1;
                }
            }
            _ => {}
        }
    }
    css.len()
}

fn apply_prelude(css: &str, start: usize, dialect: Dialect) -> (usize, &str) {
    let mut cursor = start;
    let mut parentheses = 0usize;
    let mut brackets = 0usize;
    let mut braces = 0usize;
    while cursor < css.len() {
        let rest = &css[cursor..];
        let character = rest.chars().next().expect("cursor is in bounds");
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(css, cursor) else {
                return (css.len(), &css[start..]);
            };
            cursor = end;
            continue;
        }
        if rest.starts_with("//")
            && has_line_comments(dialect)
            && parentheses == 0
            && brackets == 0
            && braces == 0
        {
            cursor = css[cursor..]
                .find('\n')
                .map_or(css.len(), |offset| cursor + offset);
            continue;
        }
        if character == '"' || character == '\'' {
            cursor = string_end(css, cursor);
            continue;
        }
        if is_interpolation(rest, dialect) {
            cursor = interpolation_end(css, cursor);
            continue;
        }
        if character == '\\' {
            cursor += character.len_utf8();
            if let Some(escaped) = css[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
            continue;
        }
        if parentheses == 0 && brackets == 0 && braces == 0 {
            match character {
                ';' | '}' => return (cursor, &css[start..cursor]),
                '\n' if dialect == Dialect::Sass => return (cursor, &css[start..cursor]),
                _ => {}
            }
        }
        match character {
            '(' => parentheses += 1,
            ')' => parentheses = parentheses.saturating_sub(1),
            '[' => brackets += 1,
            ']' => brackets = brackets.saturating_sub(1),
            '{' => braces += 1,
            '}' => braces = braces.saturating_sub(1),
            _ => {}
        }
        cursor += character.len_utf8();
    }
    (css.len(), &css[start..])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Class,
    Comment,
    LineComment,
    Important,
    Skip,
}

#[derive(Clone, Debug)]
struct Token {
    text: String,
    kind: TokenKind,
}

impl Token {
    fn new(text: &str) -> Self {
        let kind = if text.eq_ignore_ascii_case("!important") {
            TokenKind::Important
        } else {
            TokenKind::Class
        };
        Self {
            text: text.to_owned(),
            kind,
        }
    }
}

fn tokenize_apply(prelude: &str, dialect: Dialect) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut cursor = 0usize;
    while cursor < prelude.len() {
        let rest = &prelude[cursor..];
        let character = rest.chars().next().expect("cursor is in bounds");
        if character.is_whitespace() {
            cursor += character.len_utf8();
            continue;
        }
        if rest.starts_with("/*") {
            let end = block_comment_end(prelude, cursor)?;
            tokens.push(Token {
                text: prelude[cursor..end].to_owned(),
                kind: TokenKind::Comment,
            });
            cursor = end;
            continue;
        }
        if rest.starts_with("//") && has_line_comments(dialect) {
            let end = prelude[cursor..]
                .find('\n')
                .map_or(prelude.len(), |offset| cursor + offset);
            tokens.push(Token {
                text: prelude[cursor..end].to_owned(),
                kind: TokenKind::LineComment,
            });
            cursor = end;
            continue;
        }
        if rest.starts_with("//") && !has_line_comments(dialect) {
            // `//` is not a CSS comment. Treat it as an uncertain construct and
            // leave the whole prelude alone instead of turning it into a class.
            return None;
        }

        let start = cursor;
        let mut parentheses = 0usize;
        let mut brackets = 0usize;
        while cursor < prelude.len() {
            let rest = &prelude[cursor..];
            if rest.starts_with("/*") && parentheses == 0 && brackets == 0 {
                break;
            }
            if rest.starts_with("//") && parentheses == 0 && brackets == 0 {
                if has_line_comments(dialect) {
                    break;
                }
                return None;
            }
            let character = rest.chars().next().expect("cursor is in bounds");
            if character == '"' || character == '\'' {
                let end = string_end(prelude, cursor);
                cursor = if end > cursor {
                    end
                } else {
                    cursor + character.len_utf8()
                };
                continue;
            }
            if character == '\\' {
                cursor += character.len_utf8();
                if let Some(escaped) = prelude[cursor..].chars().next() {
                    cursor += escaped.len_utf8();
                }
                continue;
            }
            if character.is_whitespace() && parentheses == 0 && brackets == 0 {
                break;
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
        if cursor == start {
            cursor += prelude[cursor..]
                .chars()
                .next()
                .expect("cursor is in bounds")
                .len_utf8();
            continue;
        }
        tokens.push(Token::new(&prelude[start..cursor]));
    }

    let mut combined = Vec::with_capacity(tokens.len());
    let mut index = 0usize;
    while index < tokens.len() {
        if tokens[index].kind == TokenKind::Class
            && tokens[index].text == "!"
            && tokens[index + 1..]
                .iter()
                .find(|token| !matches!(token.kind, TokenKind::Comment | TokenKind::LineComment))
                .is_some_and(|token| {
                    token.kind == TokenKind::Class && token.text.eq_ignore_ascii_case("important")
                })
        {
            let next = tokens[index + 1..]
                .iter()
                .position(|token| {
                    !matches!(token.kind, TokenKind::Comment | TokenKind::LineComment)
                })
                .map(|offset| index + 1 + offset)
                .expect("lookahead found a token");
            combined.push(Token {
                text: "! important".to_owned(),
                kind: TokenKind::Important,
            });
            for token in &tokens[index + 1..next] {
                combined.push(token.clone());
            }
            combined.push(tokens[next].clone());
            combined.last_mut().expect("pushed").kind = TokenKind::Skip;
            index = next + 1;
            continue;
        }
        combined.push(tokens[index].clone());
        index += 1;
    }
    Some(combined)
}

fn format_prelude(
    prelude: &str,
    sorter: Option<&Sorter>,
    sort_enabled: bool,
    dialect: Dialect,
    preserve_whitespace: bool,
) -> Option<String> {
    let prelude = prelude.trim();
    if prelude.is_empty() {
        return None;
    }
    if preserve_whitespace && !sort_enabled {
        return None;
    }
    let tokens = tokenize_apply(prelude, dialect)?;
    if tokens.is_empty() {
        return None;
    }

    let classes: Vec<&Token> = tokens
        .iter()
        .filter(|token| matches!(token.kind, TokenKind::Class))
        .collect();
    if !classes.is_empty() && classes.iter().all(|token| is_dashed_only_class(token)) {
        // A dashed-only `@apply` is a CSS mixin, not a Tailwind utility list.
        return None;
    }
    if tokens
        .iter()
        .filter(|token| matches!(token.kind, TokenKind::Class))
        .any(|token| is_uncertain(&token.text, dialect))
    {
        return None;
    }
    if tokens.iter().any(|token| {
        matches!(token.kind, TokenKind::Class)
            && tilde_parts(&token.text).is_some_and(|(_, inner)| is_uncertain(inner, dialect))
    }) {
        return None;
    }

    if preserve_whitespace
        && tokens
            .iter()
            .all(|token| token.kind == TokenKind::Class && tilde_parts(&token.text).is_none())
    {
        // A plain class list: let the sorter keep the original separators by
        // position (including tabs/newlines) while it sorts and dedupes.
        let sorter = sorter?;
        return Some(preserving_whitespace_sorter(sorter).sort_list(prelude));
    }

    let comments: Vec<&str> = tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Comment)
        .map(|token| token.text.as_str())
        .collect();
    let line_comments: Vec<&str> = tokens
        .iter()
        .filter(|token| token.kind == TokenKind::LineComment)
        .map(|token| token.text.as_str())
        .collect();
    let important: Vec<&str> = tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Important)
        .map(|token| token.text.as_str())
        .collect();

    if sort_enabled {
        let sorter = sorter?;
        let mut classes: Vec<String> = tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Class)
            .map(|token| {
                tilde_parts(&token.text).map_or_else(
                    || token.text.clone(),
                    |(quote, inner)| {
                        let inner: Vec<String> = dotfmt_tailwind::split_classes(inner)
                            .into_iter()
                            .map(str::to_owned)
                            .collect();
                        format!("~{quote}{}{quote}", sort_classes(sorter, &inner))
                    },
                )
            })
            .collect();
        let sorted = sort_classes(sorter, &classes);
        classes.clear();
        let mut parts: Vec<&str> = comments;
        if !sorted.is_empty() {
            parts.push(&sorted);
        }
        parts.extend(important);
        parts.extend(line_comments);
        return (!parts.is_empty()).then(|| parts.join(" "));
    }

    let mut parts: Vec<&str> = tokens
        .iter()
        .filter(|token| {
            !matches!(
                token.kind,
                TokenKind::Important | TokenKind::LineComment | TokenKind::Skip
            )
        })
        .map(|token| token.text.as_str())
        .collect();
    parts.extend(important);
    parts.extend(line_comments);
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Return a sorter that definitely preserves separators. Project/CLI setup
/// already builds the sorter from the same `tailwind` config, but library
/// callers can set `Config::tailwind.preserve_whitespace` independently; mirror
/// that setting here instead of silently collapsing whitespace.
fn preserving_whitespace_sorter(sorter: &Sorter) -> Sorter {
    if sorter.config().preserve_whitespace {
        return sorter.clone();
    }
    let mut config = sorter.config().clone();
    config.preserve_whitespace = true;
    if let Some(table) = sorter.table() {
        return Sorter::new(Arc::new(table.clone()), config);
    }
    if let Some(engine) = sorter.engine() {
        return Sorter::native(Arc::new(engine.clone()), config);
    }
    sorter.clone()
}

/// Sort a class list while keeping a v4 important suffix (`p-4!`) attached.
/// The shared order table stores the unsuffixed utility, so the suffix is
/// temporarily removed for lookup and restored after sorting.
fn sort_classes(sorter: &Sorter, classes: &[String]) -> String {
    let Some(table) = sorter.table() else {
        return sorter.sort_list(&classes.join(" "));
    };
    let mut mapped = Vec::with_capacity(classes.len());
    let mut reattach: HashMap<String, Vec<String>> = HashMap::new();
    for class in classes {
        if let Some(base) = class.strip_suffix('!')
            && !base.is_empty()
            && !classes.iter().any(|other| other == base)
        {
            // Prefer the unsuffixed utility's rank when it is known. If only
            // the suffixed spelling is in the table, keep that token so its
            // own rank is used.
            let base_known = table.order(base).flatten().is_some();
            let class_known = table.order(class).flatten().is_some();
            if base_known || !class_known {
                reattach
                    .entry(base.to_owned())
                    .or_default()
                    .push(class.clone());
                mapped.push(base.to_owned());
                continue;
            }
        }
        mapped.push(class.clone());
    }
    let sorted = sorter.sort_list(&mapped.join(" "));
    if reattach.is_empty() {
        return sorted;
    }
    let mut output = Vec::new();
    for token in dotfmt_tailwind::split_classes(&sorted) {
        if let Some(queue) = reattach.get_mut(token)
            && !queue.is_empty()
        {
            output.push(queue.remove(0));
            continue;
        }
        output.push(token.to_owned());
    }
    output.join(" ")
}

fn tilde_parts(text: &str) -> Option<(char, &str)> {
    let rest = text.strip_prefix('~')?;
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    if rest.len() < 2 || !rest.ends_with(quote) {
        return None;
    }
    Some((quote, &rest[1..rest.len() - 1]))
}

fn is_dashed_only_class(token: &Token) -> bool {
    let text = tilde_parts(&token.text).map_or(token.text.as_str(), |(_, inner)| inner);
    let mut any = false;
    for class in text.split_whitespace() {
        if class == "!"
            || class.eq_ignore_ascii_case("important")
            || class.eq_ignore_ascii_case("!important")
        {
            continue;
        }
        any = true;
        if !class.starts_with("--") {
            return false;
        }
    }
    any
}

fn is_uncertain(text: &str, dialect: Dialect) -> bool {
    let mut cursor = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(text, cursor) else {
                return true;
            };
            cursor = end;
            continue;
        }
        if rest.starts_with("//") && has_line_comments(dialect) {
            cursor = text[cursor..]
                .find('\n')
                .map_or(text.len(), |offset| cursor + offset);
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
        if rest.starts_with("#{") || rest.starts_with("@{") || character == '$' {
            return true;
        }
        if dialect == Dialect::Less && character == '@' {
            return true;
        }
        cursor += character.len_utf8();
    }
    false
}

fn at_keyword_boundary(rest: &str) -> bool {
    rest["@apply".len()..]
        .chars()
        .next()
        .is_none_or(|character| {
            !character.is_alphanumeric()
                && character != '_'
                && character != '-'
                && character != '\\'
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dotfmt_tailwind::OrderTable;

    use super::*;

    fn sorter() -> Sorter {
        Sorter::new(
            Arc::new(OrderTable::from_pairs([
                ("m-2".to_owned(), Some(1)),
                ("flex".to_owned(), Some(2)),
                ("p-4".to_owned(), Some(3)),
            ])),
            TailwindConfig::default(),
        )
    }

    fn apply(prelude: &str) -> Option<String> {
        let sorter = sorter();
        format_prelude(prelude, Some(&sorter), true, Dialect::Css, false)
    }

    #[test]
    fn sorts_classes_and_moves_comments_first() {
        assert_eq!(
            apply("p-4 /* keep */ m-2 flex").as_deref(),
            Some("/* keep */ m-2 flex p-4")
        );
        assert_eq!(
            apply("p-4\n  /* a */\n  m-2\n  /* b */").as_deref(),
            Some("/* a */ /* b */ m-2 p-4")
        );
    }

    #[test]
    fn important_and_tilde_forms_are_normalized() {
        assert_eq!(
            apply("p-4 m-2 !important").as_deref(),
            Some("m-2 p-4 !important")
        );
        assert_eq!(
            apply("p-4 m-2 ! important").as_deref(),
            Some("m-2 p-4 ! important")
        );
        assert_eq!(apply("~\"p-4 m-2\"").as_deref(), Some("~\"m-2 p-4\""));
        assert_eq!(apply("p-4 ~'m-2 flex'").as_deref(), Some("~'m-2 flex' p-4"));
    }

    #[test]
    fn dashed_only_and_uncertain_lists_are_left_alone() {
        assert_eq!(apply("--button-base"), None);
        assert_eq!(apply("--button-base /* keep */"), None);
        assert_eq!(apply("~\"--button-base\""), None);
        assert_eq!(apply("p-4 #{$extra} m-2"), None);
        assert_eq!(apply("p-4 $extra m-2"), None);
        assert_eq!(apply("p-4 @{extra} m-2"), None);
        // `//` is not a CSS comment; preserve the uncertain prelude.
        assert_eq!(apply("p-4 m-2 // note"), None);
    }

    #[test]
    fn mixed_dashed_mixins_sort_like_the_official_plugin() {
        assert_eq!(
            apply("--button-base p-4 m-2").as_deref(),
            Some("--button-base m-2 p-4")
        );
    }

    #[test]
    fn v4_important_suffix_stays_attached_while_sorting() {
        assert_eq!(apply("p-4! m-2").as_deref(), Some("m-2 p-4!"));
        assert_eq!(
            apply("p-4! /* keep */ m-2").as_deref(),
            Some("/* keep */ m-2 p-4!")
        );
    }

    #[test]
    fn comments_never_collapse_into_adjacent_classes() {
        let formatted = apply("p-4 /* c */ m-2").expect("formatted");
        assert_eq!(formatted, "/* c */ m-2 p-4");
        assert!(!formatted.contains("  /*") && !formatted.contains("*/m-2"));
    }
}
