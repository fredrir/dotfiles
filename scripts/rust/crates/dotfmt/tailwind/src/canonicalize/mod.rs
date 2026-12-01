//! Conservative native Tailwind class canonicalization.
//!
//! This is intentionally a small, opt-in subset of Tailwind v4's
//! canonicalization, not full Tailwind/IntelliSense parity. It only rewrites
//! cases that can be proven locally without a design-system/theme lookup:
//! legacy `!` importants, shortenable arbitrary hex colors, simple `rem`/`px`
//! arbitrary spacing values, optional axis/shorthand collapsing, and optional
//! logical-to-physical axis collapsing. Unknown, custom, ambiguous, or complex
//! classes are left byte-for-byte unchanged.
//!
//! # Soundness boundaries
//!
//! Nothing in this module consults a theme, a design system, or the project
//! CSS: every rule is decided from the token text plus [`Options`]. That
//! locality is what makes the module cheap and dependency-free, and it is also
//! where the limits are. Three consequences are load bearing and every caller
//! must honour them.
//!
//! * [`Options::collapse`] matches utility roots against the static
//!   `FAMILY_ROOTS` table. It is only sound for a project that has **not**
//!   redefined one of those roots with `@utility` (`@utility m-*`,
//!   `@utility inset-*`, `@utility gap-*`, ...). Such a project can make `m-2`
//!   mean something other than "2 spacing steps on all four sides", so a
//!   caller that cannot rule the redefinition out must either leave `collapse`
//!   off or verify every emitted token with `NativeEngine::is_known` (and
//!   ideally refuse the collapse when the root overlaps a project utility).
//! * [`Options::spacing_rewrite`] is on by default and rewrites an arbitrary
//!   length to a spacing step. It is only sound when the project's `--spacing`
//!   scale and root font size are the ones in [`Options`]; see the flag's own
//!   documentation.
//! * [`Options::logical_to_physical`] never rewrites a logical utility to a
//!   physical left/right one. `ms-2 me-2` -> `mx-2` is safe because
//!   `margin-inline` is `margin-inline-start`/`-end` in either writing
//!   direction; `ms-2` -> `ml-2` would not be, and no rule here does it.

use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Options {
    /// Root font size in pixels, used to convert `px` arbitrary values to
    /// `rem`. A project whose `html` font size is not this value makes every
    /// `px` -> step rewrite unsound; such a caller must turn
    /// [`Options::spacing_rewrite`] off. Must be finite and positive.
    pub root_font_px: f64,
    /// One step of the spacing scale, in `rem` (`--spacing`; `0.25` is the
    /// Tailwind default). Must be finite and positive: a nonsensical scale
    /// disables the arbitrary-length rewrite instead of dividing by zero.
    pub spacing_rem: f64,
    /// Collapse physical axis/side longhands into shorthands:
    /// `mt-2 mr-2 mb-2 ml-2` -> `m-2`, `mt-2 mb-2` -> `my-2`.
    ///
    /// Only sound when the project has not redefined those roots with
    /// `@utility`; see the module documentation. Within that limit the pass is
    /// deliberately narrow: a group collapses only when every member shares the
    /// exact variant string, the same importance, the same sign and the same
    /// bare spacing value, and only when no member carries an arbitrary value
    /// (`mt-[10px]`), a modifier (`mt-2/50`), a type hint (`mt-(length:--x)`) or
    /// a negative zero (`-mt-0`). Anything else is left byte-for-byte
    /// unchanged.
    pub collapse: bool,
    /// Convert a complete logical inline pair to the physical inline axis:
    /// `ms-2 me-2` -> `mx-2`, `ps-2 pe-2` -> `px-2`, `start-2 end-2` ->
    /// `inset-x-2`. Limited to margin, padding and inset, requires both members
    /// to have the same variant string, value, sign and importance, and never
    /// rewrites a lone logical utility to a physical left/right one.
    pub logical_to_physical: bool,
    /// Rewrite an arbitrary length to a spacing step: `mt-[16px]` -> `mt-4`.
    ///
    /// `false` disables the arbitrary-length -> spacing-step rewrite
    /// (`mt-[16px]` -> `mt-4`) because the project theme overrides `--spacing`
    /// in a way that cannot be proven to be a plain rem/px scalar. The rewrite
    /// is only sound when the scale is known.
    pub spacing_rewrite: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            root_font_px: 16.0,
            spacing_rem: 0.25,
            collapse: false,
            logical_to_physical: false,
            spacing_rewrite: true,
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

/// Rewrite `root-[length]` to the equivalent spacing step (`mt-[16px]` ->
/// `mt-4`) or to the scale-independent `px` keyword (`p-[1px]` -> `p-px`).
///
/// Every step here is exact. The arbitrary length, [`Options::spacing_rem`]
/// and [`Options::root_font_px`] are read as decimal fractions and combined
/// with checked integer arithmetic (`Ratio`), so a rewrite is emitted only
/// when the replacement is provably the same length: a value that is off the
/// scale, out of range, not a plain decimal, or read through an option that is
/// not a finite positive number all return `None` and leave the token
/// byte-identical.
fn canonicalize_spacing_utility(core: &str, options: &Options) -> Option<String> {
    if !options.spacing_rewrite {
        return None;
    }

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

    let (length, unit) = parse_dimension(value)?;
    // `None` for a non-finite or non-positive scale, which disables the rewrite
    // instead of dividing by (or towards) zero.
    let spacing = Ratio::from_f64(options.spacing_rem)?;
    let root_font = Ratio::from_f64(options.root_font_px)?;

    let rem = match unit {
        "rem" => length,
        "px" => length.checked_div(root_font)?,
        _ => return None,
    };

    // `px` is the one scale-independent name: one pixel is one pixel whatever
    // the spacing scale or root font size is.
    let canonical_value = if rem.equals(Ratio::ONE.checked_div(root_font)?) {
        "px".to_owned()
    } else {
        format_quarter_steps(rem.checked_div(spacing)?.quarter_steps()?)
    };

    let negative = negative ^ value_negative;
    // `-mt-0` computes the same zero we just wrote, but it is not a utility the
    // design system is guaranteed to generate, so a negative zero is left as
    // the arbitrary value it was.
    if negative && canonical_value == "0" {
        return None;
    }

    let sign = if negative { "-" } else { "" };
    Some(format!("{sign}{root}-{canonical_value}"))
}

/// Longest decimal literal, in significant digits, that either side of the
/// arithmetic may carry. Realistic inputs stay far inside `i128` (`10^36 <
/// i128::MAX`); anything that still overflows is refused by the checked
/// operations instead of producing a wrong rewrite.
const MAX_DECIMAL_DIGITS: usize = 18;

/// Largest spacing step a rewrite may produce (`100_000` steps).
const MAX_SPACING_STEPS: i128 = 400_000;

/// An exact, non-negative rational number in lowest terms.
///
/// Used by the arbitrary-length rewrite so that "is this value on the spacing
/// scale?" is decided by integer equality rather than by comparing floats:
/// `0.9rem` is exactly `3 * 0.3rem` here, and `0.2500000001rem` is exactly
/// *not* `0.25rem`, no matter what binary floating point says.
#[derive(Clone, Copy, Debug)]
struct Ratio {
    numerator: i128,
    denominator: i128,
}

impl Ratio {
    const ONE: Self = Self {
        numerator: 1,
        denominator: 1,
    };

    /// `numerator / denominator` in lowest terms.
    fn new(numerator: i128, denominator: i128) -> Option<Self> {
        if numerator < 0 || denominator <= 0 {
            return None;
        }
        let divisor = greatest_common_divisor(numerator, denominator);
        Some(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        })
    }

    /// The exact value of `mantissa / 10^scale`.
    fn from_decimal(mantissa: i128, scale: u32) -> Option<Self> {
        Self::new(mantissa, 10i128.checked_pow(scale)?)
    }

    /// The exact value of an `f64` option, read as its shortest decimal
    /// representation (`0.25` -> `1/4`, `16.0` -> `16`).
    fn from_f64(value: f64) -> Option<Self> {
        if !value.is_finite() || value <= 0.0 {
            return None;
        }
        let (mantissa, scale) = parse_decimal(&format!("{value}"))?;
        Self::from_decimal(mantissa, scale)
    }

    fn checked_div(self, other: Self) -> Option<Self> {
        Self::new(
            self.numerator.checked_mul(other.denominator)?,
            self.denominator.checked_mul(other.numerator)?,
        )
    }

    /// Exact equality by cross-multiplication. An overflow means equality
    /// cannot be proven, which must read as "not equal".
    fn equals(self, other: Self) -> bool {
        match (
            self.numerator.checked_mul(other.denominator),
            self.denominator.checked_mul(other.numerator),
        ) {
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
    }

    /// `self * 4` as an integer number of quarter steps, or `None` when `self`
    /// is not an exact multiple of `1/4` or the step count is out of range.
    fn quarter_steps(self) -> Option<i64> {
        let scaled = self.numerator.checked_mul(4)?;
        if scaled % self.denominator != 0 {
            return None;
        }
        let steps = scaled / self.denominator;
        (0..=MAX_SPACING_STEPS)
            .contains(&steps)
            .then_some(steps as i64)
    }
}

fn greatest_common_divisor(mut left: i128, mut right: i128) -> i128 {
    while right != 0 {
        let remainder = left % right;
        left = right;
        right = remainder;
    }
    left.max(1)
}

/// Parse a plain non-negative decimal (`0`, `16`, `0.25`, `.5`) as an exact
/// `mantissa / 10^scale` pair.
fn parse_decimal(input: &str) -> Option<(i128, u32)> {
    let (whole, fraction) = match input.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (input, ""),
    };
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }

    let digits = format!("{whole}{fraction}");
    let digits = digits.trim_start_matches('0');
    if digits.len() > MAX_DECIMAL_DIGITS {
        return None;
    }
    let mantissa = if digits.is_empty() {
        0
    } else {
        digits.parse::<i128>().ok()?
    };

    Some((mantissa, u32::try_from(fraction.len()).ok()?))
}

/// Split `16px` / `0.5rem` into an exact length and its unit.
fn parse_dimension(input: &str) -> Option<(Ratio, &str)> {
    let split = input.find(|character: char| !(character.is_ascii_digit() || character == '.'))?;
    let (number, unit) = input.split_at(split);
    if number.is_empty() || unit.is_empty() || number.matches('.').count() > 1 {
        return None;
    }

    let (mantissa, scale) = parse_decimal(number)?;
    Some((Ratio::from_decimal(mantissa, scale)?, unit))
}

/// `value * 4` is a whole number. Only used to validate an already-canonical
/// bare spacing value (`mt-1.25`); the arbitrary-length rewrite uses
/// `Ratio::quarter_steps` instead so it never depends on float rounding.
fn is_quarter_step(value: f64) -> bool {
    let scaled = value * 4.0;
    scaled.is_finite() && (scaled - scaled.round()).abs() < 1e-9
}

fn format_quarter_steps(steps: i64) -> String {
    let whole = steps / 4;
    match steps % 4 {
        0 => whole.to_string(),
        1 => format!("{whole}.25"),
        2 => format!("{whole}.5"),
        3 => format!("{whole}.75"),
        _ => unreachable!("quarter steps are in 0..4"),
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
    let value = collapse_value(family, value);
    // `-mt-0` computes the same zero as `mt-0` but is not a utility the design
    // system is guaranteed to emit, so a negative zero never takes part in a
    // rewrite.
    if negative && value.as_deref() == Some("0") {
        return None;
    }

    Some(CollapseMember {
        variants: variants.to_owned(),
        important,
        family,
        root,
        part,
        negative,
        value,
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
            if let Some(part) = member.part {
                // A physical member that already sets the inline axis would make
                // the converted token a duplicate (`ms-2 me-2 mx-2`), so refuse.
                // Physical members on the other axis are disjoint and are left
                // for `collapse_families` to merge afterwards.
                if part_mask(family, part) & (LEFT | RIGHT) != 0 {
                    unsupported = true;
                    break;
                }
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

    // A pass can expose a second shorthand (`ms-2 me-2 mt-2 mb-2` ->
    // `mx-2 mt-2 mb-2` -> `mx-2 my-2` -> `m-2`), so iterate to a fixed point.
    //
    // The bound is not a guess. `canonical_family_utilities` emits at most two
    // utilities for one group, so a productive pass over a group of three or
    // more members removes at least one token. A productive pass over a
    // two-member group can only differ from its input when it collapses the
    // pair into the single utility spanning both parts (a two-utility result on
    // two members is exactly the input, and is skipped), so it removes one
    // token too. Every productive pass therefore strictly shortens the list,
    // which bounds the loop by the initial length; the last pass is the one
    // that observes no change and breaks.
    let passes = current.len().saturating_add(1);
    for _ in 0..passes {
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
    fn spacing_rewrite_is_exact_in_every_direction() {
        // rem -> steps
        assert_eq!(canonical("mt-[0.5rem]"), "mt-2");
        // px -> the scale-independent `px` keyword
        assert_eq!(canonical("p-[1px]"), "p-px");
        assert_eq!(canonical("p-[0.0625rem]"), "p-px");
        // off-scale values are never rounded onto the scale
        assert_eq!(canonical("mt-[3.2px]"), "mt-[3.2px]");
        assert_eq!(canonical("mt-[1.5px]"), "mt-[1.5px]");
        assert_eq!(canonical("mt-[0.3rem]"), "mt-[0.3rem]");
        // a float epsilon must not be rounded away: this is a value change
        assert_eq!(canonical("mt-[0.2500000001rem]"), "mt-[0.2500000001rem]");
        // px -> steps against an explicit root font size
        let options = Options {
            root_font_px: 16.0,
            ..Options::default()
        };
        assert_eq!(canonicalize_list("mt-[16px]", &options), "mt-4");
        assert_eq!(canonical("mt-[16px]"), "mt-4");
        assert_eq!(canonical("p-[8px]"), "p-2");
        // px -> steps at a non-default root font size and spacing scale
        let options = Options {
            root_font_px: 10.0,
            spacing_rem: 0.5,
            ..Options::default()
        };
        assert_eq!(
            canonicalize_list("mt-[5px] mt-[2rem]", &options),
            "mt-1 mt-4"
        );
        // a scale that is not a binary fraction stays exact: 0.9rem is exactly
        // three 0.3rem steps, 0.1rem is not one
        let options = Options {
            spacing_rem: 0.3,
            ..Options::default()
        };
        assert_eq!(
            canonicalize_list("mt-[0.9rem] mt-[0.1rem]", &options),
            "mt-3 mt-[0.1rem]"
        );
        // a negative zero is not a utility we can prove exists
        assert_eq!(canonical("mt-[0px]"), "mt-0");
        assert_eq!(canonical("-mt-[0px]"), "-mt-[0px]");
        assert_eq!(canonical("mt-[-0px]"), "mt-[-0px]");
    }

    #[test]
    fn spacing_rewrite_can_be_disabled() {
        let options = Options {
            spacing_rewrite: false,
            ..Options::default()
        };
        // only the arbitrary-length rewrite is turned off ...
        assert_eq!(
            canonicalize_list("mt-[16px] p-[0.25rem] m-[0px] p-[1px]", &options),
            "mt-[16px] p-[0.25rem] m-[0px] p-[1px]"
        );
        // ... the rest of the per-token path still runs
        assert_eq!(
            canonicalize_list("!mt-[16px] bg-[#ffffff] mt-[0.3rem]", &options),
            "mt-[16px]! bg-[#fff] mt-[0.3rem]"
        );
        // and it does not leak into the collapse passes
        let options = Options {
            spacing_rewrite: false,
            collapse: true,
            ..Options::default()
        };
        assert_eq!(
            canonicalize_list("mt-[10px] mr-[10px] mb-[10px] ml-[10px]", &options),
            "mt-[10px] mr-[10px] mb-[10px] ml-[10px]"
        );
    }

    #[test]
    fn nonsensical_scale_disables_the_rewrite() {
        for spacing_rem in [0.0, -0.25, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let options = Options {
                spacing_rem,
                ..Options::default()
            };
            assert_eq!(
                canonicalize_list("mt-[16px] p-[0.25rem] p-[1px]", &options),
                "mt-[16px] p-[0.25rem] p-[1px]",
                "spacing_rem={spacing_rem}"
            );
        }
        for root_font_px in [0.0, -16.0, f64::NAN, f64::INFINITY] {
            let options = Options {
                root_font_px,
                ..Options::default()
            };
            assert_eq!(
                canonicalize_list("mt-[16px] p-[1px]", &options),
                "mt-[16px] p-[1px]",
                "root_font_px={root_font_px}"
            );
        }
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
    fn collapse_acceptance_table() {
        let options = collapse_options();

        assert_eq!(canonicalize_list("mt-2 mr-2 mb-2 ml-2", &options), "m-2");
        assert_eq!(
            canonicalize_list("mt-2 mr-2 mb-4 ml-2", &options),
            "mt-2 mr-2 mb-4 ml-2"
        );
        assert_eq!(canonicalize_list("mt-2 mb-2", &options), "my-2");
        // padding-inline and margin-inline are different properties: only the
        // members of one family can merge, and `px-2` is alone here
        assert_eq!(canonicalize_list("px-2 mx-2", &options), "px-2 mx-2");
        assert_eq!(
            canonicalize_list("hover:pt-2 hover:pr-2 hover:pb-2 hover:pl-2", &options),
            "hover:p-2"
        );

        // `!` is part of the group key, so an important member never merges
        // with a plain one; the plain members collapse among themselves and
        // every token keeps its own flag byte-for-byte
        assert_eq!(
            canonicalize_list("pt-2 pr-2 pb-2 pl-2!", &options),
            "py-2 pr-2 pl-2!"
        );
        assert_eq!(
            canonicalize_list("!mt-2 mr-2 mb-2 ml-2", &options),
            "mt-2! mx-2 mb-2"
        );

        // 10px is exactly 2.5 default spacing steps, so the per-token rewrite
        // runs first and the collapse then merges the already-canonical values
        assert_eq!(
            canonicalize_list("mt-[10px] mr-[10px] mb-[10px] ml-[10px]", &options),
            "m-2.5"
        );
        // off-scale arbitrary values block the collapse entirely
        assert_eq!(
            canonicalize_list("mt-[10.5px] mr-[10.5px] mb-[10.5px] ml-[10.5px]", &options),
            "mt-[10.5px] mr-[10.5px] mb-[10.5px] ml-[10.5px]"
        );
    }

    #[test]
    fn collapse_refuses_values_it_cannot_prove() {
        let options = collapse_options();
        for input in [
            // modifier
            "mt-2/50 mr-2/50 mb-2/50 ml-2/50",
            // type hint
            "mt-(length:--x) mr-(length:--x) mb-(length:--x) ml-(length:--x)",
            // arbitrary value
            "mt-[0.3rem] mr-[0.3rem] mb-[0.3rem] ml-[0.3rem]",
            // named value outside the scale
            "mt-card mr-card mb-card ml-card",
            // mixed signs
            "mt-2 -mr-2 mb-2 -ml-2",
            // negative zero
            "-mt-0 -mr-0 -mb-0 -ml-0",
            // a different value anywhere in the group
            "mt-2 mr-2 mb-2 ml-2 mx-3",
        ] {
            assert_eq!(canonicalize_list(input, &options), input, "{input}");
        }

        assert_eq!(canonicalize_list("mt-0 mr-0 mb-0 ml-0", &options), "m-0");
    }

    #[test]
    fn collapse_groups_are_scoped_by_variant() {
        let options = collapse_options();
        // a variant-scoped member is its own group: it never merges with the
        // unprefixed ones and never blocks their collapse
        assert_eq!(
            canonicalize_list("mt-2 mr-2 mb-2 dark:ml-2", &options),
            "my-2 mr-2 dark:ml-2"
        );
        assert_eq!(
            canonicalize_list("mt-2 mr-2 mb-2 ml-2 dark:mt-3", &options),
            "m-2 dark:mt-3"
        );
    }

    #[test]
    fn collapse_keeps_token_positions_and_order() {
        let options = collapse_options();
        // the merged shorthand takes the position of the group's first member
        assert_eq!(
            canonicalize_list("p-4 mt-2 mr-2 mb-2 ml-2 flex", &options),
            "p-4 m-2 flex"
        );
        assert_eq!(
            canonicalize_list("flex mt-2 mr-2 mb-2 ml-2 gap-2", &options),
            "flex m-2 gap-2"
        );
        // orthogonal longhands are already canonical in either order
        assert_eq!(canonicalize_list("mt-2 mr-2", &options), "mt-2 mr-2");
        assert_eq!(canonicalize_list("mr-2 mt-2", &options), "mr-2 mt-2");
        // two productive passes are needed here: mx+mt+mb -> mx+my -> m-2
        assert_eq!(canonicalize_list("mx-2 mt-2 mb-2", &options), "m-2");
        assert_eq!(canonicalize_list("mx-2 my-2", &options), "m-2");
    }

    #[test]
    fn logical_pairs_convert_only_when_every_member_agrees() {
        let logical = logical_options();

        assert_eq!(canonicalize_list("ms-2 me-2", &logical), "mx-2");
        assert_eq!(canonicalize_list("ps-2 pe-2", &logical), "px-2");
        assert_eq!(canonicalize_list("start-2 end-2", &logical), "inset-x-2");
        assert_eq!(
            canonicalize_list("hover:ms-2 hover:me-2", &logical),
            "hover:mx-2"
        );
        assert_eq!(canonicalize_list("-ms-2 -me-2", &logical), "-mx-2");
        // the converted token takes the position of the first member
        assert_eq!(
            canonicalize_list("flex ms-2 me-2 gap-2", &logical),
            "flex mx-2 gap-2"
        );

        for input in [
            // a lone logical utility is never rewritten to a physical one
            "ms-2",
            "ps-2",
            "start-2",
            "mbs-2",
            "inset-s-2",
            "scroll-ms-2",
            // differing values
            "ms-2 me-4",
            // a third logical member that would be dropped
            "ms-2 me-2 me-auto",
            // differing importance
            "ms-2 me-2!",
            // a physical inline member already covers the axis: converting
            // would only duplicate it
            "ms-2 me-2 mx-2",
            "ps-2 pe-2 px-2",
            // mixed families do not pair up
            "ms-2 pe-2",
        ] {
            assert_eq!(canonicalize_list(input, &logical), input, "{input}");
        }

        // collapse alone never touches logical utilities
        assert_eq!(
            canonicalize_list("ms-2 me-2", &collapse_options()),
            "ms-2 me-2"
        );
        // both passes compose: the pair converts, then the axis merges
        let both = collapse_and_logical_options();
        assert_eq!(canonicalize_list("ms-2 me-2 ps-2 pe-2", &both), "mx-2 px-2");
        assert_eq!(canonicalize_list("ms-2 me-2 mt-2 mb-2", &both), "m-2");
        // a block-axis physical member with the same value is disjoint from the
        // inline pair, so the pair still converts
        assert_eq!(canonicalize_list("ms-2 me-2 mt-2", &logical), "mx-2 mt-2");
        // ... but every member of the group must agree on the value, so an
        // unrelated value in the same family keeps the pair unchanged
        assert_eq!(
            canonicalize_list("ms-2 me-2 mt-3", &logical),
            "ms-2 me-2 mt-3"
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

    #[test]
    fn collapse_and_logical_outputs_are_idempotent() {
        let inputs = [
            "mt-2 mr-2 mb-2 ml-2",
            "mt-2 mr-2 mb-4 ml-2",
            "mt-2 mb-2",
            "px-2 mx-2",
            "hover:pt-2 hover:pr-2 hover:pb-2 hover:pl-2",
            "pt-2 pr-2 pb-2 pl-2!",
            "!mt-2 mr-2 mb-2 ml-2",
            "mt-[10px] mr-[10px] mb-[10px] ml-[10px]",
            "mt-[10.5px] mr-[10.5px] mb-[10.5px] ml-[10.5px]",
            "-mt-0 -mr-0 -mb-0 -ml-0",
            "mt-2/50 mr-2/50 mb-2/50 ml-2/50",
            "mx-2 mt-2 mb-2",
            "mx-2 my-2",
            "mt-px mr-px mb-px ml-px",
            "top-2 right-2 bottom-2 left-2",
            "gap-x-2 gap-y-2 border-spacing-x-2 border-spacing-y-2",
            "ms-2 me-2",
            "ms-2 me-4",
            "ms-2 me-2 me-auto",
            "ms-2 me-2!",
            "-ms-2 -me-2",
            "hover:ms-2 hover:me-2",
            "ms-2 me-2 mx-2",
            "ms-2 pe-2",
            "ms-2 me-2 ps-2 pe-2",
            "ms-2 me-2 mt-2 mb-2",
            "start-2 end-2",
            "flex ms-2 me-2 gap-2 px-2 mx-2",
            "",
        ];
        let option_sets = [
            collapse_options(),
            logical_options(),
            collapse_and_logical_options(),
            Options {
                spacing_rewrite: false,
                ..collapse_and_logical_options()
            },
        ];

        for input in inputs {
            for options in &option_sets {
                let once = canonicalize_list(input, options);
                let twice = canonicalize_list(&once, options);
                assert_eq!(once, twice, "input={input:?} options={options:?}");
            }
        }
    }
}
