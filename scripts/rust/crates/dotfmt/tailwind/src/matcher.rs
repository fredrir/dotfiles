
use std::collections::HashSet;

use regex::{Regex, RegexBuilder};

const SIZE_LIMIT: usize = 1 << 20;

const NEST_LIMIT: u32 = 64;

#[derive(Clone, Debug)]
pub enum Pattern {
    Literal(String),
    Regex(Regex),
}

impl Pattern {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim_ascii();
        if !trimmed.starts_with('/') {
            return Ok(Self::Literal(trimmed.to_owned()));
        }
        let characters: Vec<char> = trimmed.chars().collect();
        let Some(close) = close_regex(&characters, 0) else {
            if characters[1..].contains(&'/') {
                return Err(format!(
                    "invalid pattern {raw:?}: no closing `/` with valid flags"
                ));
            }
            return Ok(Self::Literal(trimmed.to_owned()));
        };
        let flags_end = flags_end(&characters, close + 1);
        let trailing: String = characters[flags_end..].iter().collect();
        if !trailing.trim_ascii().is_empty() {
            return Err(format!(
                "invalid pattern {raw:?}: unexpected {trailing:?} after flags"
            ));
        }
        let body: String = characters[1..close].iter().collect();
        let mut builder = RegexBuilder::new(&anchor(&body));
        builder.size_limit(SIZE_LIMIT).nest_limit(NEST_LIMIT);
        let flags = &characters[close + 1..flags_end];
        if flags.len() > 1 {
            return Err(format!("invalid pattern {raw:?}: duplicate flag `i`"));
        }
        if !flags.is_empty() {
            builder.case_insensitive(true);
        }
        builder
            .build()
            .map(Self::Regex)
            .map_err(|error| format!("invalid pattern {raw:?}: {error}"))
    }

    pub fn matches(&self, name: &str) -> bool {
        match self {
            Self::Literal(literal) => literal == name,
            Self::Regex(regex) => regex.is_match(name),
        }
    }

    pub fn is_regex(&self) -> bool {
        matches!(self, Self::Regex(_))
    }
}

fn anchor(body: &str) -> String {
    let explicit = has_start_anchor(body) || has_end_anchor(body);
    let mut source = String::with_capacity(body.len() + 6);
    if !explicit {
        source.push('^');
    }
    source.push_str("(?:");
    source.push_str(body);
    source.push(')');
    if !explicit {
        source.push('$');
    }
    source
}

fn has_start_anchor(body: &str) -> bool {
    body.starts_with('^')
}

fn has_end_anchor(body: &str) -> bool {
    body.ends_with('$') && !body.ends_with("\\$")
}

fn flags_end(characters: &[char], start: usize) -> usize {
    let mut end = start;
    while end < characters.len() && characters[end].is_ascii_alphabetic() {
        end += 1;
    }
    end
}

fn close_regex(characters: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    let mut index = start + 1;
    while index < characters.len() {
        let character = characters[index];
        if escaped {
            escaped = false;
            index += 1;
            continue;
        }
        match character {
            '\\' => {
                escaped = true;
                index += 1;
                continue;
            }
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = depth.saturating_sub(1),
            '/' if depth == 0 => {
                let end = flags_end(characters, index + 1);
                let closes = match characters.get(end) {
                    None => true,
                    Some(character) => *character == ',' || character.is_whitespace(),
                };
                if closes
                    && characters[index + 1..end]
                        .iter()
                        .all(|character| *character == 'i')
                {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

pub fn split_patterns(value: &str) -> Vec<String> {
    let characters: Vec<char> = value.chars().collect();
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut escaped = false;
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        index += 1;
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => {
                current.push(character);
                escaped = true;
            }
            '/' if current.trim().is_empty() => {
                current.push(character);
                let Some(close) = close_regex(&characters, index - 1) else {
                    continue;
                };
                for character in &characters[index..=close] {
                    current.push(*character);
                }
                index = close + 1;
                let end = flags_end(&characters, index);
                for character in &characters[index..end] {
                    current.push(*character);
                }
                index = end;
            }
            '[' | '(' | '{' => {
                current.push(character);
                depth += 1;
            }
            ']' | ')' | '}' => {
                current.push(character);
                depth = depth.saturating_sub(1);
            }
            ',' if depth == 0 => {
                push_item(&mut items, &current);
                current.clear();
            }
            _ => current.push(character),
        }
    }
    push_item(&mut items, &current);
    items
}

fn push_item(items: &mut Vec<String>, current: &str) {
    let item = current.trim();
    if !item.is_empty() {
        items.push(item.to_owned());
    }
}

#[derive(Clone, Debug, Default)]
pub struct Matchers {
    patterns: Vec<Pattern>,
}

impl Matchers {
    pub fn new(patterns: &[String]) -> Result<Self, Vec<String>> {
        let mut compiled = Vec::with_capacity(patterns.len());
        let mut errors = Vec::new();
        for raw in patterns {
            match Pattern::parse(raw) {
                Ok(pattern) => compiled.push(pattern),
                Err(message) => errors.push(message),
            }
        }
        if errors.is_empty() {
            Ok(Self { patterns: compiled })
        } else {
            Err(errors)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    pub fn expand(&self, identifiers: &[String]) -> Vec<String> {
        let mut expanded: Vec<String> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for pattern in &self.patterns {
            if let Pattern::Literal(literal) = pattern
                && seen.insert(literal.as_str())
            {
                expanded.push(literal.clone());
            }
        }
        for pattern in &self.patterns {
            let Pattern::Regex(regex) = pattern else {
                continue;
            };
            for identifier in identifiers {
                if regex.is_match(identifier) && seen.insert(identifier.as_str()) {
                    expanded.push(identifier.clone());
                }
            }
        }
        expanded
    }

    pub fn matches(&self, name: &str) -> bool {
        self.patterns.iter().any(|pattern| pattern.matches(name))
    }
}

#[cfg(test)]
mod tests {
    use super::{Matchers, Pattern, split_patterns};
    use crate::config::Config;

    fn patterns(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|entry| (*entry).to_owned()).collect()
    }

    fn matchers(entries: &[&str]) -> Matchers {
        Matchers::new(&patterns(entries)).expect("patterns compile")
    }

    fn identifiers(entries: &[&str]) -> Vec<String> {
        patterns(entries)
    }

    #[test]
    fn literals_match_exactly_and_case_sensitively() {
        let compiled = matchers(&["class", "className"]);
        assert_eq!(compiled.len(), 2);
        assert!(compiled.matches("class"));
        assert!(compiled.matches("className"));
        assert!(!compiled.matches("Class"));
        assert!(!compiled.matches("classname"));
        assert!(!compiled.matches("classList"));
    }

    #[test]
    fn parses_regex_literals_and_classifies_entries() {
        for (raw, regex) in [
            ("/^.*Props$/", true),
            ("/^\\w+Props$/i", true),
            ("/x{1,3}/", true),
            ("/a/b/i", true),
            ("/^data-tw-/", true),
            ("class", false),
            ("cn", false),
            ("/", false),
            ("/class", false),
            ("tw/", false),
        ] {
            let pattern = Pattern::parse(raw).unwrap();
            assert_eq!(pattern.is_regex(), regex, "{raw}");
        }
        assert!(matches!(
            Pattern::parse("/^data-tw-/").unwrap(),
            Pattern::Regex(_)
        ));
        assert!(matches!(Pattern::parse("/").unwrap(), Pattern::Literal(_)));
    }

    #[test]
    fn split_patterns_uses_the_same_closing_rule_as_parse() {
        for (value, expected) in [
            ("/a/i", vec!["/a/i"]),
            ("/a/ii", vec!["/a/ii"]),
            ("/a/b,c/", vec!["/a/b,c/"]),
            ("/a\\/b/", vec!["/a\\/b/"]),
            ("/a/xy,/b/", vec!["/a/xy,/b/"]),
            ("/a/xy, /b/", vec!["/a/xy, /b/"]),
            ("/a/xy,cn", vec!["/a/xy", "cn"]),
            ("/a/g", vec!["/a/g"]),
            ("cn,/a,/b", vec!["cn", "/a", "/b"]),
            ("cn,/a,/b/", vec!["cn", "/a,/b/"]),
            ("cn, [ngClass]", vec!["cn", "[ngClass]"]),
            ("/", vec!["/"]),
            ("//", vec!["//"]),
            ("", Vec::new()),
        ] {
            assert_eq!(split_patterns(value), expected, "{value:?}");
        }

        let pattern = Pattern::parse("/a/b,c/").unwrap();
        assert!(pattern.is_regex());
        assert!(pattern.matches("a/b,c"));
        let pattern = Pattern::parse("/a/xy,/b/").unwrap();
        assert!(pattern.is_regex());
        assert!(pattern.matches("a/xy,/b"));
        assert!(!pattern.matches("a/xy"));
        assert!(!pattern.matches("b"));
        let error = Pattern::parse("/a/xy,cn").unwrap_err();
        assert!(error.contains("no closing `/` with valid flags"), "{error}");
        let error = Pattern::parse("/a/g").unwrap_err();
        assert!(error.contains("no closing `/` with valid flags"), "{error}");
    }

    #[test]
    fn duplicate_flags_are_rejected() {
        let error = Pattern::parse("/a/ii").unwrap_err();
        assert!(error.contains("duplicate flag"), "{error}");
        assert!(error.contains("/a/ii"), "{error}");
        assert!(Pattern::parse("/a/i").is_ok());
    }

    #[test]
    fn anchored_regex_rejects_substrings_and_extra_characters() {
        let compiled = matchers(&["/^.*Props$/", "/^data-tw-/", "/class/"]);
        assert!(compiled.matches("NavProps"));
        assert!(compiled.matches("Props"));
        assert!(!compiled.matches("PropsNav"));
        assert!(compiled.matches("data-tw-card"));
        assert!(!compiled.matches("xdata-tw-card"));
        assert!(compiled.matches("class"));
        assert!(!compiled.matches("myClassList"));
        assert!(!compiled.matches("className"));
        assert!(!compiled.matches("x-class"));
        assert!(!compiled.matches("classy"));
    }

    #[test]
    fn explicit_anchors_opt_out_of_whole_name_matching() {
        assert!(!matchers(&["/data-tw/"]).matches("data-tw-card"));
        assert!(matchers(&["/^data-tw/"]).matches("data-tw-card"));
        assert!(matchers(&["/tw-card$/"]).matches("data-tw-card"));
        assert!(!matchers(&["/tw-card$/"]).matches("data-tw-card-x"));
        assert!(matchers(&["/^data-tw-.*/"]).matches("data-tw-card"));
        let escaped = matchers(&["/data\\$/"]);
        assert!(escaped.matches("data$"));
        assert!(!escaped.matches("data$x"));
    }

    #[test]
    fn case_insensitive_flag_is_supported() {
        let compiled = matchers(&["/^\\w+Props$/i"]);
        assert!(compiled.matches("navProps"));
        assert!(compiled.matches("navprops"));
        assert!(compiled.matches("NAVPROPS"));
        assert!(!compiled.matches("navPropsExtra"));

        let sensitive = matchers(&["/^\\w+Props$/"]);
        assert!(sensitive.matches("navProps"));
        assert!(!sensitive.matches("navprops"));
    }

    #[test]
    fn commas_inside_a_pattern_survive_the_setting_parser() {
        let listed = Config::list("/x{1,3}/, class, /^tw[A-Z]\\w*$/");
        assert_eq!(listed, ["/x{1,3}/", "class", "/^tw[A-Z]\\w*$/"]);
        let compiled = Matchers::new(&listed).unwrap();
        assert!(compiled.matches("x"));
        assert!(compiled.matches("xx"));
        assert!(compiled.matches("xxx"));
        assert!(!compiled.matches("xxxx"));
        assert!(compiled.matches("class"));
        assert!(compiled.matches("twCard"));
    }

    #[test]
    fn invalid_patterns_report_every_error_in_input_order() {
        let errors = Matchers::new(&patterns(&["class", "/(/", "/x/q", "cn"])).unwrap_err();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("/(/") && errors[0].contains("invalid pattern"));
        assert!(errors[1].contains("/x/q"));
        assert!(
            errors[1].contains("no closing `/` with valid flags"),
            "{}",
            errors[1]
        );

        let single = Pattern::parse("/(/").unwrap_err();
        assert!(single.contains("/(/"), "{single}");
    }

    #[test]
    fn empty_configuration_is_a_valid_empty_matcher() {
        let compiled = Matchers::new(&[]).unwrap();
        assert!(compiled.is_empty());
        assert_eq!(compiled.len(), 0);
        assert!(!compiled.matches("class"));
        assert!(!compiled.matches(""));
        assert!(compiled.expand(&identifiers(&["class", "cn"])).is_empty());

        let blank = Matchers::new(&patterns(&[""])).unwrap();
        assert!(!blank.is_empty());
        assert!(!blank.matches("class"));
    }

    #[test]
    fn expand_lists_literals_then_regex_hits_without_duplicates() {
        let compiled = matchers(&["tw", "/^data-/", "class", "/^data-/", "tw"]);
        let expanded = compiled.expand(&identifiers(&["data-a", "x", "data-b", "tw", "class"]));
        assert_eq!(expanded, ["tw", "class", "data-a", "data-b"]);
    }

    #[test]
    fn expand_preserves_literal_configuration_order() {
        let compiled = matchers(&["zebra", "alpha", "middle"]);
        assert_eq!(
            compiled.expand(&identifiers(&["class"])),
            ["zebra", "alpha", "middle"]
        );
    }

    #[test]
    fn expand_without_regexes_ignores_identifiers() {
        let compiled = matchers(&["class"]);
        assert_eq!(compiled.expand(&identifiers(&["data-a"])), ["class"]);
        assert!(compiled.expand(&[]).len() == 1);
    }

    #[test]
    fn matchers_are_cheap_to_clone_and_keep_matching() {
        let compiled = matchers(&["/^data-/", "class"]);
        let cloned = compiled.clone();
        assert!(cloned.matches("data-x"));
        assert_eq!(cloned.len(), compiled.len());
    }
}
