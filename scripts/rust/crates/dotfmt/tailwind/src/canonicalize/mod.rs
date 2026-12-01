//! Conservative native Tailwind class canonicalization.
//!
//! This is intentionally a small, opt-in subset of Tailwind v4's
//! canonicalization, not full Tailwind/IntelliSense parity. It only rewrites
//! cases that can be proven locally without a design-system/theme lookup:
//! legacy `!` importants, shortenable arbitrary hex colors, simple `rem`/`px`
//! arbitrary spacing values, optional axis/shorthand collapsing, and optional
//! logical-to-physical axis collapsing. Unknown, custom, ambiguous, or complex
//! classes are left byte-for-byte unchanged.

use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Options {
    pub root_font_px: f64,
    pub spacing_rem: f64,
    pub collapse: bool,
    pub logical_to_physical: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            root_font_px: 16.0,
            spacing_rem: 0.25,
            collapse: false,
            logical_to_physical: false,
        }
    }
}

/// Canonicalize a whitespace-separated Tailwind class list.
///
/// Tokens are processed independently and joined with single spaces. Ordering
/// and variants are preserved except where `Options::collapse` or
/// `Options::logical_to_physical` explicitly combine equivalent utilities.
pub fn canonicalize_list(list: &str, options: &Options) -> String {
    let tokens = crate::sorter::split_classes(list);
    if tokens.is_empty() {
        return String::new();
    }

    let output: Vec<String> = tokens
        .iter()
        .map(|token| canonicalize_token(token, options))
        .collect();
    finish(output, options)
}

/// Canonicalize a class list from a prefix project.
///
/// Only tokens carrying the project prefix are rewritten; the prefix is
/// stripped for the conservative rules and re-added afterwards. Unprefixed or
/// incorrectly prefixed tokens stay byte-for-byte unchanged, matching the
/// engine's rule that they are unknown in a prefix project.
pub fn canonicalize_list_prefixed(list: &str, options: &Options, prefix: &str) -> String {
    let tokens = crate::sorter::split_classes(list);
    if tokens.is_empty() {
        return String::new();
    }
    let prefix = format!("{prefix}:");
    let mut output: Vec<String> = tokens
        .iter()
        .map(|token| match token.strip_prefix(&prefix) {
            Some(rest) if !rest.is_empty() => {
                format!("{prefix}{}", canonicalize_token(rest, options))
            }
            _ => (*token).to_owned(),
        })
        .collect();

    // Optional whole-list transforms only make sense when every token is
    // prefixed; mixed lists keep the conservative per-token result.
    if tokens.iter().all(|token| {
        token
            .strip_prefix(&prefix)
            .is_some_and(|rest| !rest.is_empty())
    }) {
        if options.logical_to_physical {
            output = convert_logical_pairs(output);
        }
        if options.collapse {
            output = collapse_families(output);
        }
    }

    output.join(" ")
}

fn finish(mut output: Vec<String>, options: &Options) -> String {
    if options.logical_to_physical {
        output = convert_logical_pairs(output);
    }
    if options.collapse {
        output = collapse_families(output);
    }
    output.join(" ")
}

fn canonicalize_token(token: &str, options: &Options) -> String {
    let (variants, utility) = split_variants(token);
    if utility.is_empty() || utility == "!important" {
        return token.to_owned();
    }

    let trailing_important = has_trailing_important(utility);
    let mut core = if trailing_important {
        &utility[..utility.len() - 1]
    } else {
        utility
    };

    let leading_important = core.starts_with('!');
    if leading_important {
        // Both legacy and v4 importants, a bare `!`, or `!important` are not
        // something we can safely normalize.
        if trailing_important || core == "!" || core == "!important" || core[1..].starts_with('!') {
            return token.to_owned();
        }
        core = &core[1..];
    }

    if core.is_empty() || core.ends_with('!') {
        return token.to_owned();
    }

    let canonical_core = canonicalize_utility(core, options);
    if canonical_core == core && !leading_important {
        return token.to_owned();
    }

    let mut result = String::with_capacity(variants.len() + canonical_core.len() + 1);
    result.push_str(variants);
    result.push_str(&canonical_core);
    if leading_important || trailing_important {
        result.push('!');
    }
    result
}

fn canonicalize_utility(core: &str, options: &Options) -> String {
    let shortened = shorten_arbitrary_hex(core);
    canonicalize_spacing_utility(&shortened, options).unwrap_or(shortened)
}

fn split_variants(token: &str) -> (&str, &str) {
    let mut last_colon = None;
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;

    for (index, character) in token.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if character == '\\' {
            escaped = true;
            continue;
        }
        if let Some(current) = quote {
            if character == current {
                quote = None;
            }
            continue;
        }

        match character {
            '\'' | '"' => quote = Some(character),
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => last_colon = Some(index),
            _ => {}
        }
    }

    match last_colon {
        Some(index) => (&token[..=index], &token[index + 1..]),
        None => ("", token),
    }
}

fn has_trailing_important(value: &str) -> bool {
    if !value.ends_with('!') {
        return false;
    }

    let bytes = value.as_bytes();
    let mut backslashes = 0;
    let mut index = bytes.len() - 1;
    while index > 0 && bytes[index - 1] == b'\\' {
        backslashes += 1;
        index -= 1;
    }
    backslashes % 2 == 0
}

fn utility_core(token: &str) -> &str {
    let (_, utility) = split_variants(token);
    if has_trailing_important(utility) {
        &utility[..utility.len() - 1]
    } else {
        utility
    }
}

fn shorten_arbitrary_hex(input: &str) -> String {
    if !input.contains('[') || !input.contains('#') {
        return input.to_owned();
    }

    let characters: Vec<char> = input.chars().collect();
    let mut output = String::with_capacity(input.len());
    let mut index = 0;
    let mut bracket_depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut functions: Vec<String> = Vec::new();

    while index < characters.len() {
        let character = characters[index];

        if escaped {
            output.push(character);
            escaped = false;
            index += 1;
            continue;
        }
        if character == '\\' {
            output.push(character);
            escaped = true;
            index += 1;
            continue;
        }
        if let Some(current) = quote {
            output.push(character);
            if character == current {
                quote = None;
            }
            index += 1;
            continue;
        }
        if character == '\'' || character == '"' {
            output.push(character);
            quote = Some(character);
            index += 1;
            continue;
        }
        if character == '[' {
            bracket_depth += 1;
            output.push(character);
            index += 1;
            continue;
        }
        if character == ']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            if bracket_depth == 0 {
                functions.clear();
            }
            output.push(character);
            index += 1;
            continue;
        }
        if bracket_depth == 0 {
            output.push(character);
            index += 1;
            continue;
        }

        match character {
            '(' => {
                let name = trailing_identifier(&characters, index).to_ascii_lowercase();
                functions.push(name);
                output.push(character);
                index += 1;
            }
            ')' => {
                functions.pop();
                output.push(character);
                index += 1;
            }
            '#' => {
                let previous = index.checked_sub(1).map(|previous| characters[previous]);
                let starts_value = previous.is_none_or(|previous| {
                    !(previous.is_ascii_alphanumeric()
                        || previous == '_'
                        || previous == '-'
                        || previous == '\\')
                });
                let in_url = functions.iter().any(|function| function == "url");

                if starts_value && !in_url {
                    let start = index + 1;
                    let mut end = start;
                    while end < characters.len() && characters[end].is_ascii_hexdigit() {
                        end += 1;
                    }

                    let digits = &characters[start..end];
                    if (digits.len() == 6 || digits.len() == 8) && pairs_match(digits) {
                        output.push('#');
                        let mut digit = start;
                        while digit < end {
                            output.push(characters[digit]);
                            digit += 2;
                        }
                        index = end;
                        continue;
                    }
                }

                output.push(character);
                index += 1;
            }
            _ => {
                output.push(character);
                index += 1;
            }
        }
    }

    output
}

fn trailing_identifier(characters: &[char], end: usize) -> String {
    let mut start = end;
    while start > 0 {
        let character = characters[start - 1];
        if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
            start -= 1;
        } else {
            break;
        }
    }
    characters[start..end].iter().collect()
}

fn pairs_match(digits: &[char]) -> bool {
    (0..digits.len())
        .step_by(2)
        .all(|index| digits[index] == digits[index + 1])
}

fn canonicalize_spacing_utility(core: &str, options: &Options) -> Option<String> {
    let (negative, rest) = match core.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, core),
    };

    if !rest.ends_with(']') {
        return None;
    }
    let open = rest.find('[')?;
    let root = rest[..open].strip_suffix('-')?;
    if root.is_empty() || !is_spacing_root(root) {
        return None;
    }

    let value = &rest[open + 1..rest.len() - 1];
    if value.contains('[') || value.contains(']') {
        return None;
    }
    let (value_negative, value) = match value.strip_prefix('-') {
        Some(value) => (true, value),
        None => (false, value),
    };

    let (number, unit) = parse_dimension(value)?;
    if !number.is_finite() || number < 0.0 {
        return None;
    }

    if !options.spacing_rem.is_finite() || options.spacing_rem <= 0.0 {
        return None;
    }

    let rem = match unit {
        "rem" => number,
        "px" => {
            if !options.root_font_px.is_finite() || options.root_font_px <= 0.0 {
                return None;
            }
            number / options.root_font_px
        }
        _ => return None,
    };

    let is_one_pixel = options.root_font_px.is_finite()
        && options.root_font_px > 0.0
        && (rem * options.root_font_px - 1.0).abs() < 1e-9;
    let canonical_value = if is_one_pixel {
        "px".to_owned()
    } else {
        let multiplier = rem / options.spacing_rem;
        if !multiplier.is_finite()
            || multiplier < 0.0
            || multiplier > 100_000.0
            || !is_quarter_step(multiplier)
        {
            return None;
        }
        format_multiplier(multiplier)
    };

    let negative = negative ^ value_negative;
    let sign = if negative { "-" } else { "" };
    Some(format!("{sign}{root}-{canonical_value}"))
}

fn parse_dimension(input: &str) -> Option<(f64, &str)> {
    let split = input.find(|character: char| !(character.is_ascii_digit() || character == '.'))?;
    let (number, unit) = input.split_at(split);
    if number.is_empty() || unit.is_empty() {
        return None;
    }
    if number.matches('.').count() > 1 || number == "." {
        return None;
    }

    let parsed = if number.starts_with('.') {
        format!("0{number}").parse::<f64>().ok()?
    } else {
        number.parse::<f64>().ok()?
    };

    Some((parsed, unit))
}

fn is_quarter_step(value: f64) -> bool {
    let scaled = value * 4.0;
    scaled.is_finite() && (scaled - scaled.round()).abs() < 1e-9
}

fn format_multiplier(multiplier: f64) -> String {
    let quarters = (multiplier * 4.0).round() as i64;
    let whole = quarters / 4;
    match quarters % 4 {
        0 => whole.to_string(),
        1 => format!("{whole}.25"),
        2 => format!("{whole}.5"),
        3 => format!("{whole}.75"),
        _ => unreachable!(),
    }
}

fn is_spacing_root(root: &str) -> bool {
    matches!(
        root,
        "inset"
            | "inset-x"
            | "inset-y"
            | "inset-s"
            | "inset-e"
            | "inset-bs"
            | "inset-be"
            | "top"
            | "right"
            | "bottom"
            | "left"
            | "m"
            | "mx"
            | "my"
            | "ms"
            | "me"
            | "mbs"
            | "mbe"
            | "mt"
            | "mr"
            | "mb"
            | "ml"
            | "size"
            | "w"
            | "min-w"
            | "max-w"
            | "h"
            | "min-h"
            | "max-h"
            | "inline"
            | "block"
            | "min-inline"
            | "max-inline"
            | "min-block"
            | "max-block"
            | "basis"
            | "border-spacing"
            | "border-spacing-x"
            | "border-spacing-y"
            | "translate"
            | "translate-x"
            | "translate-y"
            | "translate-z"
            | "scroll-m"
            | "scroll-mx"
            | "scroll-my"
            | "scroll-ms"
            | "scroll-me"
            | "scroll-mbs"
            | "scroll-mbe"
            | "scroll-mt"
            | "scroll-mr"
            | "scroll-mb"
            | "scroll-ml"
            | "scroll-p"
            | "scroll-px"
            | "scroll-py"
            | "scroll-ps"
            | "scroll-pe"
            | "scroll-pbs"
            | "scroll-pbe"
            | "scroll-pt"
            | "scroll-pr"
            | "scroll-pb"
            | "scroll-pl"
            | "gap"
            | "gap-x"
            | "gap-y"
            | "space-x"
            | "space-y"
            | "p"
            | "px"
            | "py"
            | "ps"
            | "pe"
            | "pbs"
            | "pbe"
            | "pt"
            | "pr"
            | "pb"
            | "pl"
            | "indent"
            | "start"
            | "end"
    )
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Family {
    Margin,
    Padding,
    Inset,
    Gap,
    BorderSpacing,
    ScrollMargin,
    ScrollPadding,
}

impl Family {
    fn sides(self) -> bool {
        !matches!(self, Self::Gap | Self::BorderSpacing)
    }

    fn root(self, part: Part) -> Option<&'static str> {
        let root = match (self, part) {
            (Self::Margin, Part::All) => "m",
            (Self::Margin, Part::X) => "mx",
            (Self::Margin, Part::Y) => "my",
            (Self::Margin, Part::Top) => "mt",
            (Self::Margin, Part::Right) => "mr",
            (Self::Margin, Part::Bottom) => "mb",
            (Self::Margin, Part::Left) => "ml",
            (Self::Padding, Part::All) => "p",
            (Self::Padding, Part::X) => "px",
            (Self::Padding, Part::Y) => "py",
            (Self::Padding, Part::Top) => "pt",
            (Self::Padding, Part::Right) => "pr",
            (Self::Padding, Part::Bottom) => "pb",
            (Self::Padding, Part::Left) => "pl",
            (Self::Inset, Part::All) => "inset",
            (Self::Inset, Part::X) => "inset-x",
            (Self::Inset, Part::Y) => "inset-y",
            (Self::Inset, Part::Top) => "top",
            (Self::Inset, Part::Right) => "right",
            (Self::Inset, Part::Bottom) => "bottom",
            (Self::Inset, Part::Left) => "left",
            (Self::Gap, Part::All) => "gap",
            (Self::Gap, Part::X) => "gap-x",
            (Self::Gap, Part::Y) => "gap-y",
            (Self::BorderSpacing, Part::All) => "border-spacing",
            (Self::BorderSpacing, Part::X) => "border-spacing-x",
            (Self::BorderSpacing, Part::Y) => "border-spacing-y",
            (Self::ScrollMargin, Part::All) => "scroll-m",
            (Self::ScrollMargin, Part::X) => "scroll-mx",
            (Self::ScrollMargin, Part::Y) => "scroll-my",
            (Self::ScrollMargin, Part::Top) => "scroll-mt",
            (Self::ScrollMargin, Part::Right) => "scroll-mr",
            (Self::ScrollMargin, Part::Bottom) => "scroll-mb",
            (Self::ScrollMargin, Part::Left) => "scroll-ml",
            (Self::ScrollPadding, Part::All) => "scroll-p",
            (Self::ScrollPadding, Part::X) => "scroll-px",
            (Self::ScrollPadding, Part::Y) => "scroll-py",
            (Self::ScrollPadding, Part::Top) => "scroll-pt",
            (Self::ScrollPadding, Part::Right) => "scroll-pr",
            (Self::ScrollPadding, Part::Bottom) => "scroll-pb",
            (Self::ScrollPadding, Part::Left) => "scroll-pl",
            _ => return None,
        };
        Some(root)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Part {
    All,
    X,
    Y,
    Top,
    Right,
    Bottom,
    Left,
}

const TOP: u8 = 1;
const RIGHT: u8 = 2;
const BOTTOM: u8 = 4;
const LEFT: u8 = 8;
const SIDES_ALL: u8 = TOP | RIGHT | BOTTOM | LEFT;
const AXIS_X: u8 = 1;
const AXIS_Y: u8 = 2;
const AXES_ALL: u8 = AXIS_X | AXIS_Y;

// `None` marks logical roots. They are never collapsed directly; they only
// block a physical collapse unless the logical pair was converted first.
const FAMILY_ROOTS: &[(&str, Family, Option<Part>)] = &[
    ("m", Family::Margin, Some(Part::All)),
    ("mx", Family::Margin, Some(Part::X)),
    ("my", Family::Margin, Some(Part::Y)),
    ("ms", Family::Margin, None),
    ("me", Family::Margin, None),
    ("mbs", Family::Margin, None),
    ("mbe", Family::Margin, None),
    ("mt", Family::Margin, Some(Part::Top)),
    ("mr", Family::Margin, Some(Part::Right)),
    ("mb", Family::Margin, Some(Part::Bottom)),
    ("ml", Family::Margin, Some(Part::Left)),
    ("p", Family::Padding, Some(Part::All)),
    ("px", Family::Padding, Some(Part::X)),
    ("py", Family::Padding, Some(Part::Y)),
    ("ps", Family::Padding, None),
    ("pe", Family::Padding, None),
    ("pbs", Family::Padding, None),
    ("pbe", Family::Padding, None),
    ("pt", Family::Padding, Some(Part::Top)),
    ("pr", Family::Padding, Some(Part::Right)),
    ("pb", Family::Padding, Some(Part::Bottom)),
    ("pl", Family::Padding, Some(Part::Left)),
    ("inset", Family::Inset, Some(Part::All)),
    ("inset-x", Family::Inset, Some(Part::X)),
    ("inset-y", Family::Inset, Some(Part::Y)),
    ("inset-s", Family::Inset, None),
    ("inset-e", Family::Inset, None),
    ("inset-bs", Family::Inset, None),
    ("inset-be", Family::Inset, None),
    ("top", Family::Inset, Some(Part::Top)),
    ("right", Family::Inset, Some(Part::Right)),
    ("bottom", Family::Inset, Some(Part::Bottom)),
    ("left", Family::Inset, Some(Part::Left)),
    ("start", Family::Inset, None),
    ("end", Family::Inset, None),
    ("gap", Family::Gap, Some(Part::All)),
    ("gap-x", Family::Gap, Some(Part::X)),
    ("gap-y", Family::Gap, Some(Part::Y)),
    ("border-spacing", Family::BorderSpacing, Some(Part::All)),
    ("border-spacing-x", Family::BorderSpacing, Some(Part::X)),
    ("border-spacing-y", Family::BorderSpacing, Some(Part::Y)),
    ("scroll-m", Family::ScrollMargin, Some(Part::All)),
    ("scroll-mx", Family::ScrollMargin, Some(Part::X)),
    ("scroll-my", Family::ScrollMargin, Some(Part::Y)),
    ("scroll-ms", Family::ScrollMargin, None),
    ("scroll-me", Family::ScrollMargin, None),
    ("scroll-mbs", Family::ScrollMargin, None),
    ("scroll-mbe", Family::ScrollMargin, None),
    ("scroll-mt", Family::ScrollMargin, Some(Part::Top)),
    ("scroll-mr", Family::ScrollMargin, Some(Part::Right)),
    ("scroll-mb", Family::ScrollMargin, Some(Part::Bottom)),
    ("scroll-ml", Family::ScrollMargin, Some(Part::Left)),
    ("scroll-p", Family::ScrollPadding, Some(Part::All)),
    ("scroll-px", Family::ScrollPadding, Some(Part::X)),
    ("scroll-py", Family::ScrollPadding, Some(Part::Y)),
    ("scroll-ps", Family::ScrollPadding, None),
    ("scroll-pe", Family::ScrollPadding, None),
    ("scroll-pbs", Family::ScrollPadding, None),
    ("scroll-pbe", Family::ScrollPadding, None),
    ("scroll-pt", Family::ScrollPadding, Some(Part::Top)),
    ("scroll-pr", Family::ScrollPadding, Some(Part::Right)),
    ("scroll-pb", Family::ScrollPadding, Some(Part::Bottom)),
    ("scroll-pl", Family::ScrollPadding, Some(Part::Left)),
];

#[derive(Clone, Debug)]
struct CollapseMember {
    variants: String,
    important: bool,
    family: Family,
    root: &'static str,
    part: Option<Part>,
    negative: bool,
    value: Option<String>,
}

fn parse_collapse_member(token: &str) -> Option<CollapseMember> {
    let (variants, utility) = split_variants(token);
    if utility.is_empty() {
        return None;
    }

    let important = has_trailing_important(utility);
    let core = if important {
        &utility[..utility.len() - 1]
    } else {
        utility
    };
    if core.is_empty() || core.starts_with('!') || core.ends_with('!') {
        return None;
    }

    let (negative, rest) = match core.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, core),
    };
    let (root, family, part, value) = split_family_root(rest)?;

    Some(CollapseMember {
        variants: variants.to_owned(),
        important,
        family,
        root,
        part,
        negative,
        value: collapse_value(family, value),
    })
}

fn split_family_root(core: &str) -> Option<(&'static str, Family, Option<Part>, &str)> {
    let mut best: Option<(&'static str, Family, Option<Part>, &str)> = None;
    for &(root, family, part) in FAMILY_ROOTS {
        let Some(value) = core
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix('-'))
        else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        if best.is_none_or(|(best_root, _, _, _)| root.len() > best_root.len()) {
            best = Some((root, family, part, value));
        }
    }
    best
}

fn collapse_value(family: Family, value: &str) -> Option<String> {
    match value {
        "px" => Some(value.to_owned()),
        "auto" if matches!(family, Family::Margin | Family::Inset) => Some(value.to_owned()),
        "full" if family == Family::Inset => Some(value.to_owned()),
        _ if is_valid_bare_spacing(value) => Some(value.to_owned()),
        _ => None,
    }
}

fn is_valid_bare_spacing(value: &str) -> bool {
    let (whole, fraction) = match value.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (value, None),
    };

    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || (whole.len() > 1 && whole.starts_with('0')) {
        return false;
    }
    if let Some(fraction) = fraction
        && (!digits(fraction) || fraction.ends_with('0'))
    {
        return false;
    }

    value
        .parse::<f64>()
        .is_ok_and(|number| number.is_finite() && number >= 0.0 && is_quarter_step(number))
}

fn part_mask(family: Family, part: Part) -> u8 {
    if family.sides() {
        match part {
            Part::All => SIDES_ALL,
            Part::X => LEFT | RIGHT,
            Part::Y => TOP | BOTTOM,
            Part::Top => TOP,
            Part::Right => RIGHT,
            Part::Bottom => BOTTOM,
            Part::Left => LEFT,
        }
    } else {
        match part {
            Part::All => AXES_ALL,
            Part::X => AXIS_X,
            Part::Y => AXIS_Y,
            Part::Top | Part::Right | Part::Bottom | Part::Left => 0,
        }
    }
}

fn convert_logical_pairs(tokens: Vec<String>) -> Vec<String> {
    let parsed: Vec<Option<CollapseMember>> = tokens
        .iter()
        .map(|token| parse_collapse_member(token))
        .collect();
    let groups = family_groups(&parsed);

    let mut replacements = HashMap::new();
    let mut drops = HashSet::new();

    for ((variants, important, family), indices) in groups {
        if !matches!(family, Family::Margin | Family::Padding | Family::Inset) {
            continue;
        }

        let members: Vec<&CollapseMember> = indices
            .iter()
            .filter_map(|&index| parsed[index].as_ref())
            .collect();
        if members.len() != indices.len() || members.iter().any(|member| member.value.is_none()) {
            continue;
        }

        // Only convert when every member of this family uses the same value;
        // this keeps the rewrite independent of CSS declaration order.
        let negative = members[0].negative;
        let value = members[0].value.as_ref().expect("checked above");
        if members
            .iter()
            .any(|member| member.negative != negative || member.value.as_ref() != Some(value))
        {
            continue;
        }

        let mut left = None;
        let mut right = None;
        let mut unsupported = false;
        for (&index, member) in indices.iter().zip(&members) {
            if member.part.is_some() {
                continue;
            }
            match logical_side(member.root) {
                Some(LogicalSide::Left) if left.is_none() => left = Some(index),
                Some(LogicalSide::Right) if right.is_none() => right = Some(index),
                _ => {
                    unsupported = true;
                    break;
                }
            }
        }
        if unsupported {
            continue;
        }
        let (Some(left), Some(right)) = (left, right) else {
            continue;
        };

        let root = match family {
            Family::Margin => "mx",
            Family::Padding => "px",
            Family::Inset => "inset-x",
            _ => continue,
        };
        let sign = if negative { "-" } else { "" };
        replacements.insert(
            left.min(right),
            vec![format_token(
                &variants,
                &format!("{sign}{root}-{value}"),
                important,
            )],
        );
        drops.insert(left.max(right));
    }

    apply_edits(tokens, replacements, drops)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LogicalSide {
    Left,
    Right,
}

fn logical_side(root: &str) -> Option<LogicalSide> {
    match root {
        "ms" | "ps" | "inset-s" | "start" => Some(LogicalSide::Left),
        "me" | "pe" | "inset-e" | "end" => Some(LogicalSide::Right),
        _ => None,
    }
}

fn collapse_families(tokens: Vec<String>) -> Vec<String> {
    let mut current = tokens;

    // A pass can expose a second shorthand (e.g. `mx` + `my`), so iterate to a
    // fixed point. The loop is bounded because every change removes a token.
    for _ in 0..4 {
        let parsed: Vec<Option<CollapseMember>> = current
            .iter()
            .map(|token| parse_collapse_member(token))
            .collect();
        let groups = family_groups(&parsed);

        let mut replacements: HashMap<usize, Vec<String>> = HashMap::new();
        let mut drops = HashSet::new();

        for ((variants, important, family), indices) in groups {
            if indices.len() < 2 {
                continue;
            }

            let members: Vec<&CollapseMember> = indices
                .iter()
                .filter_map(|&index| parsed[index].as_ref())
                .collect();
            if members.len() != indices.len()
                || members
                    .iter()
                    .any(|member| member.part.is_none() || member.value.is_none())
            {
                continue;
            }

            let negative = members[0].negative;
            let value = members[0].value.as_ref().expect("checked above");
            if members
                .iter()
                .any(|member| member.negative != negative || member.value.as_ref() != Some(value))
            {
                continue;
            }

            let mask = members.iter().fold(0u8, |mask, member| {
                mask | part_mask(family, member.part.expect("checked above"))
            });
            let desired = canonical_family_utilities(family, mask, value, negative, &members);
            let current_utilities: Vec<&str> = indices
                .iter()
                .map(|&index| utility_core(&current[index]))
                .collect();

            if desired.iter().map(String::as_str).eq(current_utilities) {
                continue;
            }

            let new_tokens: Vec<String> = desired
                .iter()
                .map(|utility| format_token(&variants, utility, important))
                .collect();
            replacements.insert(indices[0], new_tokens);
            drops.extend(indices.iter().skip(1).copied());
        }

        if replacements.is_empty() && drops.is_empty() {
            break;
        }
        current = apply_edits(current, replacements, drops);
    }

    current
}

fn family_groups(parsed: &[Option<CollapseMember>]) -> HashMap<(String, bool, Family), Vec<usize>> {
    let mut groups: HashMap<(String, bool, Family), Vec<usize>> = HashMap::new();
    for (index, member) in parsed.iter().enumerate() {
        if let Some(member) = member {
            groups
                .entry((member.variants.clone(), member.important, member.family))
                .or_default()
                .push(index);
        }
    }
    groups
}

fn canonical_family_utilities(
    family: Family,
    mask: u8,
    value: &str,
    negative: bool,
    members: &[&CollapseMember],
) -> Vec<String> {
    let parts = if family.sides() {
        if mask == SIDES_ALL {
            vec![Part::All]
        } else {
            let vertical = match mask & (TOP | BOTTOM) {
                bits if bits == TOP | BOTTOM => vec![Part::Y],
                TOP => vec![Part::Top],
                BOTTOM => vec![Part::Bottom],
                _ => Vec::new(),
            };
            let horizontal = match mask & (LEFT | RIGHT) {
                bits if bits == LEFT | RIGHT => vec![Part::X],
                LEFT => vec![Part::Left],
                RIGHT => vec![Part::Right],
                _ => Vec::new(),
            };

            if vertical.is_empty() {
                horizontal
            } else if horizontal.is_empty() {
                vertical
            } else if first_part_index(members, TOP | BOTTOM)
                <= first_part_index(members, LEFT | RIGHT)
            {
                let mut parts = vertical;
                parts.extend(horizontal);
                parts
            } else {
                let mut parts = horizontal;
                parts.extend(vertical);
                parts
            }
        }
    } else if mask == AXES_ALL {
        vec![Part::All]
    } else if mask & AXIS_X != 0 {
        vec![Part::X]
    } else {
        vec![Part::Y]
    };

    let sign = if negative { "-" } else { "" };
    parts
        .into_iter()
        .filter_map(|part| family.root(part))
        .map(|root| format!("{sign}{root}-{value}"))
        .collect()
}

fn first_part_index(members: &[&CollapseMember], bits: u8) -> usize {
    members
        .iter()
        .position(|member| {
            part_mask(
                member.family,
                member.part.expect("member has a physical part"),
            ) & bits
                != 0
        })
        .unwrap_or(usize::MAX)
}

fn format_token(variants: &str, utility: &str, important: bool) -> String {
    let mut token = String::with_capacity(variants.len() + utility.len() + usize::from(important));
    token.push_str(variants);
    token.push_str(utility);
    if important {
        token.push('!');
    }
    token
}

fn apply_edits(
    tokens: Vec<String>,
    mut replacements: HashMap<usize, Vec<String>>,
    drops: HashSet<usize>,
) -> Vec<String> {
    let mut output = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.into_iter().enumerate() {
        if let Some(replacement) = replacements.remove(&index) {
            output.extend(replacement);
        } else if !drops.contains(&index) {
            output.push(token);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canonical(input: &str) -> String {
        canonicalize_list(input, &Options::default())
    }

    fn collapse_options() -> Options {
        Options {
            collapse: true,
            ..Options::default()
        }
    }

    fn logical_options() -> Options {
        Options {
            logical_to_physical: true,
            ..Options::default()
        }
    }

    fn collapse_and_logical_options() -> Options {
        Options {
            collapse: true,
            logical_to_physical: true,
            ..Options::default()
        }
    }

    #[test]
    fn moves_legacy_important_to_the_end() {
        assert_eq!(canonical("!p-4"), "p-4!");
        assert_eq!(canonical("!-mt-2"), "-mt-2!");
        assert_eq!(canonical("hover:!p-4"), "hover:p-4!");
        assert_eq!(canonical("md:hover:!-mt-2"), "md:hover:-mt-2!");
        assert_eq!(canonical("p-4!"), "p-4!");
        assert_eq!(canonical("sm:!p-[0.25rem]"), "sm:p-1!");
    }

    #[test]
    fn leaves_ambiguous_importants_alone() {
        assert_eq!(canonical("!important"), "!important");
        assert_eq!(canonical("!p-4!"), "!p-4!");
        assert_eq!(canonical("!"), "!");
    }

    #[test]
    fn shortens_arbitrary_hex_colors() {
        assert_eq!(canonical("bg-[#ffffff]"), "bg-[#fff]");
        assert_eq!(canonical("bg-[#aabbcc]"), "bg-[#abc]");
        assert_eq!(canonical("bg-[#aabbcc80]"), "bg-[#aabbcc80]");
        assert_eq!(canonical("bg-[#aabbccdd]"), "bg-[#abcd]");
        assert_eq!(canonical("bg-[#ffffffff]"), "bg-[#ffff]");
        assert_eq!(canonical("bg-[#AABBCC]"), "bg-[#ABC]");
        assert_eq!(canonical("[color:#aabbcc]"), "[color:#abc]");
        assert_eq!(
            canonical("bg-[linear-gradient(#ffffff,#aabbcc)]"),
            "bg-[linear-gradient(#fff,#abc)]"
        );
        assert_eq!(canonical("hover:bg-[#ffffff]/50"), "hover:bg-[#fff]/50");
    }

    #[test]
    fn does_not_shorten_non_hex_or_quoted_values() {
        assert_eq!(canonical("bg-[#abcdef]"), "bg-[#abcdef]");
        assert_eq!(canonical("bg-[#aabbccff00]"), "bg-[#aabbccff00]");
        assert_eq!(canonical("text-red-500"), "text-red-500");
        assert_eq!(canonical("content-['#ffffff']"), "content-['#ffffff']");
        assert_eq!(canonical("bg-[url(#ffffff)]"), "bg-[url(#ffffff)]");
        assert_eq!(canonical("[foo#ffffff]"), "[foo#ffffff]");
    }

    #[test]
    fn converts_arbitrary_spacing_to_named_spacing() {
        assert_eq!(canonical("p-[0.25rem]"), "p-1");
        assert_eq!(canonical("mt-[16px]"), "mt-4");
        assert_eq!(canonical("gap-[1.5rem]"), "gap-6");
        assert_eq!(canonical("gap-[2px]"), "gap-0.5");
        assert_eq!(canonical("p-[1px]"), "p-px");
        assert_eq!(canonical("p-[0.0625rem]"), "p-px");
        assert_eq!(canonical("m-[0px]"), "m-0");
        assert_eq!(canonical("-mt-[16px]"), "-mt-4");
        assert_eq!(canonical("mt-[-16px]"), "-mt-4");
        assert_eq!(canonical("-mt-[-16px]"), "mt-4");
        assert_eq!(canonical("-mt-[0.5rem]"), "-mt-2");
        assert_eq!(canonical("hover:mt-[16px]"), "hover:mt-4");
        assert_eq!(canonical("w-[16px]"), "w-4");
        assert_eq!(canonical("size-[16px]"), "size-4");
        assert_eq!(canonical("space-x-[16px]"), "space-x-4");
    }

    #[test]
    fn does_not_convert_off_scale_or_non_spacing_values() {
        assert_eq!(canonical("p-[0.3rem]"), "p-[0.3rem]");
        assert_eq!(canonical("p-[1em]"), "p-[1em]");
        assert_eq!(canonical("p-[16PX]"), "p-[16PX]");
        assert_eq!(canonical("p-[calc(0.25rem)]"), "p-[calc(0.25rem)]");
        assert_eq!(canonical("p-[var(--x)]"), "p-[var(--x)]");
        assert_eq!(canonical("text-[16px]"), "text-[16px]");
        assert_eq!(canonical("leading-[1.5rem]"), "leading-[1.5rem]");
        assert_eq!(canonical("bg-[16px]"), "bg-[16px]");
        assert_eq!(canonical("mt-[16px]/50"), "mt-[16px]/50");
        assert_eq!(canonical("mt-[16px]"), "mt-4");
    }

    #[test]
    fn respects_rem_and_spacing_options() {
        let options = Options {
            root_font_px: 10.0,
            spacing_rem: 0.5,
            ..Options::default()
        };
        assert_eq!(
            canonicalize_list("mt-[20px] p-[1rem]", &options),
            "mt-4 p-2"
        );
    }

    #[test]
    fn collapse_is_opt_in() {
        assert_eq!(canonical("mt-2 mr-2 mb-2 ml-2"), "mt-2 mr-2 mb-2 ml-2");
    }

    #[test]
    fn collapses_margin_and_padding_shorthands() {
        let options = collapse_options();
        assert_eq!(canonicalize_list("mt-2 mr-2 mb-2 ml-2", &options), "m-2");
        assert_eq!(canonicalize_list("mx-2 my-2", &options), "m-2");
        assert_eq!(canonicalize_list("mt-2 mb-2", &options), "my-2");
        assert_eq!(canonicalize_list("ml-2 mr-2", &options), "mx-2");
        assert_eq!(canonicalize_list("mt-2 mr-2 mb-2", &options), "my-2 mr-2");
        assert_eq!(canonicalize_list("pt-2 pr-2 pb-2 pl-2", &options), "p-2");
        assert_eq!(
            canonicalize_list("mt-auto mr-auto mb-auto ml-auto", &options),
            "m-auto"
        );
        assert_eq!(
            canonicalize_list("mt-px mr-px mb-px ml-px", &options),
            "m-px"
        );
        assert_eq!(
            canonicalize_list("-mt-2 -mr-2 -mb-2 -ml-2", &options),
            "-m-2"
        );
        assert_eq!(
            canonicalize_list("mt-1.25 mr-1.25 mb-1.25 ml-1.25", &options),
            "m-1.25"
        );
    }

    #[test]
    fn collapses_inset_gap_and_border_spacing() {
        let options = collapse_options();
        assert_eq!(
            canonicalize_list("top-2 right-2 bottom-2 left-2", &options),
            "inset-2"
        );
        assert_eq!(
            canonicalize_list("inset-x-2 inset-y-2", &options),
            "inset-2"
        );
        assert_eq!(canonicalize_list("gap-x-2 gap-y-2", &options), "gap-2");
        assert_eq!(
            canonicalize_list("border-spacing-x-2 border-spacing-y-2", &options),
            "border-spacing-2"
        );
        assert_eq!(
            canonicalize_list("scroll-mt-2 scroll-mr-2 scroll-mb-2 scroll-ml-2", &options),
            "scroll-m-2"
        );
    }

    #[test]
    fn collapse_preserves_variants_importance_and_order() {
        let options = collapse_options();
        assert_eq!(
            canonicalize_list("hover:mt-2 hover:mr-2 hover:mb-2 hover:ml-2", &options),
            "hover:m-2"
        );
        assert_eq!(
            canonicalize_list("mt-2! mr-2! mb-2! ml-2!", &options),
            "m-2!"
        );
        assert_eq!(
            canonicalize_list("!mt-2 !mr-2 !mb-2 !ml-2", &options),
            "m-2!"
        );
        assert_eq!(
            canonicalize_list("p-4 mt-2 mr-2 mb-2 ml-2 flex", &options),
            "p-4 m-2 flex"
        );
    }

    #[test]
    fn collapse_skips_conflicts_and_unknown_values() {
        let options = collapse_options();
        for input in [
            "mt-2 mr-2 mb-2 ml-2 mx-3",
            "mt-card mr-card mb-card ml-card",
            "mt-[0.3rem] mr-[0.3rem] mb-[0.3rem] ml-[0.3rem]",
            "mt-2/50 mr-2/50",
            "mt-2 mr-2 mb-2 ml-2 dark:mt-3",
        ] {
            let expected = if input.ends_with("dark:mt-3") {
                "m-2 dark:mt-3"
            } else {
                input
            };
            assert_eq!(canonicalize_list(input, &options), expected, "{input}");
        }
    }

    #[test]
    fn converts_logical_pairs_to_physical_axes() {
        let options = logical_options();
        assert_eq!(canonicalize_list("ms-2 me-2", &options), "mx-2");
        assert_eq!(canonicalize_list("ps-2 pe-2", &options), "px-2");
        assert_eq!(canonicalize_list("start-2 end-2", &options), "inset-x-2");
        assert_eq!(
            canonicalize_list("hover:ms-2 hover:me-2", &options),
            "hover:mx-2"
        );
        assert_eq!(canonicalize_list("ms-2! me-2!", &options), "mx-2!");
        assert_eq!(canonicalize_list("-ms-2 -me-2", &options), "-mx-2");
        assert_eq!(canonicalize_list("ms-[16px] me-[16px]", &options), "mx-4");
    }

    #[test]
    fn logical_conversion_is_opt_in_and_conservative() {
        assert_eq!(canonical("ms-2 me-2"), "ms-2 me-2");
        let options = logical_options();
        for input in ["ms-2", "ms-2 me-3", "ms-2 mt-2", "ms-2 mr-2", "mbs-2 mbe-2"] {
            assert_eq!(canonicalize_list(input, &options), input, "{input}");
        }
        assert_eq!(
            canonicalize_list("ms-2 me-2 mt-2 mb-2", &collapse_and_logical_options()),
            "m-2"
        );
    }

    #[test]
    fn lists_with_unknown_classes_are_preserved() {
        let options = collapse_and_logical_options();
        assert_eq!(
            canonicalize_list(
                "custom-class hover:!p-4 rounded-widget bg-[#ffffff] mt-2 mr-2 mb-2 ml-2",
                &options
            ),
            "custom-class hover:p-4! rounded-widget bg-[#fff] m-2"
        );
    }

    #[test]
    fn canonicalization_is_idempotent() {
        let inputs = [
            "!p-4 bg-[#ffffff] p-[0.25rem] mt-[16px] -mt-[16px]",
            "mt-2 mr-2 mb-2 ml-2 mx-3 mt-card mt-[0.3rem]",
            "ms-2 me-2 ps-2 pe-2 start-2 end-2",
            "hover:!mt-2! dark:md:bg-[#aabbccdd]/50",
            "content-['#ffffff'] bg-[url(#ffffff)] custom !important !",
            "  p-4   m-2  ",
            "",
        ];
        let options = [
            Options::default(),
            collapse_options(),
            logical_options(),
            collapse_and_logical_options(),
        ];

        for input in inputs {
            for options in &options {
                let once = canonicalize_list(input, options);
                let twice = canonicalize_list(&once, options);
                assert_eq!(once, twice, "input={input:?} options={options:?}");
            }
        }
    }
}
