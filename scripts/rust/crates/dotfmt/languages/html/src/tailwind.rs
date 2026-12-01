use std::sync::LazyLock;

use dotfmt_tailwind::Sorter;
use dotfmt_tailwind::matcher::{Matchers, Pattern};

/// Attributes recognised by the Tailwind layer itself. Kept as a lazily built
/// list so configuration defaults are honoured without allocating per attribute.
static DEFAULT_ATTRIBUTES: LazyLock<Vec<String>> =
    LazyLock::new(dotfmt_tailwind::config::default_attributes);

/// Compiled `tailwind_attributes` patterns, built once per format pass.
///
/// HTML attribute names are case-insensitive, so literal entries are matched
/// against the ASCII-lowercased name, exactly as before. `/.../flags` entries
/// are matched against the **original** name: a regex author asked for a
/// specific spelling, and `/^data-tw-[a-z]+$/` must be able to tell
/// `data-tw-card` from `DATA-TW-CARD`.
///
/// A valid pattern matches a plain class list (`ClassAttributeKind::Plain`),
/// like a configured literal name. Invalid patterns are rejected earlier, by
/// [`dotfmt_tailwind::Config::apply_setting`], as a configuration diagnostic; a
/// malformed entry reaching this point means the `Config` was built by hand, so
/// it is dropped rather than matched as a literal (upstream falls back to that)
/// or panicked on.
struct AttributeMatchers {
    literals: Matchers,
    regexes: Matchers,
}

impl AttributeMatchers {
    fn new(configured: &[String]) -> Self {
        let mut literals = Vec::new();
        let mut regexes = Vec::new();
        for raw in DEFAULT_ATTRIBUTES.iter().chain(configured) {
            match Pattern::parse(raw) {
                Ok(Pattern::Literal(literal)) => literals.push(literal.to_ascii_lowercase()),
                Ok(Pattern::Regex(_)) => regexes.push(raw.trim_ascii().to_owned()),
                Err(_) => {}
            }
        }
        Self {
            literals: compile(literals),
            regexes: compile(regexes),
        }
    }

    fn matches(&self, name: &str) -> bool {
        self.regexes.matches(name) || self.literals.matches(&name.to_ascii_lowercase())
    }
}

/// Every entry came from a successful [`Pattern::parse`], so it compiles. An
/// impossible failure yields "matches nothing" instead of a formatter panic.
fn compile(patterns: Vec<String>) -> Matchers {
    Matchers::new(&patterns).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClassAttributeKind {
    Plain,
    Expression,
    List,
}

struct Replacement {
    start: usize,
    end: usize,
    value: String,
}

/// Markup formatters collapse whitespace in HTML `class` attributes. When
/// whitespace preservation is requested we temporarily replace spaces and tabs
/// with marker characters, then restore them before sorting.
#[derive(Clone, Copy)]
pub(crate) struct ClassWhitespaceMarkers {
    space: char,
    tab: char,
}

const WHITESPACE_MARKER_POOL: [char; 22] = [
    '~', '^', '|', ';', ':', ',', '_', '=', '+', '*', '/', '!', '?', '@', '#', '$', '%', '(', ')',
    '-', '.', '`',
];

impl ClassWhitespaceMarkers {
    pub(crate) fn for_source(source: &str) -> Option<Self> {
        let mut candidates = WHITESPACE_MARKER_POOL
            .into_iter()
            .filter(|marker| !source.contains(*marker));
        Some(Self {
            space: candidates.next()?,
            tab: candidates.next()?,
        })
    }

    pub(crate) fn protect(self, markup: &str, configured: &[String]) -> String {
        let attributes = AttributeMatchers::new(configured);
        let mut replacements = Vec::new();
        scan(
            markup,
            Some(Rewrite::Protect {
                attributes: &attributes,
                markers: self,
                out: &mut replacements,
            }),
        );
        apply_replacements(markup, replacements)
    }

    pub(crate) fn restore(self, output: String, configured: &[String]) -> String {
        let attributes = AttributeMatchers::new(configured);
        let mut replacements = Vec::new();
        scan(
            &output,
            Some(Rewrite::Restore {
                attributes: &attributes,
                markers: self,
                out: &mut replacements,
            }),
        );
        apply_replacements(&output, replacements)
    }

    fn restore_value(self, value: &str) -> Option<String> {
        if !value.contains([self.space, self.tab]) {
            return None;
        }
        let mut output = String::with_capacity(value.len());
        for character in value.chars() {
            match character {
                character if character == self.space => output.push(' '),
                character if character == self.tab => output.push('\t'),
                _ => output.push(character),
            }
        }
        Some(output)
    }

    fn protect_value(self, value: &str) -> Option<String> {
        let mut output = String::with_capacity(value.len());
        let mut changed = false;
        for character in value.chars() {
            match character {
                ' ' => {
                    output.push(self.space);
                    changed = true;
                }
                '\t' => {
                    output.push(self.tab);
                    changed = true;
                }
                _ => output.push(character),
            }
        }
        changed.then_some(output)
    }
}

pub(crate) fn sort_class_attributes(
    markup: &str,
    sorter: &Sorter,
    configured: &[String],
) -> String {
    if file_is_ignored(markup) {
        return markup.to_owned();
    }
    // Compiled once per pass, not once per attribute.
    let attributes = AttributeMatchers::new(configured);
    let mut replacements = Vec::new();
    scan(
        markup,
        Some(Rewrite::Sort {
            sorter,
            attributes: &attributes,
            out: &mut replacements,
        }),
    );
    apply_replacements(markup, replacements)
}

fn apply_replacements(markup: &str, replacements: Vec<Replacement>) -> String {
    if replacements.is_empty() {
        return markup.to_owned();
    }
    let mut output = String::with_capacity(markup.len());
    let mut cursor = 0;
    for replacement in replacements {
        if replacement.start < cursor {
            continue;
        }
        output.push_str(&markup[cursor..replacement.start]);
        output.push_str(&replacement.value);
        cursor = replacement.end;
    }
    output.push_str(&markup[cursor..]);
    output
}

enum Rewrite<'a> {
    Sort {
        sorter: &'a Sorter,
        attributes: &'a AttributeMatchers,
        out: &'a mut Vec<Replacement>,
    },
    Protect {
        attributes: &'a AttributeMatchers,
        markers: ClassWhitespaceMarkers,
        out: &'a mut Vec<Replacement>,
    },
    Restore {
        attributes: &'a AttributeMatchers,
        markers: ClassWhitespaceMarkers,
        out: &'a mut Vec<Replacement>,
    },
}

fn scan(markup: &str, mut rewrite: Option<Rewrite<'_>>) {
    let bytes = markup.as_bytes();
    let mut offset = 0;
    while offset < markup.len() {
        if bytes[offset] != b'<' {
            offset = markup[offset..]
                .find('<')
                .map_or(markup.len(), |found| offset + found);
            continue;
        }
        if markup[offset..].starts_with("<!--") {
            let Some(end) = markup[offset..].find("-->").map(|found| offset + found + 3) else {
                break;
            };
            if has_ignore_directive(&markup[offset + 4..end - 3]) {
                let next = skip_whitespace(bytes, end);
                if next < markup.len()
                    && bytes[next] == b'<'
                    && !markup[next..].starts_with("</")
                    && !markup[next..].starts_with("<!")
                    && !markup[next..].starts_with("<?")
                {
                    offset = element_end(markup, next);
                    continue;
                }
            }
            offset = end;
            continue;
        }
        if markup[offset..].starts_with("<![CDATA[") {
            offset = markup[offset..]
                .find("]]>")
                .map_or(markup.len(), |found| offset + found + 3);
            continue;
        }
        if markup[offset..].starts_with("<!") || markup[offset..].starts_with("<?") {
            offset = tag_end(markup, offset);
            continue;
        }
        if offset + 1 < markup.len() && bytes[offset + 1] == b'/' {
            offset = tag_end(markup, offset);
            continue;
        }
        let tag = start_tag(markup, offset, rewrite.as_mut());
        offset = tag.end;
        let name = &markup[tag.name_start..tag.name_end];
        if !tag.self_closing && is_raw_text_element(name) {
            offset = closing_tag_start(markup, offset, name);
        }
    }
}

struct StartTag {
    name_start: usize,
    name_end: usize,
    end: usize,
    self_closing: bool,
}

fn start_tag(markup: &str, start: usize, rewrite: Option<&mut Rewrite<'_>>) -> StartTag {
    let bytes = markup.as_bytes();
    let name_start = start + 1;
    let mut offset = name_start;
    while offset < markup.len() && !is_tag_name_end(bytes[offset]) {
        offset += 1;
    }
    let name_end = offset;
    let mut self_closing = false;
    let mut rewrite = rewrite;
    loop {
        offset = skip_whitespace(bytes, offset);
        if offset >= markup.len() {
            break;
        }
        match bytes[offset] {
            b'>' => {
                offset += 1;
                break;
            }
            b'/' if offset + 1 < markup.len() && bytes[offset + 1] == b'>' => {
                offset += 2;
                self_closing = true;
                break;
            }
            b'/' => offset += 1,
            b'{' => offset = skip_braced(markup, offset).unwrap_or(markup.len()),
            _ => {
                let attr_start = offset;
                while offset < markup.len() && !is_attribute_name_end(bytes[offset]) {
                    offset += 1;
                }
                let attr_name = &markup[attr_start..offset];
                if offset == attr_start {
                    offset += 1;
                    continue;
                }
                let after_name = offset;
                offset = skip_whitespace(bytes, offset);
                if offset < markup.len() && bytes[offset] == b'=' {
                    offset = skip_whitespace(bytes, offset + 1);
                    if offset >= markup.len() {
                        break;
                    }
                    let quote = bytes[offset];
                    if quote == b'"' || quote == b'\'' {
                        let value_start = offset + 1;
                        let Some(value_end) = find_quote(markup, value_start, quote) else {
                            break;
                        };
                        if let Some(rewrite) = rewrite.as_mut() {
                            let value = &markup[value_start..value_end];
                            if let Some(value) = rewrite_quoted_value(rewrite, attr_name, value) {
                                let out = match rewrite {
                                    Rewrite::Sort { out, .. }
                                    | Rewrite::Protect { out, .. }
                                    | Rewrite::Restore { out, .. } => out,
                                };
                                out.push(Replacement {
                                    start: value_start,
                                    end: value_end,
                                    value,
                                });
                            }
                        }
                        offset = value_end + 1;
                    } else {
                        let value_start = offset;
                        while offset < markup.len()
                            && !bytes[offset].is_ascii_whitespace()
                            && bytes[offset] != b'>'
                        {
                            if bytes[offset] == b'{' {
                                offset = skip_braced(markup, offset).unwrap_or(markup.len());
                            } else {
                                offset += 1;
                            }
                        }
                        let value_end = offset;
                        if let Some(rewrite) = rewrite.as_mut() {
                            let value = &markup[value_start..value_end];
                            if let Some(value) = rewrite_unquoted_value(rewrite, attr_name, value)
                                && let Rewrite::Sort { out, .. } = rewrite
                            {
                                out.push(Replacement {
                                    start: value_start,
                                    end: value_end,
                                    value,
                                });
                            }
                        }
                    }
                } else {
                    offset = after_name;
                }
            }
        }
    }
    StartTag {
        name_start,
        name_end,
        end: offset.min(markup.len()),
        self_closing,
    }
}

fn rewrite_quoted_value(rewrite: &mut Rewrite<'_>, name: &str, value: &str) -> Option<String> {
    match rewrite {
        Rewrite::Sort {
            sorter, attributes, ..
        } => rewrite_attribute(name, value, sorter, attributes),
        Rewrite::Protect {
            attributes,
            markers,
            ..
        } => protect_attribute(name, value, attributes, *markers),
        Rewrite::Restore {
            attributes,
            markers,
            ..
        } => restore_attribute(name, value, attributes, *markers),
    }
}

fn rewrite_unquoted_value(rewrite: &mut Rewrite<'_>, name: &str, value: &str) -> Option<String> {
    match rewrite {
        Rewrite::Sort {
            sorter, attributes, ..
        } => rewrite_unquoted_attribute(name, value, sorter, attributes),
        Rewrite::Protect { .. } | Rewrite::Restore { .. } => None,
    }
}

fn protect_attribute(
    name: &str,
    value: &str,
    attributes: &AttributeMatchers,
    markers: ClassWhitespaceMarkers,
) -> Option<String> {
    match class_attribute_kind(name, attributes)? {
        ClassAttributeKind::Plain => markers.protect_value(value),
        ClassAttributeKind::Expression | ClassAttributeKind::List => None,
    }
}

fn restore_attribute(
    name: &str,
    value: &str,
    attributes: &AttributeMatchers,
    markers: ClassWhitespaceMarkers,
) -> Option<String> {
    match class_attribute_kind(name, attributes)? {
        ClassAttributeKind::Plain => markers.restore_value(value),
        ClassAttributeKind::Expression | ClassAttributeKind::List => None,
    }
}

fn rewrite_attribute(
    name: &str,
    value: &str,
    sorter: &Sorter,
    attributes: &AttributeMatchers,
) -> Option<String> {
    match class_attribute_kind(name, attributes)? {
        ClassAttributeKind::Plain => rewrite_plain_class(value, sorter),
        ClassAttributeKind::Expression => rewrite_expression_class(value, sorter),
        ClassAttributeKind::List => rewrite_list_class(value, sorter),
    }
}

fn rewrite_unquoted_attribute(
    name: &str,
    value: &str,
    sorter: &Sorter,
    attributes: &AttributeMatchers,
) -> Option<String> {
    match class_attribute_kind(name, attributes)? {
        // Astro/Svelte write expression attributes without quotes, e.g.
        // `class={['p-4', condition && 'flex']}`.
        ClassAttributeKind::Plain => rewrite_unquoted_plain(value, sorter),
        ClassAttributeKind::Expression => rewrite_expression_class(value, sorter),
        ClassAttributeKind::List => rewrite_list_class(value, sorter),
    }
}

fn rewrite_unquoted_plain(value: &str, sorter: &Sorter) -> Option<String> {
    let (start, end) = trimmed_bounds(value);
    let expression = &value[start..end];
    if expression.starts_with('{') && expression.ends_with('}') {
        return rewrite_braced_expression(expression, sorter);
    }
    rewrite_plain_class(value, sorter)
}

/// Which rewrite a matched attribute gets.
///
/// The framework bindings are hardcoded because their *value syntax* is what
/// decides the rewrite; a configured pattern can only say "this holds a class
/// list", so both [`DEFAULT_ATTRIBUTES`] and configured entries (literal or
/// `/.../flags`) resolve to [`ClassAttributeKind::Plain`].
fn class_attribute_kind(name: &str, attributes: &AttributeMatchers) -> Option<ClassAttributeKind> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "class:list" => return Some(ClassAttributeKind::List),
        // Angular bindings.
        "[ngclass]" | "ngclass" | "[class]" | "ng-class" => {
            return Some(ClassAttributeKind::Expression);
        }
        // Vue and Alpine bindings.
        ":class" | "v-bind:class" | "x-bind:class" => {
            return Some(ClassAttributeKind::Expression);
        }
        // Solid's object form.
        "classlist" => return Some(ClassAttributeKind::Expression),
        _ => {}
    }
    if lower == "class" || lower == "classname" {
        return Some(ClassAttributeKind::Plain);
    }
    attributes
        .matches(name)
        .then_some(ClassAttributeKind::Plain)
}

fn rewrite_plain_class(value: &str, sorter: &Sorter) -> Option<String> {
    sort_literal(value, sorter)
}

fn rewrite_expression_class(value: &str, sorter: &Sorter) -> Option<String> {
    let (start, end) = trimmed_bounds(value);
    if start >= end {
        return None;
    }
    let expression = &value[start..end];
    if has_template_marker(expression) {
        return None;
    }
    let sorted = rewrite_expression_or_bare(expression, sorter)?;
    if sorted == expression {
        return None;
    }
    Some(rewrap(value, start, end, &sorted))
}

fn rewrite_list_class(value: &str, sorter: &Sorter) -> Option<String> {
    let (start, end) = trimmed_bounds(value);
    if start >= end {
        return None;
    }
    let expression = &value[start..end];
    if has_template_marker(expression) {
        return None;
    }
    let sorted = if expression.starts_with('{') && expression.ends_with('}') {
        rewrite_braced_expression(expression, sorter)?
    } else {
        rewrite_expression_or_bare(expression, sorter)?
    };
    if sorted == expression {
        return None;
    }
    Some(rewrap(value, start, end, &sorted))
}

/// Astro/Svelte expressions arrive wrapped in `{...}`. Only literal strings,
/// arrays and objects are rewritten; arbitrary expressions are left untouched.
fn rewrite_braced_expression(expression: &str, sorter: &Sorter) -> Option<String> {
    let inner = &expression[1..expression.len() - 1];
    let (start, end) = trimmed_bounds(inner);
    if start >= end {
        return None;
    }
    let value = &inner[start..end];
    if has_template_marker(value) {
        return None;
    }
    let sorted = rewrite_expression(value, sorter)?;
    let mut output = String::with_capacity(expression.len() + sorted.len());
    output.push('{');
    output.push_str(&inner[..start]);
    output.push_str(&sorted);
    output.push_str(&inner[end..]);
    output.push('}');
    Some(output)
}

fn rewrite_expression_or_bare(expression: &str, sorter: &Sorter) -> Option<String> {
    if let Some(sorted) = rewrite_expression(expression, sorter) {
        return Some(sorted);
    }
    if is_bare_class_list(expression) {
        return sort_literal(expression, sorter);
    }
    None
}

fn trimmed_bounds(value: &str) -> (usize, usize) {
    (
        value.len() - value.trim_ascii_start().len(),
        value.trim_ascii_end().len(),
    )
}

fn rewrap(value: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut output = String::with_capacity(value.len() + replacement.len());
    output.push_str(&value[..start]);
    output.push_str(replacement);
    output.push_str(&value[end..]);
    output
}

fn is_bare_class_list(value: &str) -> bool {
    if value.is_empty()
        || value.starts_with('[')
        || value.starts_with('{')
        || value.ends_with(']')
        || value.ends_with('}')
    {
        return false;
    }
    if value.contains([
        '\'', '"', '`', '<', '>', '%', '(', ')', ',', '?', '+', '=', '&', '|', ';', '{', '}',
    ]) {
        return false;
    }
    value.split_whitespace().all(|token| {
        !token.is_empty()
            && !token.starts_with('$')
            && !token.contains("//")
            && !token.contains("/*")
    })
}

fn has_template_marker(value: &str) -> bool {
    // Double braces are deliberately not listed: Astro/Svelte also use
    // `class:list={{ ... }}` for a nested object expression. The strict
    // expression parser below leaves anything it cannot prove literal alone.
    ["<%", "%>", "<!--", "-->", "{%", "%}", "{#", "#}"]
        .into_iter()
        .any(|marker| value.contains(marker))
}

fn rewrite_expression(expression: &str, sorter: &Sorter) -> Option<String> {
    if let Some((quote, inner)) = whole_string_literal(expression) {
        let sorted = sort_literal(inner, sorter)?;
        return Some(format!("{quote}{sorted}{quote}"));
    }
    if expression.starts_with('[') && expression.ends_with(']') {
        return rewrite_array(expression, sorter);
    }
    if expression.starts_with('{') && expression.ends_with('}') {
        return rewrite_object(expression, sorter);
    }
    None
}

fn rewrite_array(expression: &str, sorter: &Sorter) -> Option<String> {
    let inner_start = 1;
    let inner_end = expression.len() - 1;
    let segments = split_top_level(expression, inner_start, inner_end, b',');
    let mut changed = false;
    let mut output = String::with_capacity(expression.len());
    output.push('[');
    let mut cursor = inner_start;
    for (start, end) in segments {
        output.push_str(&expression[cursor..start]);
        let (value_start, value_end) = trim_bounds(expression, start, end);
        let value = &expression[value_start..value_end];
        if let Some(sorted) = rewrite_nested_value(value, sorter) {
            output.push_str(&expression[start..value_start]);
            output.push_str(&sorted);
            output.push_str(&expression[value_end..end]);
            changed = true;
        } else {
            output.push_str(&expression[start..end]);
        }
        cursor = end;
    }
    output.push_str(&expression[cursor..inner_end]);
    output.push(']');
    changed.then_some(output)
}

fn rewrite_object(expression: &str, sorter: &Sorter) -> Option<String> {
    let inner_start = 1;
    let inner_end = expression.len() - 1;
    let segments = split_top_level(expression, inner_start, inner_end, b',');
    let mut changed = false;
    let mut output = String::with_capacity(expression.len());
    output.push('{');
    let mut cursor = inner_start;
    for (start, end) in segments {
        output.push_str(&expression[cursor..start]);
        if let Some(colon) = find_top_level(expression, start, end, b':') {
            let (key_start, key_end) = trim_bounds(expression, start, colon);
            let key = &expression[key_start..key_end];
            if let Some((quote, inner)) = whole_string_literal(key)
                && let Some(sorted) = sort_literal(inner, sorter)
            {
                output.push_str(&expression[start..key_start]);
                output.push(quote);
                output.push_str(&sorted);
                output.push(quote);
                output.push_str(&expression[key_end..end]);
                changed = true;
                cursor = end;
                continue;
            }
        }
        output.push_str(&expression[start..end]);
        cursor = end;
    }
    output.push_str(&expression[cursor..inner_end]);
    output.push('}');
    changed.then_some(output)
}

fn rewrite_nested_value(value: &str, sorter: &Sorter) -> Option<String> {
    if let Some((quote, inner)) = whole_string_literal(value) {
        let sorted = sort_literal(inner, sorter)?;
        return Some(format!("{quote}{sorted}{quote}"));
    }
    if value.starts_with('[') && value.ends_with(']')
        || value.starts_with('{') && value.ends_with('}')
    {
        return rewrite_expression(value, sorter);
    }
    None
}

fn sort_literal(inner: &str, sorter: &Sorter) -> Option<String> {
    let trimmed = inner.trim_ascii();
    if trimmed.is_empty() || has_dynamic_content(trimmed) {
        return None;
    }
    let sorted = sort_classes(inner, sorter);
    if sorted.is_empty() || sorted == inner {
        None
    } else {
        Some(sorted)
    }
}

fn sort_classes(value: &str, sorter: &Sorter) -> String {
    if !sorter.config().preserve_whitespace {
        return sorter.sort_list(value);
    }
    sort_classes_preserving_whitespace(value, sorter)
}

/// Sorts the tokens but keeps the original whitespace runs between them.
/// Separators are positional: the first `tokens - 1` original runs survive,
/// which keeps formatting stable when duplicate tokens are removed.
fn sort_classes_preserving_whitespace(value: &str, sorter: &Sorter) -> String {
    let spans = class_spans(value);
    let Some(first) = spans.first() else {
        return value.to_owned();
    };
    let last = spans.last().expect("spans is not empty");
    let sorted = sorter.sort_list(&value[first.0..last.1]);
    if sorted.is_empty() {
        return String::new();
    }
    let sorted_spans = class_spans(&sorted);
    if sorted_spans.is_empty() {
        return String::new();
    }
    let mut output = String::with_capacity(value.len());
    output.push_str(&value[..first.0]);
    for (index, (start, end)) in sorted_spans.iter().enumerate() {
        if index > 0 {
            let separator = spans
                .get(index)
                .map_or(" ", |span| &value[spans[index - 1].1..span.0]);
            output.push_str(separator);
        }
        output.push_str(&sorted[*start..*end]);
    }
    output.push_str(&value[last.1..]);
    output
}

/// Top-level class token ranges. Mirrors `dotfmt_tailwind::sorter::split_classes`
/// so separator reconstruction agrees with the sorter's tokenizer.
fn class_spans(value: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (offset, character) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            start.get_or_insert(offset);
            continue;
        }
        if let Some(current) = quote {
            if character == current {
                quote = None;
            }
            continue;
        }
        match character {
            '\'' | '"' => {
                start.get_or_insert(offset);
                quote = Some(character);
            }
            '[' | '(' | '{' => {
                start.get_or_insert(offset);
                depth += 1;
            }
            ']' | ')' | '}' => {
                start.get_or_insert(offset);
                depth = depth.saturating_sub(1);
            }
            _ if character.is_whitespace() && depth == 0 => {
                if let Some(start) = start.take() {
                    spans.push((start, offset));
                }
            }
            _ => {
                start.get_or_insert(offset);
            }
        }
    }
    if let Some(start) = start {
        spans.push((start, value.len()));
    }
    spans
}

fn whole_string_literal(value: &str) -> Option<(char, &str)> {
    let quote = value.chars().next()?;
    if quote != '\'' && quote != '"' && quote != '`' {
        return None;
    }
    let bytes = value.as_bytes();
    let mut offset = 1;
    let mut escaped = false;
    while offset < bytes.len() {
        if escaped {
            escaped = false;
        } else if bytes[offset] == b'\\' {
            escaped = true;
        } else if bytes[offset] == quote as u8 {
            if offset + 1 == bytes.len() {
                return Some((quote, &value[1..offset]));
            }
            return None;
        }
        offset += 1;
    }
    None
}

fn has_dynamic_content(value: &str) -> bool {
    value.contains(['{', '}'])
        || value.contains("<%")
        || value.contains("%>")
        || value.contains("<!--")
        || value.contains("-->")
}

fn file_is_ignored(markup: &str) -> bool {
    let markup = markup.trim_ascii_start();
    let Some(rest) = markup.strip_prefix("<!--") else {
        return false;
    };
    let Some(end) = rest.find("-->") else {
        return false;
    };
    let comment = rest[..end].trim_ascii_start();
    has_directive(comment, "prettier-ignore-file")
}

fn has_ignore_directive(comment: &str) -> bool {
    has_directive(comment, "prettier-ignore")
}

fn has_directive(comment: &str, directive: &str) -> bool {
    comment
        .trim_ascii_start()
        .strip_prefix(directive)
        .is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(|character: char| character.is_ascii_whitespace())
        })
}

fn element_end(markup: &str, start: usize) -> usize {
    let bytes = markup.as_bytes();
    let first = start_tag(markup, start, None);
    let name = &markup[first.name_start..first.name_end];
    if first.self_closing || is_void_element(name) {
        return first.end;
    }
    let mut depth = 1usize;
    let mut offset = first.end;
    while offset < markup.len() {
        if bytes[offset] != b'<' {
            offset = markup[offset..]
                .find('<')
                .map_or(markup.len(), |found| offset + found);
            continue;
        }
        if markup[offset..].starts_with("<!--") {
            offset = markup[offset..]
                .find("-->")
                .map_or(markup.len(), |found| offset + found + 3);
            continue;
        }
        if markup[offset..].starts_with("<![CDATA[") {
            offset = markup[offset..]
                .find("]]>")
                .map_or(markup.len(), |found| offset + found + 3);
            continue;
        }
        if markup[offset..].starts_with("<!") || markup[offset..].starts_with("<?") {
            offset = tag_end(markup, offset);
            continue;
        }
        if offset + 1 < markup.len() && bytes[offset + 1] == b'/' {
            let end = tag_end(markup, offset);
            let close_start = skip_whitespace(bytes, offset + 2);
            let close_end = markup[close_start..end]
                .find(|character: char| character.is_ascii_whitespace() || character == '>')
                .map_or(end, |found| close_start + found);
            if markup[close_start..close_end].eq_ignore_ascii_case(name) {
                depth -= 1;
                if depth == 0 {
                    return end;
                }
            }
            offset = end;
            continue;
        }
        let tag = start_tag(markup, offset, None);
        let tag_name = &markup[tag.name_start..tag.name_end];
        if !tag.self_closing && tag_name.eq_ignore_ascii_case(name) && !is_void_element(tag_name) {
            depth += 1;
        }
        offset = tag.end;
        if !tag.self_closing && is_raw_text_element(tag_name) {
            offset = closing_tag_start(markup, offset, tag_name);
        }
    }
    markup.len()
}

fn tag_end(markup: &str, start: usize) -> usize {
    let bytes = markup.as_bytes();
    let mut offset = start;
    let mut quote = None;
    let mut escaped = false;
    while offset < markup.len() {
        let byte = bytes[offset];
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == current {
                quote = None;
            }
            offset += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'{' => offset = skip_braced(markup, offset).unwrap_or(markup.len()),
            b'>' => return offset + 1,
            _ => offset += 1,
        }
    }
    markup.len()
}

fn skip_braced(markup: &str, start: usize) -> Option<usize> {
    let bytes = markup.as_bytes();
    let mut offset = start;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    while offset < markup.len() {
        let byte = bytes[offset];
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == current {
                quote = None;
            }
            offset += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' | b'`' => quote = Some(byte),
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(offset + 1);
                }
            }
            _ => {}
        }
        offset += 1;
    }
    None
}

fn find_quote(markup: &str, start: usize, quote: u8) -> Option<usize> {
    let bytes = markup.as_bytes();
    let mut offset = start;
    let mut escaped = false;
    while offset < bytes.len() {
        if escaped {
            escaped = false;
        } else if bytes[offset] == b'\\' {
            escaped = true;
        } else if bytes[offset] == quote {
            return Some(offset);
        }
        offset += 1;
    }
    None
}

fn split_top_level(source: &str, start: usize, end: usize, delimiter: u8) -> Vec<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut segments = Vec::new();
    let mut segment_start = start;
    let mut offset = start;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    while offset < end {
        let byte = bytes[offset];
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == current {
                quote = None;
            }
            offset += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' | b'`' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if byte == delimiter && depth == 0 => {
                segments.push((segment_start, offset));
                segment_start = offset + 1;
            }
            _ => {}
        }
        offset += 1;
    }
    segments.push((segment_start, end));
    segments
}

fn find_top_level(source: &str, start: usize, end: usize, delimiter: u8) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut offset = start;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    while offset < end {
        let byte = bytes[offset];
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == current {
                quote = None;
            }
            offset += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' | b'`' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ if byte == delimiter && depth == 0 => return Some(offset),
            _ => {}
        }
        offset += 1;
    }
    None
}

fn trim_bounds(source: &str, start: usize, end: usize) -> (usize, usize) {
    let bytes = source.as_bytes();
    let mut value_start = start;
    while value_start < end && bytes[value_start].is_ascii_whitespace() {
        value_start += 1;
    }
    let mut value_end = end;
    while value_end > value_start && bytes[value_end - 1].is_ascii_whitespace() {
        value_end -= 1;
    }
    (value_start, value_end)
}

fn skip_whitespace(bytes: &[u8], start: usize) -> usize {
    let mut offset = start;
    while offset < bytes.len() && bytes[offset].is_ascii_whitespace() {
        offset += 1;
    }
    offset
}

fn is_tag_name_end(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/' | b'{')
}

fn is_attribute_name_end(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'=' | b'>' | b'/' | b'{' | b'}' | b'<')
}

fn is_raw_text_element(name: &str) -> bool {
    ["script", "style", "pre", "textarea"]
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

fn is_void_element(name: &str) -> bool {
    [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ]
    .iter()
    .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

fn closing_tag_start(markup: &str, start: usize, name: &str) -> usize {
    let bytes = markup.as_bytes();
    let needle = format!("</{name}");
    let mut offset = start;
    while offset + needle.len() <= bytes.len() {
        if bytes[offset..offset + needle.len()].eq_ignore_ascii_case(needle.as_bytes()) {
            return offset;
        }
        offset += 1;
    }
    markup.len()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dotfmt_tailwind::{Config as TailwindConfig, OrderTable, Sorter};

    use super::{AttributeMatchers, sort_class_attributes};

    fn sort_with(markup: &str, attributes: &[&str]) -> String {
        let configured: Vec<String> = attributes.iter().map(|name| (*name).to_owned()).collect();
        sort_class_attributes(markup, &sorter(false), &configured)
    }

    fn sorter(preserve_whitespace: bool) -> Sorter {
        let table = OrderTable::from_pairs([
            ("m-4".to_owned(), Some(1)),
            ("block".to_owned(), Some(2)),
            ("flex".to_owned(), Some(5)),
            ("p-4".to_owned(), Some(10)),
            ("bg-red-500".to_owned(), Some(20)),
        ]);
        Sorter::new(
            Arc::new(table),
            TailwindConfig {
                preserve_whitespace,
                ..TailwindConfig::default()
            },
        )
    }

    fn sort(markup: &str) -> String {
        sort_class_attributes(markup, &sorter(false), &[])
    }

    fn config() -> crate::Config {
        let tailwind = TailwindConfig {
            mode: dotfmt_tailwind::Mode::On,
            ..TailwindConfig::default()
        };
        crate::Config {
            tailwind: tailwind.clone(),
            tailwind_sorter: Some(Sorter::new(
                Arc::new(OrderTable::from_pairs([
                    ("m-4".to_owned(), Some(1)),
                    ("block".to_owned(), Some(2)),
                    ("flex".to_owned(), Some(5)),
                    ("p-4".to_owned(), Some(10)),
                ])),
                tailwind,
            )),
            ..crate::Config::default()
        }
    }

    #[test]
    fn sorts_vue_class_string_array_and_object_values() {
        assert_eq!(
            sort(r#"<div :class="'p-4 flex'"></div>"#),
            r#"<div :class="'flex p-4'"></div>"#
        );
        assert_eq!(
            sort(r#"<div v-bind:class="['p-4 flex', dynamic, 'block m-4']"></div>"#),
            r#"<div v-bind:class="['flex p-4', dynamic, 'm-4 block']"></div>"#
        );
        assert_eq!(
            sort(r#"<div :class="{ 'p-4 flex': active, 'block m-4': shown }"></div>"#),
            r#"<div :class="{ 'flex p-4': active, 'm-4 block': shown }"></div>"#
        );
    }

    #[test]
    fn sorts_angular_ngclass_bindings() {
        assert_eq!(
            sort(r#"<div [ngClass]="['p-4 flex', 'block m-4']"></div>"#),
            r#"<div [ngClass]="['flex p-4', 'm-4 block']"></div>"#
        );
        assert_eq!(
            sort(r#"<div [ngClass]="{ 'p-4 flex': active }"></div>"#),
            r#"<div [ngClass]="{ 'flex p-4': active }"></div>"#
        );
        assert_eq!(
            sort(r#"<div ngClass="'p-4 flex'"></div>"#),
            r#"<div ngClass="'flex p-4'"></div>"#
        );
        assert_eq!(
            sort(r#"<div ngClass="p-4 flex"></div>"#),
            r#"<div ngClass="flex p-4"></div>"#
        );
    }

    #[test]
    fn sorts_literal_class_list_values() {
        assert_eq!(
            sort(r#"<div class:list="['p-4 flex', { 'block m-4': active }]"></div>"#),
            r#"<div class:list="['flex p-4', { 'm-4 block': active }]"></div>"#
        );
        assert_eq!(
            sort(r#"<div class:list={['p-4 flex', { 'block m-4': active }]}></div>"#),
            r#"<div class:list={['flex p-4', { 'm-4 block': active }]}></div>"#
        );
        assert_eq!(
            sort(r#"<div class:list={'p-4 flex'}></div>"#),
            r#"<div class:list={'flex p-4'}></div>"#
        );
    }

    #[test]
    fn skips_dynamic_and_templated_class_expressions() {
        for input in [
            r#"<div class:list={classes}></div>"#,
            r#"<div class:list={condition ? 'p-4 flex' : ''}></div>"#,
            r#"<div :class="{ active: isActive }"></div>"#,
            r#"<div class="p-4 {{ variant }} flex"></div>"#,
            r#"<div :class="['p-4 flex', <% dynamic %>]"></div>"#,
            r#"<div ngClass="active ? 'p-4 flex' : ''"></div>"#,
        ] {
            assert_eq!(sort(input), input);
        }
    }

    #[test]
    fn framework_class_contexts_round_trip_through_html_formatting() {
        for (path, dialect, input) in [
            (
                "component.vue",
                crate::Dialect::Vue,
                r#"<div :class="['p-4 flex', 'block m-4']"></div>"#,
            ),
            (
                "component.astro",
                crate::Dialect::Astro,
                r#"<div class:list={['p-4 flex', 'block m-4']}></div>"#,
            ),
            (
                "component.component.html",
                crate::Dialect::Angular,
                r#"<div [ngClass]="['p-4 flex', 'block m-4']"></div>"#,
            ),
        ] {
            let output =
                crate::format(std::path::Path::new(path), input, &config(), dialect).unwrap();
            assert!(output.contains("flex p-4"), "{path}: {output}");
            assert!(output.contains("m-4 block"), "{path}: {output}");
            assert_eq!(
                crate::format(std::path::Path::new(path), &output, &config(), dialect).unwrap(),
                output,
                "{path} must be idempotent"
            );
        }
    }

    #[test]
    fn custom_attributes_accept_literals_and_regex_patterns() {
        // A literal name keeps working, case-insensitively.
        assert_eq!(
            sort_with(r#"<div TW="p-4 flex"></div>"#, &["tw"]),
            r#"<div TW="flex p-4"></div>"#
        );
        assert_eq!(
            sort_with(r#"<div data-tw="p-4 flex"></div>"#, &["data-tw"]),
            r#"<div data-tw="flex p-4"></div>"#
        );
        // `/^data-tw-/` carries its own `^`, so it is a prefix.
        assert_eq!(
            sort_with(r#"<div data-tw-card="p-4 flex"></div>"#, &["/^data-tw-/"]),
            r#"<div data-tw-card="flex p-4"></div>"#
        );
        assert_eq!(
            sort_with(r#"<div xdata-tw-card="p-4 flex"></div>"#, &["/^data-tw-/"]),
            r#"<div xdata-tw-card="p-4 flex"></div>"#
        );
        // `/class/` has no anchor of its own, so it is the whole name `class`:
        // `x-class` and `myClassList` stay untouched.
        for name in ["x-class", "myClassList", "classListExtra"] {
            let markup = format!(r#"<div {name}="p-4 flex"></div>"#);
            assert_eq!(sort_with(&markup, &["/class/"]), markup, "{name}");
        }
        assert_eq!(
            sort_with(r#"<div class="p-4 flex"></div>"#, &["/^class$/"]),
            r#"<div class="flex p-4"></div>"#
        );
    }

    #[test]
    fn literal_patterns_ignore_case_and_regexes_see_the_original_name() {
        // Literals are lowercased on both sides, as HTML attributes are
        // case-insensitive.
        for name in ["tw-card", "TW-CARD", "Tw-Card"] {
            let markup = format!(r#"<div {name}="p-4 flex"></div>"#);
            assert_eq!(
                sort_with(&markup, &["tw-card"]),
                format!(r#"<div {name}="flex p-4"></div>"#),
                "{name}"
            );
        }
        // The same regex is case-sensitive: it sees the spelling in the source.
        let upper = r#"<div DATA-TW-CARD="p-4 flex"></div>"#;
        let lower = r#"<div data-tw-card="p-4 flex"></div>"#;
        let pattern = ["/^DATA-TW-CARD$/"];
        assert_eq!(
            sort_with(upper, &pattern),
            r#"<div DATA-TW-CARD="flex p-4"></div>"#
        );
        assert_eq!(sort_with(lower, &pattern), lower);
        // The `i` flag is how a regex opts into case-insensitive matching.
        assert_eq!(
            sort_with(lower, &["/^DATA-TW-CARD$/i"]),
            r#"<div data-tw-card="flex p-4"></div>"#
        );
    }

    #[test]
    fn invalid_patterns_are_dropped_instead_of_becoming_literals() {
        // Configuration rejects these before they reach the formatter; a hand
        // built `Config` must not silently turn the typo into a literal name.
        let attributes = AttributeMatchers::new(&["/(/".to_owned(), "/x/q".to_owned()]);
        assert!(!attributes.matches("/(/"));
        assert!(!attributes.matches("/x/q"));
        assert!(attributes.matches("class"), "defaults still apply");
    }

    #[test]
    fn preserve_whitespace_keeps_attribute_boundaries() {
        let markup = r#"<div class="  p-4 flex  "></div>"#;
        assert_eq!(
            sort_class_attributes(markup, &sorter(true), &[]),
            r#"<div class="  flex p-4  "></div>"#
        );
        assert_eq!(sort(markup), r#"<div class="flex p-4"></div>"#);

        let separated = r#"<div class="p-4  flex	m-4"></div>"#;
        assert_eq!(
            sort_class_attributes(separated, &sorter(true), &[]),
            r#"<div class="m-4  flex	p-4"></div>"#
        );
    }
}
