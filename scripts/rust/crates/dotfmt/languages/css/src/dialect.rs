use std::path::Path;

use malva::Syntax;

use crate::apply::{block_comment_end, string_end};
use crate::config::Config;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dialect {
    #[default]
    Auto,
    Css,
    Tailwind,
    Scss,
    Sass,
    Less,
}

impl Dialect {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Css,
        Self::Tailwind,
        Self::Scss,
        Self::Sass,
        Self::Less,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Css => "css",
            Self::Tailwind => "tailwindcss",
            Self::Scss => "scss",
            Self::Sass => "sass",
            Self::Less => "less",
        }
    }

    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Auto => &["auto"],
            Self::Css => &["css", "pcss"],
            Self::Tailwind => &["tailwindcss", "tailwind"],
            Self::Scss => &["scss"],
            Self::Sass => &["sass"],
            Self::Less => &["less"],
        }
    }

    pub fn parse(value: &str, ignore_case: bool) -> Result<Self, String> {
        let matches = |candidate: &str| {
            if ignore_case {
                candidate.eq_ignore_ascii_case(value)
            } else {
                candidate == value
            }
        };
        Self::ALL
            .into_iter()
            .find(|dialect| dialect.aliases().iter().any(|alias| matches(alias)))
            .ok_or_else(|| {
                format!(
                    "unknown css dialect '{value}'; expected {}",
                    Self::ALL
                        .iter()
                        .map(|dialect| dialect.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }

    /// Detect Tailwind CSS from strong, unambiguous directives, including
    /// `@import` statements that use Tailwind-only options. Markers in comments
    /// and strings are ignored; a dashed-only `@apply --mixin` is a CSS mixin
    /// rather than Tailwind.
    pub fn detect(text: &str) -> Option<Self> {
        let mut cursor = if text.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            0
        };
        let mut statement_start = true;
        let mut parentheses = 0usize;
        let mut brackets = 0usize;
        while cursor < text.len() {
            let rest = &text[cursor..];
            if rest.starts_with("/*") {
                cursor = block_comment_end(text, cursor)?;
                continue;
            }
            if rest.starts_with("//") && parentheses == 0 && brackets == 0 {
                cursor = text[cursor..]
                    .find('\n')
                    .map_or(text.len(), |offset| cursor + offset);
                continue;
            }
            let character = rest.chars().next().expect("cursor is in bounds");
            if character == '"' || character == '\'' {
                cursor = string_end(text, cursor);
                statement_start = false;
                continue;
            }
            if character == '\\' {
                cursor += character.len_utf8();
                if let Some(escaped) = text[cursor..].chars().next() {
                    cursor += escaped.len_utf8();
                }
                statement_start = false;
                continue;
            }
            if character == '@'
                && statement_start
                && parentheses == 0
                && brackets == 0
                && let Some(name_end) = at_keyword_end(text, cursor)
            {
                let name = &text[cursor + 1..name_end];
                if name.eq_ignore_ascii_case("import") {
                    if import_is_tailwind(text, name_end) {
                        return Some(Self::Tailwind);
                    }
                } else if name.eq_ignore_ascii_case("apply") {
                    if apply_has_utility(text, name_end) {
                        return Some(Self::Tailwind);
                    }
                } else if is_tailwind_marker(name) {
                    return Some(Self::Tailwind);
                }
                cursor = name_end;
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
                '{' | '}' => statement_start = true,
                ';' if parentheses == 0 && brackets == 0 => statement_start = true,
                ';' => statement_start = false,
                _ if character.is_whitespace() => {}
                _ => statement_start = false,
            }
            cursor += character.len_utf8();
        }
        None
    }

    pub fn for_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "css" | "pcss" => Some(Self::Css),
            "scss" => Some(Self::Scss),
            "sass" => Some(Self::Sass),
            "less" => Some(Self::Less),
            _ => None,
        }
    }

    pub fn resolve(self, configured: Self, path: &Path) -> Self {
        if configured != Self::Auto {
            return configured;
        }
        if self != Self::Auto {
            return self;
        }
        Self::for_path(path).unwrap_or(Self::Css)
    }

    pub fn syntax(self) -> Syntax {
        match self {
            Self::Auto | Self::Css | Self::Tailwind => Syntax::Css,
            Self::Scss => Syntax::Scss,
            Self::Sass => Syntax::Sass,
            Self::Less => Syntax::Less,
        }
    }
}

impl Config {
    pub fn resolved_dialect(&self, path: &Path) -> Dialect {
        Dialect::Auto.resolve(self.dialect, path)
    }
}

fn is_tailwind_marker(name: &str) -> bool {
    [
        "tailwind",
        "theme",
        "utility",
        "custom-variant",
        "source",
        "plugin",
        "config",
        "reference",
        "variant",
    ]
    .iter()
    .any(|marker| name.eq_ignore_ascii_case(marker))
}

fn at_keyword_end(text: &str, start: usize) -> Option<usize> {
    let mut cursor = start + 1;
    let first = text[cursor..].chars().next()?;
    if !(first.is_ascii_alphabetic() || first == '-' || first == '_' || !first.is_ascii()) {
        return None;
    }
    while cursor < text.len() {
        let character = text[cursor..].chars().next()?;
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

fn import_is_tailwind(text: &str, start: usize) -> bool {
    let cursor = skip_space_and_comments(text, start);
    let Some(rest) = text.get(cursor..) else {
        return false;
    };
    let target_is_tailwind = if rest.starts_with(['"', '\'']) {
        let end = string_end(text, cursor);
        let raw = &text[cursor..end];
        raw.len() >= 2 && is_tailwind_import_target(&raw[1..raw.len() - 1])
    } else if rest
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("url("))
    {
        let Some(inner) = import_url_target(text, cursor) else {
            return false;
        };
        is_tailwind_import_target(inner)
    } else {
        false
    };
    target_is_tailwind || import_has_tailwind_option(text, start)
}

fn import_url_target(text: &str, cursor: usize) -> Option<&str> {
    let mut depth = 1usize;
    let mut index = cursor + 4;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with("/*") {
            index = block_comment_end(text, index)?;
            continue;
        }
        let character = rest.chars().next()?;
        if character == '"' || character == '\'' {
            index = string_end(text, index);
            continue;
        }
        if character == '\\' {
            index += character.len_utf8();
            let escaped = text[index..].chars().next()?;
            index += escaped.len_utf8();
            continue;
        }
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let inner = text[cursor + 4..index].trim();
                    let inner = inner
                        .strip_prefix(['"', '\''])
                        .and_then(|inner| inner.strip_suffix(['"', '\'']))
                        .unwrap_or(inner);
                    return Some(inner);
                }
            }
            _ => {}
        }
        index += character.len_utf8();
    }
    None
}

fn import_has_tailwind_option(text: &str, mut cursor: usize) -> bool {
    let mut depth = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if rest.starts_with("/*") {
            let Some(end) = block_comment_end(text, cursor) else {
                return false;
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
        if character == ';' || character == '}' {
            return false;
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
                    let name = &text[start..cursor];
                    if ["source", "theme", "prefix"]
                        .iter()
                        .any(|option| name.eq_ignore_ascii_case(option))
                    {
                        return true;
                    }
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
    false
}

fn is_tailwind_import_target(target: &str) -> bool {
    target == "tailwindcss" || target.starts_with("tailwindcss/")
}

fn apply_has_utility(text: &str, start: usize) -> bool {
    let mut cursor = start;
    loop {
        cursor = skip_space_and_comments(text, cursor);
        if cursor >= text.len() {
            return false;
        }
        let rest = &text[cursor..];
        let character = rest.chars().next().expect("cursor is in bounds");
        if character == ';' || character == '}' {
            return false;
        }
        let token_start = cursor;
        let mut parentheses = 0usize;
        let mut brackets = 0usize;
        while cursor < text.len() {
            let rest = &text[cursor..];
            if rest.starts_with("/*") {
                cursor = match block_comment_end(text, cursor) {
                    Some(end) => end,
                    None => return false,
                };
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
            if character.is_whitespace() && parentheses == 0 && brackets == 0 {
                break;
            }
            if (character == ';' || character == '}') && parentheses == 0 && brackets == 0 {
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
        let token = &text[token_start..cursor];
        if !token.is_empty() && apply_token_is_utility(token) {
            return true;
        }
        if cursor == token_start {
            cursor += 1;
        }
    }
}

fn apply_token_is_utility(token: &str) -> bool {
    let token = token.trim_matches(',');
    if token.is_empty()
        || token == "!"
        || token.eq_ignore_ascii_case("important")
        || token.eq_ignore_ascii_case("!important")
    {
        return false;
    }
    if let Some(rest) = token.strip_prefix('~')
        && let Some(quote) = rest.chars().next()
        && matches!(quote, '"' | '\'')
        && rest.len() >= 2
        && rest.ends_with(quote)
    {
        return rest[1..rest.len() - 1].split_whitespace().any(|class| {
            let class = class.trim_matches(',');
            !class.is_empty()
                && class != "!"
                && !class.eq_ignore_ascii_case("important")
                && !class.eq_ignore_ascii_case("!important")
                && !class.starts_with("--")
        });
    }
    !token.starts_with("--")
}

#[cfg(test)]
mod tests {
    use super::Dialect;

    #[test]
    fn detects_every_strong_tailwind_marker() {
        for text in [
            "@import \"tailwindcss\";",
            "@import 'tailwindcss/theme.css' layer(theme);",
            "@import url(\"tailwindcss\");",
            "@tailwind base;",
            "@theme {}",
            "@utility tab-4 {}",
            "@custom-variant dark (&:where(.dark, .dark *));",
            "@source inline(\"bg-red-500\");",
            "@plugin \"@tailwindcss/typography\";",
            "@config \"./tailwind.config.js\";",
            "@reference \"./app.css\";",
            "@variant hover {}",
            ".a { @apply p-4 m-2; }",
            ".a { @apply ~\"p-4 m-2\"; }",
        ] {
            assert_eq!(Dialect::detect(text), Some(Dialect::Tailwind), "{text}");
        }
    }

    #[test]
    fn ignores_markers_in_comments_strings_and_dashed_mixins() {
        for text in [
            "/* @tailwind base; @theme {} */",
            ".a { content: \"@import \\\"tailwindcss\\\";\"; }",
            ".a { @apply --mixin; }",
            ".a { --utility: @apply p-4 m-2; }",
            "@theme-color {}",
            "// @theme { --color-x: red; }\n.a { color: red; }",
        ] {
            assert_eq!(Dialect::detect(text), None, "{text}");
        }
    }

    #[test]
    fn important_annotations_do_not_make_a_dashed_mixin_a_tailwind_marker() {
        for text in [
            ".a { @apply --mixin !important; }",
            ".a { @apply --mixin ! important; }",
            ".a { @apply !important; }",
            ".a { @apply ! important; }",
            ".a { @apply ~\"--mixin\"; }",
            ".a { @apply ~\"--mixin !important\"; }",
        ] {
            assert_eq!(Dialect::detect(text), None, "{text}");
        }
        assert_eq!(
            Dialect::detect(".a { @apply --mixin p-4; }"),
            Some(Dialect::Tailwind)
        );
    }

    #[test]
    fn resolved_dialect_honours_the_configured_dialect() {
        use std::path::Path;

        let config = crate::config::Config {
            dialect: Dialect::Tailwind,
            ..crate::config::Config::default()
        };
        assert_eq!(
            config.resolved_dialect(Path::new("style.css")),
            Dialect::Tailwind
        );
        assert_eq!(
            crate::config::Config::default().resolved_dialect(Path::new("style.scss")),
            Dialect::Scss
        );
    }

    #[test]
    fn import_targets_need_a_tailwind_package_boundary() {
        for text in [
            "@import \"tailwindcss-animate\";",
            "@import \"my-tailwindcss\";",
            "@import \"./tailwindcss.css\";",
        ] {
            assert_eq!(Dialect::detect(text), None, "{text}");
        }
        for text in [
            "@import \"tailwindcss\";",
            "@import \"tailwindcss/theme.css\";",
            "@import url(tailwindcss/utilities.css);",
            "@import \"./local.css\" source(none);",
            "@import \"./local.css\" theme(inline);",
            "@import \"./local.css\" prefix(tw);",
        ] {
            assert_eq!(Dialect::detect(text), Some(Dialect::Tailwind), "{text}");
        }
        for text in [
            "@import \"./local.css\" layer(theme);",
            "@import \"./local.css\" supports(display: flex);",
        ] {
            assert_eq!(Dialect::detect(text), None, "{text}");
        }
    }
}
