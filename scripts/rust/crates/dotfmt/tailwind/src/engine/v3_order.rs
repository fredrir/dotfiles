
use std::cmp::Ordering;

use super::design_system::TailwindDesignSystem;
use super::preset_v3::{V3_COLOURS, V3_KEYWORD_SETS, V3_ROOTS, V3_STATIC_RANKS, V3_VARIANTS};

#[derive(Clone, Copy, Debug)]
pub(super) enum V3Values {
    Colour,
    Percentage,
    Keywords(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum V3Arbitrary {
    Colour,
    Length,
    Percentage,
    Image,
    Size,
    Position,
    Family,
    Shadow,
    Any,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct V3Branch {
    pub(super) rank: u32,
    pub(super) values: V3Values,
    pub(super) arbitrary: V3Arbitrary,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct V3Root {
    pub(super) branches: &'static [V3Branch],
    pub(super) negative: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct V3Placement {
    pub(crate) rank: u32,
    pub(crate) variants: V3VariantWeight,
    pub(crate) screen: Option<V3Screen>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct V3Screen {
    pub(crate) descending: bool,
    pub(crate) value: i64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct V3VariantWeight([u64; 4]);

const V3_MAX_VARIANT_BIT: u16 = 255;

const V3_PROJECT_UTILITY_RANK: u32 = 4_000_000;

impl V3VariantWeight {
    fn insert(&mut self, bit: u16) {
        let bit = bit.min(V3_MAX_VARIANT_BIT);
        self.0[usize::from(bit / 64)] |= 1u64 << (bit % 64);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }

    pub(crate) fn cmp(&self, other: &Self) -> Ordering {
        for index in (0..self.0.len()).rev() {
            match self.0[index].cmp(&other.0[index]) {
                Ordering::Equal => {}
                ordering => return ordering,
            }
        }
        Ordering::Equal
    }
}

pub(crate) fn place(
    candidate: &str,
    design: &TailwindDesignSystem,
    prefix: Option<&str>,
) -> Option<V3Placement> {
    let mut segments = split_variants(candidate);
    let core = segments.pop()?;
    if core.is_empty() {
        return None;
    }

    let mut weight = V3VariantWeight::default();
    let mut screen = None;
    let mut screen_count = 0usize;
    for segment in &segments {
        weight.insert(variant_bit(segment, design)?);
        if let Some(found) = screen_of(segment) {
            screen_count += 1;
            screen = Some(found);
        }
    }
    if screen_count > 1 {
        screen = None;
    }

    let core = core.strip_prefix('!').unwrap_or(core);
    let (negative, core) = match core.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, core),
    };
    let core = match prefix {
        Some(prefix) => core.strip_prefix(prefix).filter(|rest| !rest.is_empty())?,
        None => core,
    };

    if let Some(rank) = V3_STATIC_RANKS.get(core) {
        return (!negative).then_some(V3Placement {
            rank: *rank,
            variants: weight,
            screen,
        });
    }

    if design.is_project_utility(core)
        || (!negative && design.project_functional_root(core).is_some())
    {
        return Some(V3Placement {
            rank: V3_PROJECT_UTILITY_RANK,
            variants: weight,
            screen,
        });
    }

    let body = core;
    let mut ends = top_level_boundaries(body);
    ends.push(body.len());
    for end in ends.into_iter().rev() {
        let root_name = &body[..end];
        let Some(root) = V3_ROOTS.get(root_name) else {
            continue;
        };
        if negative && !root.negative {
            return None;
        }
        let rest = &body[end..];
        let value = rest.strip_prefix('-').unwrap_or(rest);
        let rank = branch_rank(root, value)?;
        return Some(V3Placement {
            rank,
            variants: weight,
            screen,
        });
    }

    None
}

fn split_variants(candidate: &str) -> Vec<&str> {
    let mut segments = Vec::with_capacity(2);
    let bytes = candidate.as_bytes();
    let mut start = 0;
    let mut depth = 0usize;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'[' | b'(' => depth += 1,
            b']' | b')' => depth = depth.saturating_sub(1),
            b':' if depth == 0 => {
                segments.push(&candidate[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    segments.push(&candidate[start..]);
    segments
}

fn top_level_boundaries(body: &str) -> Vec<usize> {
    let bytes = body.as_bytes();
    let mut offsets = Vec::with_capacity(4);
    let mut depth = 0usize;
    let mut escaped = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match byte {
            b'\\' => escaped = true,
            b'[' | b'(' => depth += 1,
            b']' | b')' => depth = depth.saturating_sub(1),
            b'-' | b'/' if depth == 0 && index > 0 => offsets.push(index),
            _ => {}
        }
    }
    offsets
}

fn variant_bit(segment: &str, design: &TailwindDesignSystem) -> Option<u16> {
    if let Some(bit) = V3_VARIANTS.get(segment) {
        return Some(*bit);
    }
    if let Some(index) = design.variant(segment) {
        return Some(167 + index);
    }
    if segment.starts_with('[') {
        return Some(V3_MAX_VARIANT_BIT);
    }
    let mut best: Option<(&str, u16)> = None;
    for (name, bit) in V3_VARIANTS.entries() {
        let Some(rest) = segment.strip_prefix(name) else {
            continue;
        };
        if !rest.starts_with('-') {
            continue;
        }
        if best.is_none_or(|(current, _)| name.len() > current.len()) {
            best = Some((name, *bit));
        }
    }
    best.map(|(_, bit)| bit)
}

const V3_SCREENS: [(&str, i64); 5] = [
    ("sm", 640_000),
    ("md", 768_000),
    ("lg", 1_024_000),
    ("xl", 1_280_000),
    ("2xl", 1_536_000),
];

fn screen_of(segment: &str) -> Option<V3Screen> {
    if let Some((_, value)) = V3_SCREENS.iter().find(|(name, _)| *name == segment) {
        return Some(V3Screen {
            descending: false,
            value: *value,
        });
    }
    let (family, rest) = segment.split_once('-')?;
    let descending = match family {
        "min" => false,
        "max" => true,
        _ => return None,
    };
    let value = if let Some(screen) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        parse_screen_number(screen)?
    } else {
        V3_SCREENS
            .iter()
            .find(|(name, _)| *name == rest)
            .map(|(_, value)| *value)?
    };
    Some(V3Screen { descending, value })
}

fn parse_screen_number(text: &str) -> Option<i64> {
    let text = text.trim();
    let mut end = 0;
    let bytes = text.as_bytes();
    if end < bytes.len() && (bytes[end] == b'-' || bytes[end] == b'+') {
        end += 1;
    }
    let mut seen_digit = false;
    let mut seen_dot = false;
    while end < bytes.len() {
        match bytes[end] {
            b'0'..=b'9' => {
                seen_digit = true;
                end += 1;
            }
            b'.' if !seen_dot => {
                seen_dot = true;
                end += 1;
            }
            _ => break,
        }
    }
    if !seen_digit {
        return None;
    }
    let number: f64 = text[..end].parse().ok()?;
    Some((number * 1000.0).round() as i64)
}

fn branch_rank(root: &V3Root, value: &str) -> Option<u32> {
    if let Some(rank) = matching_branch(root, value) {
        return Some(rank);
    }
    if let Some((base, _modifier)) = value.rsplit_once('/')
        && let Some(rank) = matching_branch(root, base)
    {
        return Some(rank);
    }
    let inner = value.strip_prefix('[')?.strip_suffix(']')?;
    let kind = infer_arbitrary(inner);
    for branch in root.branches {
        if branch.arbitrary == kind {
            return Some(branch.rank);
        }
    }
    root.branches.first().map(|branch| branch.rank)
}

fn matching_branch(root: &V3Root, value: &str) -> Option<u32> {
    root.branches
        .iter()
        .find(|branch| branch_accepts(branch.values, value))
        .map(|branch| branch.rank)
}

fn branch_accepts(values: V3Values, value: &str) -> bool {
    match values {
        V3Values::Colour => V3_COLOURS.contains(value),
        V3Values::Percentage => is_bare_percentage(value),
        V3Values::Keywords(index) => V3_KEYWORD_SETS
            .get(usize::from(index))
            .is_some_and(|set| set.contains(&value)),
    }
}

fn is_bare_percentage(value: &str) -> bool {
    let Some(number) = value.strip_suffix('%') else {
        return false;
    };
    !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn infer_arbitrary(value: &str) -> V3Arbitrary {
    let value = value.trim();
    if let Some((hint, _rest)) = value.split_once(':')
        && let Some(kind) = hinted_kind(hint.trim())
    {
        return kind;
    }
    let lower = value.to_ascii_lowercase();
    if lower.starts_with('#')
        || lower.starts_with("rgb(")
        || lower.starts_with("rgba(")
        || lower.starts_with("hsl(")
        || lower.starts_with("hsla(")
        || lower.starts_with("hwb(")
        || lower.starts_with("lab(")
        || lower.starts_with("lch(")
        || lower.starts_with("oklab(")
        || lower.starts_with("oklch(")
        || lower.starts_with("color(")
        || lower.starts_with("color-mix(")
        || lower == "currentcolor"
        || lower == "transparent"
    {
        return V3Arbitrary::Colour;
    }
    if lower.starts_with("url(") {
        return V3Arbitrary::Image;
    }
    if lower.contains("gradient(") {
        return V3Arbitrary::Image;
    }
    if is_bare_percentage(lower.as_str()) {
        return V3Arbitrary::Percentage;
    }
    if is_position_keyword(&lower) {
        return V3Arbitrary::Position;
    }
    if is_length(&lower) {
        return V3Arbitrary::Length;
    }
    if lower
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
        && !lower.is_empty()
    {
        return V3Arbitrary::Length;
    }
    if lower.split(['_', ' ']).all(is_position_keyword) {
        return V3Arbitrary::Position;
    }
    if lower.contains('_') {
        return V3Arbitrary::Size;
    }
    if lower.starts_with("var(") || lower.starts_with("--") {
        return V3Arbitrary::Any;
    }
    if lower.contains(',') {
        return V3Arbitrary::Family;
    }
    V3Arbitrary::Any
}

fn hinted_kind(hint: &str) -> Option<V3Arbitrary> {
    Some(match hint {
        "color" => V3Arbitrary::Colour,
        "length" | "line-width" => V3Arbitrary::Length,
        "percentage" => V3Arbitrary::Percentage,
        "image" | "url" => V3Arbitrary::Image,
        "position" => V3Arbitrary::Position,
        "size" | "bg-size" => V3Arbitrary::Size,
        "family-name" | "generic-name" => V3Arbitrary::Family,
        "shadow" => V3Arbitrary::Shadow,
        _ => return None,
    })
}

fn is_position_keyword(value: &str) -> bool {
    matches!(
        value,
        "top" | "right" | "bottom" | "left" | "center" | "centre"
    )
}

fn is_length(value: &str) -> bool {
    const UNITS: [&str; 24] = [
        "px", "rem", "em", "ex", "ch", "vh", "vw", "vmin", "vmax", "svh", "svw", "lvh", "lvw",
        "dvh", "dvw", "pt", "pc", "cm", "mm", "in", "q", "lh", "rlh", "fr",
    ];
    let number = value.trim_start_matches('-');
    UNITS.iter().any(|unit| {
        number.strip_suffix(unit).is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(candidate: &str) -> Option<u32> {
        place(candidate, &TailwindDesignSystem::v3(), None).map(|placement| placement.rank)
    }

    #[test]
    fn shared_roots_pick_the_plugin_by_value_shape() {
        assert_eq!(rank("border-2"), Some(3_000_296));
        assert_eq!(rank("border-red-500"), Some(3_000_305));
        assert_eq!(rank("border"), Some(3_000_296));
        assert_eq!(
            rank("rounded"),
            rank("rounded-lg").map(|_| rank("rounded").unwrap())
        );
        assert_eq!(rank("text-sm"), Some(3_000_369));
        assert_eq!(rank("text-red-500"), Some(3_000_388));
        assert_eq!(rank("border-[3px]"), Some(3_000_296));
        assert_eq!(rank("border-[#fff]"), Some(3_000_305));
        assert_eq!(rank("bg-[#fff]"), Some(3_000_309));
        assert_eq!(rank("bg-[url(foo.png)]"), Some(3_000_311));
    }

    #[test]
    fn shared_roots_resolve_modifiers_and_fractions() {
        assert_eq!(rank("bg-red-500/50"), Some(3_000_309));
        assert_eq!(rank("w-1/2"), rank("w-full"));
        assert!(rank("p-[3px]").is_some());
    }

    #[test]
    fn negative_and_important_follow_v3() {
        assert!(rank("-mt-2").is_some());
        assert_eq!(rank("-p-1"), None);
        assert!(rank("!p-4").is_some());
        assert_eq!(rank("p-4!"), None);
    }

    #[test]
    fn variants_follow_v3_reserved_bits() {
        let hover = place("hover:flex", &TailwindDesignSystem::v3(), None).unwrap();
        let sm = place("sm:flex", &TailwindDesignSystem::v3(), None).unwrap();
        let plain = place("flex", &TailwindDesignSystem::v3(), None).unwrap();
        assert!(plain.variants.is_empty());
        assert!(plain.variants.cmp(&hover.variants) == Ordering::Less);
        assert!(hover.variants.cmp(&sm.variants) == Ordering::Less);
        assert!(place("min-[400px]:flex", &TailwindDesignSystem::v3(), None).is_some());
        assert_eq!(place("nope:flex", &TailwindDesignSystem::v3(), None), None);
    }

    #[test]
    fn prefix_is_concatenated_after_variants_and_negative_sign() {
        let design = TailwindDesignSystem::v3();
        assert_eq!(
            place("tw-p-4", &design, Some("tw-")).map(|p| p.rank),
            place("p-4", &design, None).map(|p| p.rank)
        );
        assert_eq!(
            place("-tw-mt-2", &design, Some("tw-")).map(|p| p.rank),
            place("-mt-2", &design, None).map(|p| p.rank)
        );
        assert_eq!(
            place("hover:tw-flex", &design, Some("tw-")).map(|p| p.rank),
            place("hover:flex", &design, None).map(|p| p.rank)
        );
        assert_eq!(place("tw-hover:flex", &design, Some("tw-")), None);
    }
}
