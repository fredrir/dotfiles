use std::sync::Arc;

use biome_rowan::AstNode;
use biome_tailwind_syntax::{
    AnyTwCandidate, AnyTwFullCandidate, AnyTwValue, CssGenericComponentValueList,
};

use super::arbitrary_value_match::{starts_with_var_function, value_matches_type};
use super::candidate::{CandidatePlacement, Signature, named_or_number_text};
use super::design_system::TailwindDesignSystem;
use super::preset::{
    FUNCTIONAL_UTILITIES, MODIFIER_SIGNATURES, PROPERTY_INDEX, PROPERTY_SET_SIGNATURES,
    SIGNATURE_POOL, VARIABLE_SIGNATURES,
};
use super::preset_types::{ArbitraryBranch, CssDataType, Negative, ThemeNamespace};

/// The CSS properties a candidate sets, apart from their values and from the
/// candidate's variants. Two candidates with the same variants and equal
/// properties override each other.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateProperties(PropertySet);

#[derive(Clone, Debug, Eq, PartialEq)]
enum PropertySet {
    /// The properties of a built-in utility, as an index into
    /// `SIGNATURE_POOL`. Utilities share it only when they set the same
    /// properties under the same selectors and at-rules. An arbitrary-property
    /// candidate or a stylesheet utility shares it too when a built-in utility
    /// sets exactly its properties, as `[display:grid]` does with `flex`.
    BuiltIn(u16),
    /// The properties of an arbitrary-property candidate or a stylesheet
    /// utility that no built-in utility sets exactly, such as `--gap` in
    /// `[--gap:1rem]`. They're set outside any selector or at-rule.
    TopLevel {
        /// The property names, in ascending order.
        names: Arc<[Box<str>]>,
        /// The `PROPERTY_INDEX` indices of the names that have one, in
        /// ascending order. A name outside the index, such as `--gap`, has
        /// none, and is compared by name only.
        indices: Arc<[u16]>,
    },
}

impl PropertySet {
    /// The properties of a candidate that sets exactly `names`, in ascending
    /// order, outside any selector or at-rule.
    fn top_level(names: Arc<[Box<str>]>) -> Self {
        match PROPERTY_SET_SIGNATURES.get(names.join(";").as_str()) {
            Some(signature) => Self::BuiltIn(*signature),
            None => {
                let mut indices: Vec<u16> = names
                    .iter()
                    .filter_map(|name| PROPERTY_INDEX.get(name.as_ref()).copied())
                    .collect();
                indices.sort_unstable();
                Self::TopLevel {
                    names,
                    indices: Arc::from(indices),
                }
            }
        }
    }
}

/// Whether the ascending `part` is a subset of the ascending `whole`.
fn is_subset<T: Ord>(part: &[T], whole: &[T]) -> bool {
    let mut whole = whole.iter();
    part.iter()
        .all(|item| whole.any(|candidate| candidate == item))
}

impl CandidateProperties {
    /// The property indices into `PROPERTY_INDEX` that the candidate sets, in
    /// Tailwind's canonical property order.
    ///
    /// For a built-in utility these are the entries of its placement in
    /// `SIGNATURE_POOL`, which can also hold `MODIFIER_MARKER` — a sentinel
    /// that is not a `PROPERTY_INDEX` index — for the signatures a modifier
    /// widens. For an arbitrary-property candidate or a stylesheet utility
    /// they are the indices of its property names that `PROPERTY_INDEX` knows;
    /// a custom property such as `--gap` has none.
    ///
    /// Equal indices do not make two candidates conflict: a placement keeps
    /// its selector and at-rule scope out of the list, so `space-y-2` and
    /// `gap-y-2` share the index of `row-gap` while setting it on different
    /// elements. Use [`Self::covers`] to decide whether one candidate's
    /// declarations override another's.
    pub fn property_indices(&self) -> &[u16] {
        match &self.0 {
            PropertySet::BuiltIn(signature) => SIGNATURE_POOL[usize::from(*signature)],
            PropertySet::TopLevel { indices, .. } => indices,
        }
    }

    /// Whether `self` sets every property `other` sets, under the same
    /// selector and at-rule scope — the conditions for the rule of `self` to
    /// override `other` completely when Tailwind generates it later.
    ///
    /// Two built-in utilities only count when they share their `SIGNATURE_POOL`
    /// placement: entries that hold the same indices for different selectors,
    /// such as `border-spacing-x` and `border-spacing-y` (`border-spacing` is
    /// one index, the custom properties each axis also sets are not indexed),
    /// must not override each other. Two top-level rules compare by name, so an
    /// `@utility` that adds a property covers one that doesn't.
    ///
    /// A built-in utility and a top-level rule never cover each other: a
    /// placement's indices don't say which element it sets them on, so
    /// `[row-gap:1rem]` must not be read as overriding `space-y-2`.
    pub fn covers(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (PropertySet::BuiltIn(mine), PropertySet::BuiltIn(theirs)) => mine == theirs,
            (
                PropertySet::TopLevel { names: mine, .. },
                PropertySet::TopLevel { names: theirs, .. },
            ) => is_subset(theirs, mine),
            _ => false,
        }
    }

    /// Returns the properties `candidate` sets, or `None` when they can't be
    /// told:
    ///
    /// - Tailwind generates nothing for the candidate, as with an unknown
    ///   utility or variant.
    /// - More than one utility matches the candidate, such as a built-in
    ///   utility and a stylesheet utility of the same name. Tailwind
    ///   generates a rule from each.
    /// - The candidate is a utility that the stylesheet of `design` declares
    ///   with `@utility`, in a rule that holds more than plain declarations,
    ///   such as a nested rule or `@apply`, or that sets a property twice.
    ///   `design` doesn't record what such a rule compiles to.
    /// - The value has a type hint, as in `text-(length:--size)`. The hint
    ///   picks the properties, and `CandidatePlacement::of` doesn't read it.
    /// - The value is an arbitrary one whose type picks the properties in a
    ///   way `CandidatePlacement::of` can't follow, as in `bg-[10px]`.
    /// - The value is a theme key that the stylesheet of `design` pairs with
    ///   more properties than the utility sets by default, as
    ///   `--text-lg--font-weight` does.
    pub fn of(candidate: &AnyTwFullCandidate, design: &TailwindDesignSystem) -> Option<Self> {
        let CandidatePlacement {
            signature,
            single_rule,
            ..
        } = CandidatePlacement::of(candidate, design)?;
        if !single_rule {
            return None;
        }
        let inner = candidate.as_tw_full_candidate()?.candidate().ok()?;
        match (signature, inner) {
            (Signature::Pool(signature), AnyTwCandidate::TwFunctionalCandidate(functional)) => {
                let value = functional.value().ok()?;
                if has_type_hint(&value) {
                    return None;
                }
                let base = functional.base_token().ok()?;
                let base = base.text_trimmed();
                let is_negative = candidate.as_tw_full_candidate()?.negative_token().is_some();
                let signature = match &value {
                    AnyTwValue::TwCssVariableValue(_) => {
                        variable_signature(base, is_negative).unwrap_or(signature)
                    }
                    AnyTwValue::TwArbitraryValue(arbitrary)
                        if starts_with_var_function(&arbitrary.value()) =>
                    {
                        variable_signature(base, is_negative).unwrap_or(signature)
                    }
                    AnyTwValue::TwArbitraryValue(arbitrary)
                        if !is_arbitrary_type_known(
                            base,
                            is_negative,
                            signature,
                            &arbitrary.value(),
                        ) =>
                    {
                        return None;
                    }
                    _ => signature,
                };
                let mut sets_line_height = false;
                if let Some(key) = named_or_number_text(&value) {
                    let pairs =
                        |namespace, property| design.theme_pairs(namespace, key.text(), property);
                    if sets_only(signature, "font-size") {
                        if pairs(ThemeNamespace::Text, "letter-spacing")
                            || pairs(ThemeNamespace::Text, "font-weight")
                        {
                            return None;
                        }
                        sets_line_height = pairs(ThemeNamespace::Text, "line-height");
                    } else if sets_only(signature, "font-family")
                        && (pairs(ThemeNamespace::Font, "font-feature-settings")
                            || pairs(ThemeNamespace::Font, "font-variation-settings"))
                    {
                        return None;
                    }
                }
                // A font size whose theme key has a line height sets the same
                // properties as a font size with a line-height modifier.
                let signature = if functional.modifier().is_some() || sets_line_height {
                    MODIFIER_SIGNATURES
                        .get(&signature)
                        .copied()
                        .unwrap_or(signature)
                } else {
                    signature
                };
                Some(Self(PropertySet::BuiltIn(signature)))
            }
            (Signature::Pool(signature), _) => Some(Self(PropertySet::BuiltIn(signature))),
            (
                Signature::Property(_) | Signature::CustomProperty,
                AnyTwCandidate::TwArbitraryCandidate(arbitrary),
            ) => {
                let property = arbitrary.property_token().ok()?;
                Some(Self(PropertySet::top_level(Arc::from([Box::from(
                    property.text_trimmed(),
                )]))))
            }
            (Signature::Custom { properties, .. }, _) => {
                Some(Self(PropertySet::top_level(properties?)))
            }
            _ => None,
        }
    }
}

/// Whether the `SIGNATURE_POOL` entry `signature` holds `property` alone.
fn sets_only(signature: u16, property: &str) -> bool {
    PROPERTY_INDEX
        .get(property)
        .is_some_and(|index| SIGNATURE_POOL[usize::from(signature)] == [*index])
}

/// The `SIGNATURE_POOL` index of the utility `base` with a `var()` value,
/// when it isn't the one of its `Fallback` branch.
fn variable_signature(base: &str, is_negative: bool) -> Option<u16> {
    if is_negative {
        VARIABLE_SIGNATURES.get(format!("-{base}").as_str())
    } else {
        VARIABLE_SIGNATURES.get(base)
    }
    .copied()
}

/// Whether `CandidatePlacement::of` read the type of `value`, an arbitrary
/// value of the utility `base`, the way Tailwind does, given the `signature`
/// it resolved to. The type doesn't matter for a utility without typed branches.
///
/// The type is unknown in two cases:
///
/// - The value is a color that holds a math function, as in
///   `border-[hsl(calc(180+30)_50%_50%)]`. It passes for a length too, and
///   Tailwind and the typed branches don't settle that the same way.
/// - The typed branches lead to several placements, as those of `bg` and
///   `mask` do, and the value resolved to one of them. Tailwind reads
///   `bg-[10px]` as a position, while the `Length` branch makes it a size.
fn is_arbitrary_type_known(
    base: &str,
    is_negative: bool,
    signature: u16,
    value: &CssGenericComponentValueList,
) -> bool {
    let Some(entry) = FUNCTIONAL_UTILITIES.get(base) else {
        return true;
    };
    let branches = match (is_negative, entry.negative) {
        (
            true,
            Some(Negative::Distinct {
                arbitrary_branches, ..
            }),
        ) => arbitrary_branches,
        _ => entry.arbitrary_branches,
    };
    let mut typed = branches.iter().filter_map(|branch| match branch {
        ArbitraryBranch::Typed(_, _, typed, _) => Some(*typed),
        ArbitraryBranch::Fallback(..) => None,
    });
    let Some(first) = typed.next() else {
        return true;
    };
    if value_matches_type(value, CssDataType::Color)
        && value_matches_type(value, CssDataType::Length)
    {
        return false;
    }
    typed.all(|other| other == first)
        || branches.iter().any(|branch| {
            matches!(branch, ArbitraryBranch::Fallback(_, fallback, _) if *fallback == signature)
        })
}

/// Whether `value` starts with a type hint, such as `length:` in
/// `text-(length:--size)` and `text-[length:var(--size)]`.
fn has_type_hint(value: &AnyTwValue) -> bool {
    match value {
        AnyTwValue::TwCssVariableValue(variable) => variable.type_hint().is_some(),
        AnyTwValue::TwArbitraryValue(arbitrary) => arbitrary
            .value()
            .syntax()
            .first_token()
            .and_then(|token| token.next_token())
            .is_some_and(|token| token.text_trimmed() == ":"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use biome_rowan::AstSeparatedList;
    use biome_tailwind_parser::parse_tailwind;

    use super::*;

    fn properties(input: &str) -> CandidateProperties {
        let design = TailwindDesignSystem::default();
        let parsed = parse_tailwind(input);
        let candidate = parsed.tree().candidates().iter().next().unwrap().unwrap();
        CandidateProperties::of(&candidate, &design).unwrap_or_else(|| panic!("{input}"))
    }

    #[test]
    fn candidates_that_share_a_placement_cover_each_other() {
        let wide = properties("p-4");
        let narrow = properties("p-2");
        assert_eq!(wide.property_indices(), narrow.property_indices());
        assert!(wide.covers(&narrow));
        assert!(narrow.covers(&wide));
    }

    #[test]
    fn a_shorthand_does_not_cover_its_longhand() {
        let padding = properties("p-4");
        let inline = properties("px-6");
        assert!(!padding.covers(&inline));
        assert!(!inline.covers(&padding));
    }

    #[test]
    fn a_property_subset_of_another_placement_does_not_cover_it() {
        // `h-4` sets a subset of what `size-4` sets, but the placement doesn't
        // record which element it sets it on, so neither rule may be read as
        // overriding the other.
        let size = properties("size-4");
        let height = properties("h-4");
        assert!(!size.covers(&height));
        assert!(!height.covers(&size));
    }

    #[test]
    fn equal_indices_do_not_make_a_conflict() {
        // The two axes of `border-spacing` set the same indexed property; the
        // custom properties that differ are absent from `PROPERTY_INDEX`.
        let both = properties("border-spacing-2");
        let one_axis = properties("border-spacing-y-2");
        assert_eq!(both.property_indices(), one_axis.property_indices());
        assert!(!both.covers(&one_axis));
        assert!(!one_axis.covers(&both));

        // The logical sizes have no index at all, so an empty list proves
        // nothing: `inline-4` and `block-4` set different properties.
        let inline = properties("inline-4");
        let block = properties("block-4");
        assert!(inline.property_indices().is_empty());
        assert_eq!(inline.property_indices(), block.property_indices());
        assert!(!inline.covers(&block));
        assert!(!block.covers(&inline));
    }

    #[test]
    fn top_level_properties_cover_each_other_by_name() {
        let one = properties("[--gap:1rem]");
        let two = properties("[--gap:2rem]");
        assert!(one.property_indices().is_empty(), "`--gap` has no index");
        assert!(one.covers(&two));
        assert!(two.covers(&one));

        let gap = properties("[gap:1rem]");
        assert!(!gap.covers(&one));
        assert!(!one.covers(&gap));
    }

    #[test]
    fn a_top_level_rule_never_covers_a_built_in_placement() {
        let space = properties("space-y-2");
        let arbitrary = properties("[row-gap:1rem]");
        assert!(!space.covers(&arbitrary));
        assert!(!arbitrary.covers(&space));
    }

    #[test]
    fn an_arbitrary_property_setting_a_built_in_utility_shares_its_placement() {
        let arbitrary = properties("[display:grid]");
        let flex = properties("flex");
        assert!(arbitrary.covers(&flex));
        assert!(flex.covers(&arbitrary));
    }

    #[test]
    fn properties_are_unknown_for_ambiguous_candidates() {
        for input in ["bg-[10px]", "text-(length:--size)", "custom", "text-lg"] {
            let design = TailwindDesignSystem::default();
            let parsed = parse_tailwind(input);
            let candidate = parsed.tree().candidates().iter().next().unwrap().unwrap();
            let properties = CandidateProperties::of(&candidate, &design);
            if input == "text-lg" {
                // Paired with a line height, the same placement as `text-lg/6`.
                assert!(properties.is_some(), "{input}");
            } else {
                assert!(properties.is_none(), "{input}");
            }
        }
    }
}
