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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateProperties(PropertySet);

#[derive(Clone, Debug, Eq, PartialEq)]
enum PropertySet {
    BuiltIn(u16),
    TopLevel {
        names: Arc<[Box<str>]>,
        indices: Arc<[u16]>,
    },
}

impl PropertySet {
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

fn is_subset<T: Ord>(part: &[T], whole: &[T]) -> bool {
    let mut whole = whole.iter();
    part.iter()
        .all(|item| whole.any(|candidate| candidate == item))
}

impl CandidateProperties {
    pub fn property_indices(&self) -> &[u16] {
        match &self.0 {
            PropertySet::BuiltIn(signature) => SIGNATURE_POOL[usize::from(*signature)],
            PropertySet::TopLevel { indices, .. } => indices,
        }
    }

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

fn sets_only(signature: u16, property: &str) -> bool {
    PROPERTY_INDEX
        .get(property)
        .is_some_and(|index| SIGNATURE_POOL[usize::from(signature)] == [*index])
}

fn variable_signature(base: &str, is_negative: bool) -> Option<u16> {
    if is_negative {
        VARIABLE_SIGNATURES.get(format!("-{base}").as_str())
    } else {
        VARIABLE_SIGNATURES.get(base)
    }
    .copied()
}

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
        let size = properties("size-4");
        let height = properties("h-4");
        assert!(!size.covers(&height));
        assert!(!height.covers(&size));
    }

    #[test]
    fn equal_indices_do_not_make_a_conflict() {
        let both = properties("border-spacing-2");
        let one_axis = properties("border-spacing-y-2");
        assert_eq!(both.property_indices(), one_axis.property_indices());
        assert!(!both.covers(&one_axis));
        assert!(!one_axis.covers(&both));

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
                assert!(properties.is_some(), "{input}");
            } else {
                assert!(properties.is_none(), "{input}");
            }
        }
    }
}
