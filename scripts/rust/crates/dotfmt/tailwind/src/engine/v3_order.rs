//! Native Tailwind CSS v3 candidate placement.
//!
//! v3 has no property-signature order. `context.getClassOrder` sorts the whole
//! candidate set with plain `<`, generates a rule per candidate and sorts the
//! rules with `Offsets.compare`, which only looks at the generating plugin's
//! registration offset (and, for variants, the variant bitfield). Equal offsets
//! keep their input order, so the emitted order is:
//!
//! `layer -> parent layer -> variant bits -> plugin rank -> ASCII bytes`
//!
//! That is measured, not assumed: sorting all 11,344 default v3 classes this
//! way reproduces official `getClassOrder` exactly (see
//! `tests/fixtures/tailwind/README.md`). Values are never ranked, which is why
//! v3 emits `p-10 p-2` and `inset-10 inset-2`.
//!
//! Resolution here is textual, mirroring v3's `candidatePermutations`: split the
//! variants off the right, strip a legacy leading `!`, strip the (concatenated)
//! prefix, strip a leading `-`, then match the longest registered root. The rank
//! comes from the root's plugin branches, disambiguated by value shape when one
//! root belongs to several plugins (`border` is width *and* colour).

use std::cmp::Ordering;

use super::design_system::TailwindDesignSystem;
use super::preset_v3::{V3_COLOURS, V3_KEYWORD_SETS, V3_ROOTS, V3_STATIC_RANKS, V3_VARIANTS};

/// How a root's value is matched against a plugin branch.
#[derive(Clone, Copy, Debug)]
pub(super) enum V3Values {
    /// A key of the default v3 colour palette (`red-500`, `inherit`, …).
    Colour,
    /// A bare percentage (`from-25%`).
    Percentage,
    /// Index into [`V3_KEYWORD_SETS`].
    Keywords(u16),
}

/// The CSS kind an arbitrary value (`border-[3px]`) infers to, used to pick the
/// plugin when one root is shared by several plugins.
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
    /// Any value; only used by single-plugin roots.
    Any,
}

/// One plugin that registers a root.
#[derive(Clone, Copy, Debug)]
pub(super) struct V3Branch {
    pub(super) rank: u32,
    pub(super) values: V3Values,
    pub(super) arbitrary: V3Arbitrary,
}

/// Every plugin that registers a root, ordered by rank.
#[derive(Clone, Copy, Debug)]
pub(super) struct V3Root {
    pub(super) branches: &'static [V3Branch],
    /// Whether v3 registers negative forms for this root (`-mt-2`, not `-p-1`).
    pub(super) negative: bool,
}

/// A placed v3 candidate: the plugin rank plus the variant bitfield v3 compares
/// ahead of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct V3Placement {
    pub(crate) rank: u32,
    pub(crate) variants: V3VariantWeight,
    /// The breakpoint a screen variant stands for. v3 compares these before the
    /// variant bits when both candidates come from the same screen family
    /// (`min-screens` for `sm…2xl` and `min-*`, a separate id for `max-*`), so
    /// `min-[700px]` sorts between `sm` and `md`.
    pub(crate) screen: Option<V3Screen>,
}

/// One screen breakpoint, in thousandths of the unit-less number v3's
/// `compareScreens` reads with `parseFloat` (so `30rem` compares as `30`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct V3Screen {
    /// `max-*` sorts descending, `min-*` and the named screens ascending.
    pub(crate) descending: bool,
    pub(crate) value: i64,
}

/// v3's variant bitfield, compared as one big integer (`a.variants - b.variants`).
///
/// Official v3 reserves 167 bits for its 165 variants; project `@custom-variant`
/// names continue above them. Four words keep the pathological case bounded.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct V3VariantWeight([u64; 4]);

/// The highest bit [`V3VariantWeight`] can hold.
const V3_MAX_VARIANT_BIT: u16 = 255;

/// Rank given to classes a project stylesheet declares: after every built-in
/// utility, so a project design never reorders the built-ins.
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

/// Resolve `candidate` to its v3 placement, or `None` when v3 generates no rule
/// for it.
///
/// `prefix` is the v3 (concatenated) project prefix without a separator, such as
/// `tw-`. v3 applies it to the utility name, after the variants and after a
/// leading negative sign: `hover:tw-flex`, `-tw-mt-2`.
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
    // Two screen variants in one candidate: v3 compares the option pairs, which
    // we cannot reproduce with one value, so fall back to the variant bits.
    if screen_count > 1 {
        screen = None;
    }

    // Legacy important marker. v3 only knows `!p-4`; `p-4!` is not a v3 class.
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

    // A stylesheet utility is placed after every built-in one: v3 knows nothing
    // about it, so keeping built-ins stable is the honest choice.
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
    // v3 tries the whole candidate as a registered name first (a bare root such
    // as `flex`, `border` or `rounded`), then the longest prefix ending at a
    // top-level `-` or `/`.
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

/// Split a candidate on top-level `:` separators, so arbitrary variants such as
/// `[&:hover]:` stay intact.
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

/// The offsets of top-level `-` and `/` bytes, ascending. v3 tries the longest
/// prefix first, so callers walk this in reverse.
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

/// The variant bit v3 reserves for `segment`.
fn variant_bit(segment: &str, design: &TailwindDesignSystem) -> Option<u16> {
    if let Some(bit) = V3_VARIANTS.get(segment) {
        return Some(*bit);
    }
    // A project variant continues above the built-in bits.
    if let Some(index) = design.variant(segment) {
        return Some(167 + index);
    }
    // A value-carrying variant (`min-[400px]`, `aria-checked`, `group-hover`,
    // `nth-3`, `[&>*]`). v3 records these at generation time, so their order is
    // not stable between content sets; we give every instance of one family the
    // family's bit, which keeps our output deterministic and inside the same
    // slot. `[`-prefixed arbitrary variants are remapped alphabetically by v3
    // but still sort after every built-in variant.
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

/// The default v3 breakpoints, in the order v3 registers them.
const V3_SCREENS: [(&str, i64); 5] = [
    ("sm", 640_000),
    ("md", 768_000),
    ("lg", 1_024_000),
    ("xl", 1_280_000),
    ("2xl", 1_536_000),
];

/// The breakpoint a screen variant stands for, if any.
///
/// `sm`/`md`/… carry the screen they name; `min-<value>` and `max-<value>` take a
/// screen name or an arbitrary value. v3 reads the number with `parseFloat`, so
/// the unit is dropped (`30rem` compares as `30`) — a v3 quirk kept as-is.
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

/// `parseFloat` on a screen value, in thousandths.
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

/// The rank of the plugin that accepts `value` for `root`.
fn branch_rank(root: &V3Root, value: &str) -> Option<u32> {
    if let Some(rank) = matching_branch(root, value) {
        return Some(rank);
    }
    // v3 splits a `/modifier` off the value after the root matched
    // (`bg-red-500/50`, `text-lg/8`). `w-1/2` is a value, not a modifier, and is
    // already handled by the exact lookup above.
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
    // v3 warns and accepts the value when a root belongs to one plugin only.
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

/// Classify an arbitrary value the way v3's `inferDataType` does, as far as the
/// plugin choice needs it.
fn infer_arbitrary(value: &str) -> V3Arbitrary {
    let value = value.trim();
    // A leading type hint is authoritative: `border-[length:--x]`.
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
        // Width vs colour vs style.
        assert_eq!(rank("border-2"), Some(3_000_296));
        assert_eq!(rank("border-red-500"), Some(3_000_305));
        // A bare root resolves through its `DEFAULT` value.
        assert_eq!(rank("border"), Some(3_000_296));
        assert_eq!(
            rank("rounded"),
            rank("rounded-lg").map(|_| rank("rounded").unwrap())
        );
        // Font size vs colour.
        assert_eq!(rank("text-sm"), Some(3_000_369));
        assert_eq!(rank("text-red-500"), Some(3_000_388));
        // Arbitrary values follow the inferred CSS kind.
        assert_eq!(rank("border-[3px]"), Some(3_000_296));
        assert_eq!(rank("border-[#fff]"), Some(3_000_305));
        assert_eq!(rank("bg-[#fff]"), Some(3_000_309));
        assert_eq!(rank("bg-[url(foo.png)]"), Some(3_000_311));
    }

    #[test]
    fn shared_roots_resolve_modifiers_and_fractions() {
        assert_eq!(rank("bg-red-500/50"), Some(3_000_309));
        // `1/2` is a width value, not a modifier.
        assert_eq!(rank("w-1/2"), rank("w-full"));
        assert!(rank("p-[3px]").is_some());
    }

    #[test]
    fn negative_and_important_follow_v3() {
        assert!(rank("-mt-2").is_some());
        // v3 registers no negative form for padding.
        assert_eq!(rank("-p-1"), None);
        assert!(rank("!p-4").is_some());
        // Trailing `!` is a v4 spelling; v3 never generates it.
        assert_eq!(rank("p-4!"), None);
    }

    #[test]
    fn variants_follow_v3_reserved_bits() {
        let hover = place("hover:flex", &TailwindDesignSystem::v3(), None).unwrap();
        let sm = place("sm:flex", &TailwindDesignSystem::v3(), None).unwrap();
        let plain = place("flex", &TailwindDesignSystem::v3(), None).unwrap();
        assert!(plain.variants.is_empty());
        assert!(plain.variants.cmp(&hover.variants) == Ordering::Less);
        // v3 registers `sm` after `hover`.
        assert!(hover.variants.cmp(&sm.variants) == Ordering::Less);
        // A value-carrying variant stays in its family's slot.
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
        // v4 spelling: the prefix belongs to the utility name in v3.
        assert_eq!(place("tw-hover:flex", &design, Some("tw-")), None);
    }
}
