
use std::cmp::Ordering;

use biome_rowan::{AstNode, SyntaxNodeText, Text, TextRange, TextSize, TokenText};
use biome_tailwind_syntax::{
    AnyTwModifier, AnyTwValue, AnyTwVariant, AnyTwVariantSegment, TwFullCandidate,
    TwVariantSegmentList,
};

use super::design_system::{TailwindDesignSystem, ThemeLookup};
use super::preset::{BREAKPOINT_VALUES, CONTAINER_VALUES, VARIANTS};
use super::preset_types::{ThemeNamespace, VariantCompare, VariantEntry, VariantKind};

#[derive(Clone, Debug)]
pub(crate) enum VariantKey {
    Static(&'static str),
    Functional {
        root: &'static str,
        value: Option<VariantValue>,
    },
    Compound {
        root: &'static str,
        variant: Box<Self>,
        modifier: Option<SyntaxNodeText>,
    },
    Custom {
        index: u16,
    },
    Arbitrary(Text),
}

impl PartialEq for VariantKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for VariantKey {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum VariantValue {
    Named(Text),
    Arbitrary(Text),
    Length(Text),
}

#[derive(Clone, Debug)]
enum VariantSegment {
    Named(TokenText),
    Arbitrary(Text),
    CssVariable,
}

pub(crate) fn variant_keys_from_candidate(
    candidate: &TwFullCandidate,
    design: &TailwindDesignSystem,
) -> Option<Vec<VariantKey>> {
    let mut variants = Vec::new();
    for variant in candidate.variants() {
        variants.push(variant_key_from_variant(&variant.ok()?, design)?);
    }
    Some(variants)
}

fn variant_key_from_variant(
    variant: &AnyTwVariant,
    design: &TailwindDesignSystem,
) -> Option<VariantKey> {
    match variant {
        AnyTwVariant::TwArbitraryVariant(variant) => Some(VariantKey::Arbitrary(
            variant.selector_token().ok()?.token_text_trimmed().into(),
        )),
        AnyTwVariant::TwVariantExpression(expression) => {
            let mut segments = variant_segments(expression.segments())?;
            if let Some(glued) = expression.glued_value() {
                segments.push(VariantSegment::Arbitrary(
                    glued.value_token().ok()?.token_text_trimmed().into(),
                ));
            }
            let key = variant_key_from_segments(&segments, design)?;
            match expression.modifier() {
                None => Some(key),
                Some(modifier) => attach_modifier(key, &modifier),
            }
        }
        AnyTwVariant::TwBogusVariant(_) => None,
    }
}

fn attach_modifier(key: VariantKey, modifier: &AnyTwModifier) -> Option<VariantKey> {
    let value = modifier_value(modifier)?;
    match key {
        VariantKey::Compound { root, variant, .. } if matches!(root, "group" | "peer") => {
            Some(VariantKey::Compound {
                root,
                variant,
                modifier: Some(value),
            })
        }
        VariantKey::Functional { root, value } if root.starts_with('@') => {
            Some(VariantKey::Functional { root, value })
        }
        _ => None,
    }
}

fn modifier_value(modifier: &AnyTwModifier) -> Option<SyntaxNodeText> {
    let AnyTwModifier::TwModifier(modifier) = modifier else {
        return None;
    };
    match modifier.value().ok()? {
        AnyTwValue::TwArbitraryValue(value) => Some(value.value().syntax().text_trimmed()),
        AnyTwValue::TwPercentageValue(_) | AnyTwValue::TwBogusValue(_) => None,
        value => Some(value.syntax().text_trimmed()),
    }
}

fn variant_segments(segments: TwVariantSegmentList) -> Option<Vec<VariantSegment>> {
    let mut result = Vec::new();
    for segment in segments {
        let segment = segment.ok()?;
        result.push(match segment {
            AnyTwVariantSegment::TwNamedVariantSegment(segment) => {
                VariantSegment::Named(segment.value_token().ok()?.token_text_trimmed())
            }
            AnyTwVariantSegment::TwArbitraryVariantSegment(segment) => {
                VariantSegment::Arbitrary(segment.value_token().ok()?.token_text_trimmed().into())
            }
            AnyTwVariantSegment::TwCssVariableVariantSegment(_) => VariantSegment::CssVariable,
            AnyTwVariantSegment::TwBogusVariantSegment(_) => return None,
        });
    }
    Some(result)
}

fn variant_key_from_segments(
    segments: &[VariantSegment],
    design: &TailwindDesignSystem,
) -> Option<VariantKey> {
    match segments.first()? {
        VariantSegment::Arbitrary(selector) if segments.len() == 1 => {
            Some(VariantKey::Arbitrary(selector.clone()))
        }
        VariantSegment::Named(name) => {
            if let Some(key) = custom_variant(segments, design) {
                return Some(key);
            }
            let Some((root, entry, value_segments)) = variant_root_from_segments(segments) else {
                return glued_container_variant(name, design);
            };
            match entry.kind {
                VariantKind::Static if value_segments.is_empty() => {
                    if entry.compare == VariantCompare::BreakpointAsc {
                        return match design.theme_lookup(ThemeNamespace::Breakpoint, root) {
                            ThemeLookup::Defined(length) => Some(min_width_variant(length)),
                            ThemeLookup::Removed => None,
                            ThemeLookup::Default => Some(VariantKey::Static(root)),
                        };
                    }
                    Some(VariantKey::Static(root))
                }
                VariantKind::Functional => {
                    let value = variant_value_from_segments(value_segments)?;
                    let value = resolve_size_value(entry.compare, value, design)?;
                    if !length_value_resolves(entry.compare, &value) {
                        return None;
                    }
                    Some(VariantKey::Functional {
                        root,
                        value: Some(value),
                    })
                }
                VariantKind::Compound => Some(VariantKey::Compound {
                    root,
                    variant: Box::new(variant_key_from_segments(value_segments, design)?),
                    modifier: None,
                }),
                VariantKind::Static => None,
            }
        }
        VariantSegment::Arbitrary(_) | VariantSegment::CssVariable => None,
    }
}

fn custom_variant(
    segments: &[VariantSegment],
    design: &TailwindDesignSystem,
) -> Option<VariantKey> {
    if design.is_default() {
        return None;
    }
    let mut name = String::new();
    for segment in segments {
        let VariantSegment::Named(segment) = segment else {
            return None;
        };
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(segment.text());
    }
    if VARIANTS.contains_key(name.as_str()) {
        return None;
    }
    if let Some(index) = design.variant(&name) {
        return Some(VariantKey::Custom { index });
    }
    match design.theme_lookup(ThemeNamespace::Breakpoint, &name) {
        ThemeLookup::Defined(length) => Some(min_width_variant(length)),
        ThemeLookup::Removed | ThemeLookup::Default => None,
    }
}

fn min_width_variant(length: &str) -> VariantKey {
    VariantKey::Functional {
        root: "min",
        value: Some(VariantValue::Length(length.to_string().into())),
    }
}

fn resolve_size_value(
    compare: VariantCompare,
    value: VariantValue,
    design: &TailwindDesignSystem,
) -> Option<VariantValue> {
    let namespace = match compare {
        VariantCompare::Default => return Some(value),
        VariantCompare::BreakpointAsc | VariantCompare::BreakpointDesc => {
            ThemeNamespace::Breakpoint
        }
        VariantCompare::ContainerAsc | VariantCompare::ContainerDesc => ThemeNamespace::Container,
    };
    let VariantValue::Named(name) = &value else {
        return Some(value);
    };
    match design.theme_lookup(namespace, name.text()) {
        ThemeLookup::Defined(length) => Some(VariantValue::Length(length.to_string().into())),
        ThemeLookup::Removed => None,
        ThemeLookup::Default => Some(value),
    }
}

const LONGEST_VARIANT_NAME: usize = 24;

fn variant_root_from_segments(
    segments: &[VariantSegment],
) -> Option<(&'static str, &'static VariantEntry, &[VariantSegment])> {
    let mut buf = [0u8; LONGEST_VARIANT_NAME];
    let mut len = 0;
    let mut best = None;

    for (index, segment) in segments.iter().enumerate() {
        let VariantSegment::Named(segment) = segment else {
            break;
        };
        let segment = segment.text();
        let start = if index == 0 { 0 } else { len + 1 };
        let end = start + segment.len();
        if end > LONGEST_VARIANT_NAME {
            break;
        }
        if index != 0 {
            buf[len] = b'-';
        }
        buf[start..end].copy_from_slice(segment.as_bytes());
        len = end;

        let probe = str::from_utf8(&buf[..len]).ok()?;
        if let Some((&name, entry)) = VARIANTS.get_entry(probe) {
            best = Some((name, entry, index + 1));
        }
    }

    let (name, entry, rest_index) = best?;
    Some((name, entry, &segments[rest_index..]))
}

fn glued_container_variant(name: &TokenText, design: &TailwindDesignSystem) -> Option<VariantKey> {
    let value = name.text().strip_prefix('@')?;
    match design.theme_lookup(ThemeNamespace::Container, value) {
        ThemeLookup::Defined(length) => {
            return Some(VariantKey::Functional {
                root: "@",
                value: Some(VariantValue::Length(length.to_string().into())),
            });
        }
        ThemeLookup::Removed => return None,
        ThemeLookup::Default => {}
    }
    if !CONTAINER_VALUES.contains_key(value) {
        return None;
    }
    let value = name
        .clone()
        .slice(TextRange::new(TextSize::from(1), name.len()));
    Some(VariantKey::Functional {
        root: "@",
        value: Some(VariantValue::Named(value.into())),
    })
}

fn length_value_resolves(compare: VariantCompare, value: &VariantValue) -> bool {
    let map = match compare {
        VariantCompare::Default => return true,
        VariantCompare::BreakpointAsc | VariantCompare::BreakpointDesc => &BREAKPOINT_VALUES,
        VariantCompare::ContainerAsc | VariantCompare::ContainerDesc => &CONTAINER_VALUES,
    };
    match value {
        VariantValue::Named(name) => map.contains_key(name.text()),
        VariantValue::Arbitrary(text) | VariantValue::Length(text) => !text.text().contains("var("),
    }
}

fn variant_value_from_segments(segments: &[VariantSegment]) -> Option<VariantValue> {
    match segments {
        [VariantSegment::Named(value)] => Some(VariantValue::Named(value.clone().into())),
        [VariantSegment::Arbitrary(value)] => Some(VariantValue::Arbitrary(value.clone())),
        // HACK: The grammar splits a dashed bare value on every `-`, so
        [_, _, ..] => {
            let mut value = String::new();
            for segment in segments {
                let VariantSegment::Named(segment) = segment else {
                    return None;
                };
                if !value.is_empty() {
                    value.push('-');
                }
                value.push_str(segment.text());
            }
            Some(VariantValue::Named(value.into()))
        }
        _ => None,
    }
}

impl Ord for VariantKey {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Arbitrary(left), Self::Arbitrary(right)) => {
                decoded_chars(left.text().chars()).cmp(decoded_chars(right.text().chars()))
            }
            (Self::Arbitrary(_), _) => Ordering::Greater,
            (_, Self::Arbitrary(_)) => Ordering::Less,
            (Self::Custom { index: left, .. }, Self::Custom { index: right, .. }) => {
                left.cmp(right)
            }
            (Self::Custom { .. }, _) => Ordering::Greater,
            (_, Self::Custom { .. }) => Ordering::Less,
            _ => compare_registered_variant_keys(self, other),
        }
    }
}

impl PartialOrd for VariantKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn decoded_chars<I: Iterator<Item = char>>(chars: I) -> impl Iterator<Item = char> {
    let mut chars = chars.peekable();
    std::iter::from_fn(move || {
        Some(match chars.next()? {
            '\\' if chars.peek() == Some(&'_') => {
                chars.next();
                '_'
            }
            '_' => ' ',
            c => c,
        })
    })
}

fn compare_registered_variant_keys(left: &VariantKey, right: &VariantKey) -> Ordering {
    let Some(left_entry) = variant_entry(left) else {
        return Ordering::Greater;
    };
    let Some(right_entry) = variant_entry(right) else {
        return Ordering::Less;
    };

    left_entry
        .order
        .cmp(&right_entry.order)
        .then_with(|| compare_same_order_variant_keys(left, left_entry, right, right_entry))
}

fn compare_same_order_variant_keys(
    left: &VariantKey,
    left_entry: &VariantEntry,
    right: &VariantKey,
    right_entry: &VariantEntry,
) -> Ordering {
    if let (
        VariantKey::Compound {
            variant: left_variant,
            modifier: left_modifier,
            ..
        },
        VariantKey::Compound {
            variant: right_variant,
            modifier: right_modifier,
            ..
        },
    ) = (left, right)
    {
        return left_variant
            .cmp(right_variant)
            .then_with(|| compare_modifiers(left_modifier.as_ref(), right_modifier.as_ref()));
    }

    if left_entry.compare != VariantCompare::Default && left_entry.compare == right_entry.compare {
        return compare_lengths(left, right, left_entry.compare);
    }

    variant_root(left)
        .cmp(variant_root(right))
        .then_with(|| compare_functional_values(left, right))
}

fn compare_modifiers(left: Option<&SyntaxNodeText>, right: Option<&SyntaxNodeText>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => decoded_chars(left.chars()).cmp(decoded_chars(right.chars())),
    }
}

fn compare_lengths(left: &VariantKey, right: &VariantKey, compare: VariantCompare) -> Ordering {
    let ascending = matches!(
        compare,
        VariantCompare::BreakpointAsc | VariantCompare::ContainerAsc
    );
    let container = matches!(
        compare,
        VariantCompare::ContainerAsc | VariantCompare::ContainerDesc
    );
    match (
        resolved_length(left, container),
        resolved_length(right, container),
    ) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) if ascending => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) if ascending => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) => compare_length_values(left, right, ascending),
    }
}

fn resolved_length(key: &VariantKey, container: bool) -> Option<&str> {
    let map = if container {
        &CONTAINER_VALUES
    } else {
        &BREAKPOINT_VALUES
    };
    match key {
        VariantKey::Static(root) => map.get(root).copied(),
        VariantKey::Functional {
            value: Some(VariantValue::Named(name)),
            ..
        } => map.get(name.text()).copied(),
        VariantKey::Functional {
            value: Some(VariantValue::Arbitrary(text) | VariantValue::Length(text)),
            ..
        } => Some(text.text()),
        _ => None,
    }
}

fn compare_length_values(left: &str, right: &str, ascending: bool) -> Ordering {
    if left == right {
        return Ordering::Equal;
    }
    let unit_ordering = unit_chars(left).cmp(unit_chars(right));
    if unit_ordering != Ordering::Equal {
        return unit_ordering;
    }
    match (leading_integer(left), leading_integer(right)) {
        (Some(left), Some(right)) if ascending => left.cmp(&right),
        (Some(left), Some(right)) => right.cmp(&left),
        _ => left.cmp(right),
    }
}

fn unit_chars(value: &str) -> impl Iterator<Item = char> + '_ {
    let (prefix, strip_digits) = match value.find('(') {
        Some(index) => (&value[..index], false),
        None => (value, true),
    };
    prefix
        .chars()
        .filter(move |c| !strip_digits || !matches!(c, '0'..='9' | '.'))
}

fn leading_integer(value: &str) -> Option<i64> {
    let value = value.trim_start();
    let (negative, digits) = match value.as_bytes().first() {
        Some(b'-') => (true, &value[1..]),
        Some(b'+') => (false, &value[1..]),
        _ => (false, value),
    };
    let end = digits
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let magnitude: i64 = digits[..end].parse().ok()?;
    Some(if negative { -magnitude } else { magnitude })
}

fn compare_functional_values(left: &VariantKey, right: &VariantKey) -> Ordering {
    match (variant_value(left), variant_value(right)) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => left.cmp(right),
    }
}

fn variant_entry(key: &VariantKey) -> Option<&'static VariantEntry> {
    VARIANTS.get(variant_root(key))
}

fn variant_root(key: &VariantKey) -> &str {
    match key {
        VariantKey::Static(root)
        | VariantKey::Functional { root, .. }
        | VariantKey::Compound { root, .. } => root,
        VariantKey::Custom { .. } | VariantKey::Arbitrary(_) => "",
    }
}

fn variant_value(key: &VariantKey) -> Option<&VariantValue> {
    match key {
        VariantKey::Functional { value, .. } => value.as_ref(),
        _ => None,
    }
}

impl Ord for VariantValue {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Named(left), Self::Named(right)) => left.cmp(right),
            (Self::Arbitrary(left), Self::Arbitrary(right))
            | (Self::Length(left), Self::Length(right)) => left.cmp(right),
            (Self::Named(_), _) => Ordering::Less,
            (_, Self::Named(_)) => Ordering::Greater,
            (Self::Arbitrary(_), Self::Length(_)) => Ordering::Less,
            (Self::Length(_), Self::Arbitrary(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for VariantValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_variant_name_fits_the_root_probe_buffer() {
        let longest = VARIANTS.keys().map(|name| name.len()).max().unwrap();
        assert!(
            longest <= LONGEST_VARIANT_NAME,
            "a registered variant name is {longest} bytes; grow LONGEST_VARIANT_NAME"
        );
    }

    #[test]
    fn leading_integer_matches_parse_int() {
        assert_eq!(leading_integer("40rem"), Some(40));
        assert_eq!(leading_integer("600px"), Some(600));
        assert_eq!(leading_integer("+5"), Some(5));
        assert_eq!(leading_integer("-12px"), Some(-12));
        assert_eq!(leading_integer(" 600px"), Some(600));
        assert_eq!(leading_integer("24.5rem"), Some(24));
        assert_eq!(leading_integer(".5rem"), None);
        assert_eq!(leading_integer("px"), None);
        assert_eq!(leading_integer(""), None);
    }

    fn unit_of(value: &str) -> String {
        unit_chars(value).collect()
    }

    #[test]
    fn unit_chars_strip_digits_or_stop_at_a_paren() {
        assert_eq!(unit_of("40rem"), "rem");
        assert_eq!(unit_of("1.5rem"), "rem");
        assert_eq!(unit_of("15xyz"), "xyz");
        assert_eq!(unit_of("100%"), "%");
        assert_eq!(unit_of("calc(100px+1px)"), "calc");
    }

    #[test]
    fn length_values_compare_by_unit_text_then_magnitude() {
        assert_eq!(
            compare_length_values("600px", "40rem", true),
            Ordering::Less
        );
        assert_eq!(
            compare_length_values("900px", "24rem", false),
            Ordering::Less
        );
        assert_eq!(
            compare_length_values("900px", "100px", false),
            Ordering::Less
        );
        assert_eq!(
            compare_length_values("24rem", "24.5rem", true),
            Ordering::Equal
        );
        assert_eq!(
            compare_length_values(".5rem", "24rem", true),
            Ordering::Less
        );
    }

    fn decoded(text: &str) -> String {
        decoded_chars(text.chars()).collect()
    }

    #[test]
    fn decoded_chars_unescape_underscores() {
        assert_eq!(decoded("&_p"), "& p");
        assert_eq!(decoded(r"&\_p"), "&_p");
        assert_eq!(decoded(r"a\__b"), "a_ b");
        assert!(decoded("&_p") < decoded("&.a"));
        assert!(decoded("&.a") < decoded("&>p"));
    }
}
