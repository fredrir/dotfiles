
use std::cmp::Ordering;
use std::sync::Arc;

use biome_rowan::{AstNode, AstSeparatedList, TokenText};
use biome_tailwind_parser::parse_tailwind;
use biome_tailwind_syntax::{
    AnyTwCandidate, AnyTwFullCandidate, AnyTwModifier, AnyTwValue, CssGenericComponentValueList,
    TwCssVariableValue, TwFullCandidate, TwFunctionalCandidate, TwNumberValue,
};

use super::arbitrary_value_match::value_matches_type;
use super::design_system::{
    BareValueType, CustomFunctionalUtility, TailwindDesignSystem, ValueArgument,
    declared_properties,
};
use super::preset::{
    FUNCTIONAL_UTILITIES, KEYWORD_POOL, MODIFIER_SIGNATURES, PROPERTY_INDEX, SIGNATURE_POOL,
    STATIC_UTILITIES,
};
use super::preset_types::{
    ArbitraryBranch, CssDataType, ModifierKind, NamedBranch, NamedValueType, Negative,
    ThemeNamespace, UtilityEntry,
};
use super::variants::{VariantKey, variant_keys_from_candidate};

#[derive(Clone, Debug)]
pub(crate) struct CandidatePlacement {
    pub(crate) signature: Signature,
    pub(crate) count: u8,
    pub(crate) variants: Vec<VariantKey>,
    pub(crate) single_rule: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum Signature {
    Pool(u16),
    Custom {
        order: Box<[u16]>,
        properties: Option<Arc<[Box<str>]>>,
    },
    Property(u16),
    CustomProperty,
}

impl Signature {
    fn as_slice(&self) -> &[u16] {
        match self {
            Self::Pool(index) => SIGNATURE_POOL[usize::from(*index)],
            Self::Custom { order, .. } => order,
            Self::Property(index) => std::slice::from_ref(index),
            Self::CustomProperty => &[],
        }
    }
}

impl PartialEq for Signature {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for Signature {}

impl PartialOrd for Signature {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Signature {
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b) = (self.as_slice(), other.as_slice());
        let mut i = 0;
        while i < a.len() && i < b.len() && a[i] == b[i] {
            i += 1;
        }
        match (a.get(i), b.get(i)) {
            (Some(a), Some(b)) => a.cmp(b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
}

impl CandidatePlacement {
    pub(crate) fn of(
        candidate: &AnyTwFullCandidate,
        design: &TailwindDesignSystem,
    ) -> Option<Self> {
        let key = Self::from_candidate(candidate, design);
        if !design.has_functional_utilities() {
            return key;
        }
        let AnyTwFullCandidate::TwFullCandidate(node) = candidate else {
            return key;
        };
        let Ok(inner) = node.candidate() else {
            return key;
        };
        let base = match &inner {
            AnyTwCandidate::TwFunctionalCandidate(functional) => functional.base_token(),
            AnyTwCandidate::TwStaticCandidate(candidate) => candidate.base_token(),
            _ => return key,
        };
        let Ok(base) = base else {
            return key;
        };
        let base = base.text_trimmed();
        if !design.is_functional_root(base) {
            return key;
        }
        let key = match &inner {
            AnyTwCandidate::TwFunctionalCandidate(functional) => or_first(
                key,
                Self::from_custom_functional(node, functional, base, design),
            ),
            _ => key,
        };
        let has_built_in_prefix = base
            .match_indices('-')
            .any(|(end, _)| FUNCTIONAL_UTILITIES.contains_key(&base[..end]));
        if !has_built_in_prefix {
            return key;
        }
        let parse = parse_tailwind(&candidate.syntax().text_trimmed().to_string());
        if parse.has_errors() {
            return key;
        }
        match parse.tree().candidates().iter().flatten().next() {
            Some(candidate) => or_first(key, Self::from_candidate(&candidate, design)),
            None => key,
        }
    }

    fn from_custom_functional(
        node: &TwFullCandidate,
        functional: &TwFunctionalCandidate,
        base: &str,
        design: &TailwindDesignSystem,
    ) -> Option<Self> {
        if node.legacy_important_token().is_some() && node.excl_token().is_some() {
            return None;
        }
        let negative_root;
        let root = if node.negative_token().is_some() {
            negative_root = format!("-{base}");
            &negative_root
        } else {
            base
        };
        let value = functional.value().ok()?;
        let modifier = functional.modifier();
        let compiled: Vec<_> = design
            .functional_utility(root)
            .iter()
            .filter_map(|utility| {
                compile_custom_functional(utility, &value, modifier.as_ref(), design)
            })
            .collect();
        let single_rule = compiled.len() == 1;
        let (signature, count) = compiled
            .into_iter()
            .min_by(|(s1, c1), (s2, c2)| s1.cmp(s2).then_with(|| c2.cmp(c1)))?;
        let variants = variant_keys_from_candidate(node, design)?;
        Some(Self {
            signature,
            count,
            variants,
            single_rule,
        })
    }

    fn from_candidate(
        candidate: &AnyTwFullCandidate,
        design: &TailwindDesignSystem,
    ) -> Option<Self> {
        let AnyTwFullCandidate::TwFullCandidate(node) = candidate else {
            return None;
        };

        let variants = variant_keys_from_candidate(node, design)?;

        if node.legacy_important_token().is_some() && node.excl_token().is_some() {
            return None;
        }

        let is_negative = node.negative_token().is_some();

        let inner = node.candidate().ok()?;
        let built_in = built_in_placement(&inner, is_negative, design);

        let custom = if design.has_utilities() && !is_negative {
            let name = inner.syntax().text_trimmed().to_string();
            design
                .utility(&name)
                .map(|utility| (utility, STATIC_UTILITIES.contains_key(name.as_str())))
        } else {
            None
        };
        if let Some((utility, false)) = custom {
            return Some(Self {
                signature: Signature::Custom {
                    order: utility.signature.clone(),
                    properties: utility.properties.clone(),
                },
                count: utility.count,
                variants,
                single_rule: built_in.is_none(),
            });
        }

        let (signature, count) = built_in?;
        Some(Self {
            signature,
            count,
            variants,
            single_rule: custom.is_none(),
        })
    }
}

fn built_in_placement(
    inner: &AnyTwCandidate,
    is_negative: bool,
    design: &TailwindDesignSystem,
) -> Option<(Signature, u8)> {
    match inner {
        AnyTwCandidate::TwArbitraryCandidate(a) => {
            let property_token = a.property_token().ok()?;
            if let Some(modifier) = a.modifier()
                && !modifier_accepted(ModifierKind::Opacity, &modifier, design)
            {
                return None;
            }
            let signature = PROPERTY_INDEX
                .get(property_token.text_trimmed())
                .map_or(Signature::CustomProperty, |&property_idx| {
                    Signature::Property(property_idx)
                });
            Some((signature, 1))
        }
        AnyTwCandidate::TwBogusCandidate(_) => None,

        AnyTwCandidate::TwStaticCandidate(s) => {
            let name = s.base_token().ok()?;
            let name = name.text_trimmed();
            if let Some(modifier) = s.modifier() {
                if is_negative {
                    None
                } else {
                    FUNCTIONAL_UTILITIES.get(name).and_then(|entry| {
                        let placement =
                            if modifier_accepted(ModifierKind::Opacity, &modifier, design) {
                                entry.bare_opacity
                            } else {
                                entry.bare_name
                            };
                        placement.map(|(sig, count)| (Signature::Pool(sig), count))
                    })
                }
            } else if let Some(entry) = STATIC_UTILITIES
                .get(name)
                .filter(|entry| !is_negative || entry.has_negative)
            {
                Some((Signature::Pool(entry.sig), entry.count))
            } else if !is_negative
                && let Some(entry) = FUNCTIONAL_UTILITIES.get(name)
                && let Some((sig, count)) = entry.bare
            {
                Some((Signature::Pool(sig), count))
            } else {
                None
            }
        }

        AnyTwCandidate::TwFunctionalCandidate(f) => {
            let base = f.base_token().ok()?;

            let value = f.value().ok()?;

            if f.modifier().is_none()
                && let Some(text) = named_text(&value)
                && let Some(entry) = joined_static_entry(base.text_trimmed(), text.text())
                && (!is_negative || entry.has_negative)
            {
                Some((Signature::Pool(entry.sig), entry.count))
            } else {
                let entry = FUNCTIONAL_UTILITIES.get(base.text_trimmed())?;

                let (named_branches, arbitrary_branches) = if is_negative {
                    match entry.negative {
                        None => return None,
                        Some(Negative::SameBranches) => {
                            (entry.named_branches, entry.arbitrary_branches)
                        }
                        Some(Negative::Distinct {
                            named_branches,
                            arbitrary_branches,
                        }) => (named_branches, arbitrary_branches),
                    }
                } else {
                    (entry.named_branches, entry.arbitrary_branches)
                };

                let modifier = f.modifier();
                let resolved = if let AnyTwValue::TwArbitraryValue(arb) = &value {
                    resolve_arbitrary_branch(
                        arbitrary_branches,
                        &arb.value(),
                        modifier.as_ref(),
                        design,
                    )
                } else if let AnyTwValue::TwCssVariableValue(variable) = &value {
                    resolve_css_variable_branch(
                        arbitrary_branches,
                        css_variable_type_hint(variable),
                        modifier.as_ref(),
                        design,
                    )
                } else {
                    resolve_named_branch(named_branches, &value, modifier.as_ref(), design)
                };
                resolved.map(|(signature, count)| {
                    let (signature, count) = adjust_functional_signature(
                        base.text_trimmed(),
                        &value,
                        modifier.as_ref(),
                        signature,
                        count,
                        design,
                    );
                    (Signature::Pool(signature), count)
                })
            }
        }
    }
}

fn adjust_functional_signature(
    base: &str,
    value: &AnyTwValue,
    modifier: Option<&AnyTwModifier>,
    signature: u16,
    count: u8,
    design: &TailwindDesignSystem,
) -> (u16, u8) {
    let adds_property = modifier.is_some()
        || (base == "text"
            && named_or_number_text(value).is_some_and(|text| {
                design.theme_pairs(ThemeNamespace::Text, text.text(), "line-height")
            }));
    if !adds_property {
        return (signature, count);
    }
    let Some(adjusted) = MODIFIER_SIGNATURES.get(&signature).copied() else {
        return (signature, count);
    };
    let properties = u8::try_from(SIGNATURE_POOL[usize::from(adjusted)].len()).unwrap_or(u8::MAX);
    (adjusted, count.max(properties))
}

fn or_first(
    placement: Option<CandidatePlacement>,
    other: Option<CandidatePlacement>,
) -> Option<CandidatePlacement> {
    let (Some(first), Some(second)) = (&placement, &other) else {
        return placement.or(other);
    };
    let mut placement = if second
        .signature
        .cmp(&first.signature)
        .then_with(|| first.count.cmp(&second.count))
        .is_lt()
    {
        other
    } else {
        placement
    }?;
    placement.single_rule = false;
    Some(placement)
}

fn compile_custom_functional(
    utility: &CustomFunctionalUtility,
    value: &AnyTwValue,
    modifier: Option<&AnyTwModifier>,
    design: &TailwindDesignSystem,
) -> Option<(Signature, u8)> {
    let modifier = match modifier {
        None => None,
        Some(AnyTwModifier::TwModifier(modifier)) => Some(modifier.value().ok()?),
        Some(AnyTwModifier::TwBogusModifier(_)) => return None,
    };
    let mut used_value = false;
    let mut resolved_value = false;
    let mut used_modifier = false;
    let mut resolved_modifier = false;
    let mut resolved_ratio = false;
    let mut kept = Vec::with_capacity(utility.declarations.len());
    'declarations: for declaration in &utility.declarations {
        let mut resolved_non_ratio = false;
        for function in &declaration.functions {
            if function.is_modifier {
                used_modifier = true;
                let resolved = modifier.as_ref().is_some_and(|modifier| {
                    resolve_value_function(&function.arguments, modifier, None, design).is_some()
                });
                if !resolved {
                    continue 'declarations;
                }
                resolved_modifier = true;
            } else {
                used_value = true;
                match resolve_value_function(&function.arguments, value, modifier.as_ref(), design)
                {
                    None => continue 'declarations,
                    Some(is_ratio) => {
                        resolved_value = true;
                        resolved_ratio |= is_ratio;
                        resolved_non_ratio |= !is_ratio;
                    }
                }
            }
        }
        kept.push((declaration, resolved_non_ratio));
    }
    if !used_value
        || !resolved_value
        || modifier.is_some() && used_modifier && !resolved_modifier
        || resolved_ratio && resolved_modifier
        || modifier.is_some() && !resolved_ratio && !resolved_modifier
    {
        return None;
    }
    if resolved_ratio {
        kept.retain(|(_, resolved_non_ratio)| !resolved_non_ratio);
    }
    let count = u8::try_from(kept.len()).unwrap_or(u8::MAX);
    let properties = if utility.has_only_declarations {
        declared_properties(kept.iter().map(|(declaration, _)| &*declaration.name))
    } else {
        None
    };
    let mut order: Vec<u16> = kept
        .into_iter()
        .filter_map(|(declaration, _)| declaration.property)
        .collect();
    order.sort_unstable();
    order.dedup();
    Some((
        Signature::Custom {
            order: order.into_boxed_slice(),
            properties,
        },
        count,
    ))
}

fn resolve_value_function(
    arguments: &[ValueArgument],
    value: &AnyTwValue,
    denominator: Option<&AnyTwValue>,
    design: &TailwindDesignSystem,
) -> Option<bool> {
    arguments.iter().find_map(|argument| {
        let matched = match argument {
            ValueArgument::Literal(literal) => {
                named_or_number_text(value).is_some_and(|text| text.text() == literal.as_ref())
            }
            ValueArgument::Theme(reference) => named_or_number_text(value)
                .is_some_and(|text| design.has_theme_value(reference, text.text())),
            ValueArgument::Bare(BareValueType::Integer) => is_bare_integer(value),
            ValueArgument::Bare(BareValueType::Number) => matches!(value,
                AnyTwValue::TwNumberValue(number) if bare_number(number).is_some_and(is_quarter_step)),
            ValueArgument::Bare(BareValueType::Percentage) => matches!(value,
                AnyTwValue::TwPercentageValue(percentage) if percentage
                    .value_token()
                    .is_ok_and(|token| is_bare_integer_text(token.text_trimmed()))),
            ValueArgument::Bare(BareValueType::Ratio) => {
                if is_integral_number(value) && denominator.is_some_and(is_integral_number) {
                    return Some(true);
                }
                false
            }
            ValueArgument::AnyArbitrary => matches!(
                value,
                AnyTwValue::TwArbitraryValue(_) | AnyTwValue::TwCssVariableValue(_)
            ),
            ValueArgument::Arbitrary(data_type) => match (value, data_type) {
                (AnyTwValue::TwArbitraryValue(arbitrary), Some(data_type)) => {
                    value_matches_type(&arbitrary.value(), *data_type)
                }
                _ => false,
            },
        };
        matched.then_some(false)
    })
}

fn is_integral_number(value: &AnyTwValue) -> bool {
    let AnyTwValue::TwNumberValue(number) = value else {
        return false;
    };
    number
        .value_token()
        .ok()
        .and_then(|token| token.text_trimmed().parse::<f64>().ok())
        .is_some_and(|n| n.fract() == 0.0)
}

fn is_bare_integer_text(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
}

fn entry_has_ratio_branch(branches: &[NamedBranch]) -> bool {
    branches
        .iter()
        .any(|b| matches!(b, NamedBranch::Typed(NamedValueType::Ratio, ..)))
}

fn is_fraction_modifier(
    value: &AnyTwValue,
    modifier: &AnyTwModifier,
    branches: &[NamedBranch],
) -> bool {
    let AnyTwModifier::TwModifier(m) = modifier else {
        return false;
    };
    is_bare_integer(value)
        && m.value()
            .is_ok_and(|denominator| is_bare_integer(&denominator))
        && entry_has_ratio_branch(branches)
}

fn bare_number(number: &TwNumberValue) -> Option<f64> {
    let token = number.value_token().ok()?;
    let text = token.text_trimmed();
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (text, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let canonical = digits(whole)
        && (whole == "0" || !whole.starts_with('0'))
        && fraction.is_none_or(|fraction| digits(fraction) && !fraction.ends_with('0'));
    if canonical { text.parse().ok() } else { None }
}

fn is_bare_integer(value: &AnyTwValue) -> bool {
    matches!(value, AnyTwValue::TwNumberValue(number)
        if bare_number(number).is_some_and(|n| n.fract() == 0.0))
}

fn is_quarter_step(n: f64) -> bool {
    (n * 4.0).fract() == 0.0
}

fn named_text(value: &AnyTwValue) -> Option<TokenText> {
    let AnyTwValue::TwNamedValue(named) = value else {
        return None;
    };
    named
        .value_token()
        .ok()
        .map(|token| token.token_text_trimmed())
}

pub(super) fn named_or_number_text(value: &AnyTwValue) -> Option<TokenText> {
    match value {
        AnyTwValue::TwNamedValue(named) => named
            .value_token()
            .ok()
            .map(|token| token.token_text_trimmed()),
        AnyTwValue::TwNumberValue(number) => number
            .value_token()
            .ok()
            .map(|token| token.token_text_trimmed()),
        _ => None,
    }
}

fn named_value_type_matches(
    value_type: NamedValueType,
    value: &AnyTwValue,
    has_fraction_modifier: bool,
) -> bool {
    match (value_type, value, has_fraction_modifier) {
        (NamedValueType::Integer, AnyTwValue::TwNumberValue(_), false) => is_bare_integer(value),
        (NamedValueType::Multiplier, AnyTwValue::TwNumberValue(number), false) => {
            bare_number(number).is_some_and(is_quarter_step)
        }
        (NamedValueType::Percentage, AnyTwValue::TwPercentageValue(_), false)
        | (NamedValueType::Ratio, AnyTwValue::TwNumberValue(_), true) => true,
        _ => false,
    }
}

fn joined_static_entry(base: &str, value: &str) -> Option<&'static UtilityEntry> {
    const LONGEST_STATIC_NAME: usize = 32;
    let len = base.len() + 1 + value.len();
    if len > LONGEST_STATIC_NAME {
        return None;
    }
    let mut buf = [0u8; LONGEST_STATIC_NAME];
    buf[..base.len()].copy_from_slice(base.as_bytes());
    buf[base.len()] = b'-';
    buf[base.len() + 1..len].copy_from_slice(value.as_bytes());
    let name = str::from_utf8(&buf[..len]).ok()?;
    STATIC_UTILITIES.get(name)
}

fn resolve_named_branch(
    branches: &[NamedBranch],
    value: &AnyTwValue,
    modifier: Option<&AnyTwModifier>,
    design: &TailwindDesignSystem,
) -> Option<(u16, u8)> {
    let has_fraction_modifier = match modifier {
        None => false,
        Some(m) if is_fraction_modifier(value, m, branches) => true,
        Some(AnyTwModifier::TwModifier(_)) => false,
        Some(AnyTwModifier::TwBogusModifier(_)) => return None,
    };

    for &branch in branches {
        let (modifier_kind, property_idx, property_count) = match branch {
            NamedBranch::Theme(namespace, m, p, c) => {
                if has_fraction_modifier {
                    continue;
                }
                let Some(text) = named_or_number_text(value) else {
                    continue;
                };
                if !design.has_theme_key(namespace, text.text()) {
                    continue;
                }
                (m, p, c)
            }
            NamedBranch::Keyword(pool_idx, m, p, c) => {
                let Some(text) = named_text(value) else {
                    continue;
                };
                if !KEYWORD_POOL[usize::from(pool_idx)].contains(&text.text()) {
                    continue;
                }
                (m, p, c)
            }
            NamedBranch::Typed(value_type, m, p, c) => {
                if !named_value_type_matches(value_type, value, has_fraction_modifier) {
                    continue;
                }
                (m, p, c)
            }
        };
        if !has_fraction_modifier
            && let Some(modifier) = modifier
            && !modifier_accepted(modifier_kind, modifier, design)
        {
            return None;
        }
        return Some((property_idx, property_count));
    }
    None
}

fn modifier_accepted(
    kind: ModifierKind,
    modifier: &AnyTwModifier,
    design: &TailwindDesignSystem,
) -> bool {
    let AnyTwModifier::TwModifier(modifier) = modifier else {
        return false;
    };
    let Ok(value) = modifier.value() else {
        return false;
    };
    match kind {
        ModifierKind::None => false,
        ModifierKind::Opacity => is_numeric_modifier(&value),
        ModifierKind::LineHeight => {
            is_numeric_modifier(&value)
                || matches!(&value, AnyTwValue::TwNamedValue(_))
                    && named_text(&value).is_some_and(|text| {
                        design.has_theme_key(ThemeNamespace::Leading, text.text())
                    })
        }
    }
}

fn is_numeric_modifier(value: &AnyTwValue) -> bool {
    match value {
        AnyTwValue::TwNumberValue(number) => bare_number(number).is_some_and(is_quarter_step),
        AnyTwValue::TwArbitraryValue(_) | AnyTwValue::TwCssVariableValue(_) => true,
        _ => false,
    }
}

fn resolve_arbitrary_branch(
    branches: &[ArbitraryBranch],
    list: &CssGenericComponentValueList,
    modifier: Option<&AnyTwModifier>,
    design: &TailwindDesignSystem,
) -> Option<(u16, u8)> {
    if let Some(hint) = arbitrary_type_hint(list) {
        return resolve_hinted_branch(branches, hint, modifier, design);
    }
    for &branch in branches {
        let (modifier_kind, property_idx, property_count) = match branch {
            ArbitraryBranch::Typed(value_type, m, p, c) => {
                if !value_matches_type(list, value_type) {
                    continue;
                }
                (m, p, c)
            }
            ArbitraryBranch::Fallback(m, p, c) => (m, p, c),
        };
        if let Some(modifier) = modifier
            && !modifier_accepted(modifier_kind, modifier, design)
        {
            return None;
        }
        return Some((property_idx, property_count));
    }
    None
}

fn resolve_hinted_branch(
    branches: &[ArbitraryBranch],
    hint: CssDataType,
    modifier: Option<&AnyTwModifier>,
    design: &TailwindDesignSystem,
) -> Option<(u16, u8)> {
    for &branch in branches {
        let ArbitraryBranch::Typed(value_type, modifier_kind, property_idx, property_count) =
            branch
        else {
            continue;
        };
        if value_type != hint {
            continue;
        }
        if let Some(modifier) = modifier
            && !modifier_accepted(modifier_kind, modifier, design)
        {
            return None;
        }
        return Some((property_idx, property_count));
    }
    for &branch in branches {
        let ArbitraryBranch::Fallback(modifier_kind, property_idx, property_count) = branch else {
            continue;
        };
        if let Some(modifier) = modifier
            && !modifier_accepted(modifier_kind, modifier, design)
        {
            return None;
        }
        return Some((property_idx, property_count));
    }
    None
}

fn arbitrary_type_hint(list: &CssGenericComponentValueList) -> Option<CssDataType> {
    let first = list.syntax().first_token()?;
    let colon = first.next_token()?;
    if colon.text_trimmed() != ":" {
        return None;
    }
    CssDataType::from_name(first.text_trimmed())
}

fn css_variable_type_hint(variable: &TwCssVariableValue) -> Option<CssDataType> {
    let hint = variable.type_hint()?;
    CssDataType::from_name(hint.name_token().ok()?.text_trimmed())
}

fn resolve_css_variable_branch(
    branches: &[ArbitraryBranch],
    hint: Option<CssDataType>,
    modifier: Option<&AnyTwModifier>,
    design: &TailwindDesignSystem,
) -> Option<(u16, u8)> {
    if let Some(hint) = hint {
        return resolve_hinted_branch(branches, hint, modifier, design);
    }
    let (modifier_kind, property_idx, property_count) =
        branches.iter().find_map(|&branch| match branch {
            ArbitraryBranch::Fallback(m, p, c) => Some((m, p, c)),
            ArbitraryBranch::Typed(..) => None,
        })?;
    if let Some(modifier) = modifier
        && !modifier_accepted(modifier_kind, modifier, design)
    {
        return None;
    }
    Some((property_idx, property_count))
}

#[cfg(test)]
mod tests {
    use super::super::preset_types::CssDataType;
    use super::*;

    fn placement(input: &str) -> CandidatePlacement {
        let parsed = parse_tailwind(input);
        let candidate = parsed.tree().candidates().iter().next().unwrap().unwrap();
        CandidatePlacement::of(&candidate, &TailwindDesignSystem::default()).unwrap()
    }

    #[test]
    fn arbitrary_type_hint_selects_the_typed_branch() {
        let font_size = placement("text-[13px]");
        let color = placement("text-red-500");
        assert_ne!(font_size.signature, color.signature);

        assert_eq!(
            placement("text-[length:var(--x)]").signature,
            font_size.signature
        );
        assert_eq!(
            placement("text-(length:--x)").signature,
            font_size.signature
        );
        assert_eq!(
            placement("text-[color:var(--x)]").signature,
            color.signature
        );
        assert_eq!(placement("text-(color:--x)").signature, color.signature);
        assert!(placement("text-[color:var(--x)]").single_rule);
    }

    #[test]
    fn arbitrary_candidate_takes_signature_from_property_index() {
        let display_idx = *PROPERTY_INDEX.get("display").unwrap();
        let parsed = parse_tailwind("[display:block]");
        let candidate = parsed.tree().candidates().iter().next().unwrap().unwrap();
        let placement =
            CandidatePlacement::of(&candidate, &TailwindDesignSystem::default()).unwrap();
        assert_eq!(placement.signature, Signature::Property(display_idx));
        assert_eq!(placement.count, 1);
    }

    fn functional_parts(input: &str) -> (AnyTwValue, Option<AnyTwModifier>) {
        let parsed = parse_tailwind(input);
        let full = parsed.tree().candidates().iter().next().unwrap().unwrap();
        let full = full.as_tw_full_candidate().unwrap();
        let candidate = full.candidate().unwrap();
        let AnyTwCandidate::TwFunctionalCandidate(functional) = candidate else {
            panic!("expected functional candidate")
        };
        (functional.value().unwrap(), functional.modifier())
    }

    #[test]
    fn resolve_named_branch_returns_first_matching_branch() {
        let (value, modifier) = functional_parts("p-5");
        let branches = &[
            NamedBranch::Typed(NamedValueType::Multiplier, ModifierKind::None, 10, 1),
            NamedBranch::Typed(NamedValueType::Multiplier, ModifierKind::None, 20, 1),
        ];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((10, 1))
        );
    }

    #[test]
    fn resolve_named_branch_classifies_value_internally() {
        let (value, modifier) = functional_parts("p-5");
        let branches = &[NamedBranch::Typed(
            NamedValueType::Multiplier,
            ModifierKind::None,
            10,
            1,
        )];

        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((10, 1))
        );
    }

    #[test]
    fn resolve_arbitrary_branch_skips_typed_when_matcher_returns_false_then_falls_back() {
        let branches = &[
            ArbitraryBranch::Typed(CssDataType::Number, ModifierKind::None, 10, 1),
            ArbitraryBranch::Fallback(ModifierKind::None, 20, 1),
        ];
        let full = parse_tailwind("p-[10px]")
            .tree()
            .candidates()
            .iter()
            .next()
            .unwrap()
            .unwrap();
        let full = full.as_tw_full_candidate().unwrap();
        let candidate = full.candidate().unwrap();
        let AnyTwCandidate::TwFunctionalCandidate(functional) = candidate else {
            panic!("expected functional candidate")
        };
        let AnyTwValue::TwArbitraryValue(arbitrary) = functional.value().unwrap() else {
            panic!("expected arbitrary value")
        };
        assert_eq!(
            resolve_arbitrary_branch(
                branches,
                &arbitrary.value(),
                None,
                &TailwindDesignSystem::default()
            ),
            Some((20, 1))
        );
    }

    #[test]
    fn resolve_arbitrary_branch_skips_named_branches_by_construction() {
        let full = parse_tailwind("p-[10px]")
            .tree()
            .candidates()
            .iter()
            .next()
            .unwrap()
            .unwrap();
        let full = full.as_tw_full_candidate().unwrap();
        let candidate = full.candidate().unwrap();
        let AnyTwCandidate::TwFunctionalCandidate(functional) = candidate else {
            panic!("expected functional candidate")
        };
        let AnyTwValue::TwArbitraryValue(arbitrary) = functional.value().unwrap() else {
            panic!("expected arbitrary value")
        };
        let branches = &[ArbitraryBranch::Fallback(ModifierKind::None, 20, 1)];
        assert_eq!(
            resolve_arbitrary_branch(
                branches,
                &arbitrary.value(),
                None,
                &TailwindDesignSystem::default()
            ),
            Some((20, 1))
        );
    }

    #[test]
    fn resolve_arbitrary_branch_rejects_a_modifier_on_a_branch_that_takes_none() {
        let (value, modifier) = functional_parts("p-[4px]/2");
        let AnyTwValue::TwArbitraryValue(arb) = &value else {
            panic!("expected arbitrary value")
        };
        let branches = &[ArbitraryBranch::Fallback(ModifierKind::None, 20, 1)];
        assert_eq!(
            resolve_arbitrary_branch(
                branches,
                &arb.value(),
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            None
        );
    }

    #[test]
    fn resolve_arbitrary_branch_accepts_a_numeric_modifier_on_an_opacity_branch() {
        let (value, modifier) = functional_parts("bg-[#fff]/50");
        let AnyTwValue::TwArbitraryValue(arb) = &value else {
            panic!("expected arbitrary value")
        };
        let branches = &[ArbitraryBranch::Typed(
            CssDataType::Color,
            ModifierKind::Opacity,
            10,
            1,
        )];
        assert_eq!(
            resolve_arbitrary_branch(
                branches,
                &arb.value(),
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((10, 1))
        );
    }

    #[test]
    fn resolve_named_branch_returns_none_when_kind_does_not_match_value_type() {
        let (value, modifier) = functional_parts("p-abc");
        let branches = &[NamedBranch::Typed(
            NamedValueType::Multiplier,
            ModifierKind::None,
            1,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            None
        );
    }

    #[test]
    fn resolve_named_branch_ratio_matches_ratio_typed_branch() {
        let (value, modifier) = functional_parts("w-1/2");
        let branches = &[NamedBranch::Typed(
            NamedValueType::Ratio,
            ModifierKind::None,
            7,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((7, 1))
        );
    }

    #[test]
    fn resolve_named_branch_percentage_only_matches_percentage_typed_branch() {
        let (value, modifier) = functional_parts("from-25%");
        let branches = &[
            NamedBranch::Typed(NamedValueType::Multiplier, ModifierKind::None, 1, 1),
            NamedBranch::Typed(NamedValueType::Percentage, ModifierKind::None, 2, 1),
        ];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((2, 1))
        );
    }

    #[test]
    fn resolve_named_branch_takes_only_numbers_tailwind_accepts() {
        let spacing = &[NamedBranch::Typed(
            NamedValueType::Multiplier,
            ModifierKind::None,
            10,
            1,
        )];
        let index = &[NamedBranch::Typed(
            NamedValueType::Integer,
            ModifierKind::None,
            20,
            1,
        )];
        for (class, branches, expected) in [
            ("p-0.5", spacing, Some((10, 1))),
            ("p-1.25", spacing, Some((10, 1))),
            ("p-1.3", spacing, None),
            ("p-01", spacing, None),
            ("p-1.50", spacing, None),
            ("z-10", index, Some((20, 1))),
            ("z-1.5", index, None),
        ] {
            let (value, modifier) = functional_parts(class);
            assert_eq!(
                resolve_named_branch(
                    branches,
                    &value,
                    modifier.as_ref(),
                    &TailwindDesignSystem::default()
                ),
                expected,
                "{class}"
            );
        }
    }

    #[test]
    fn resolve_named_branch_accepts_valid_opacity_modifier() {
        let (value, modifier) = functional_parts("bg-red-500/50");
        let branches = &[NamedBranch::Theme(
            ThemeNamespace::Color,
            ModifierKind::Opacity,
            10,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((10, 1))
        );
    }

    #[test]
    fn resolve_named_branch_rejects_a_modifier_on_a_branch_that_takes_none() {
        let (value, modifier) = functional_parts("w-1/foo");
        let branches = &[NamedBranch::Typed(
            NamedValueType::Multiplier,
            ModifierKind::None,
            10,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            None
        );
    }

    #[test]
    fn resolve_named_branch_rejects_a_bare_word_opacity_modifier() {
        let (value, modifier) = functional_parts("bg-red-500/foo");
        let branches = &[NamedBranch::Theme(
            ThemeNamespace::Color,
            ModifierKind::Opacity,
            10,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                branches,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            None
        );
    }

    #[test]
    fn resolve_named_branch_accepts_a_leading_keyword_for_line_height() {
        let (value, modifier) = functional_parts("text-lg/loose");
        let line_height = &[NamedBranch::Theme(
            ThemeNamespace::Text,
            ModifierKind::LineHeight,
            10,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                line_height,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            Some((10, 1))
        );
    }

    #[test]
    fn resolve_named_branch_rejects_a_leading_keyword_on_an_opacity_branch() {
        let (value, modifier) = functional_parts("bg-red-500/loose");
        let opacity = &[NamedBranch::Theme(
            ThemeNamespace::Color,
            ModifierKind::Opacity,
            10,
            1,
        )];
        assert_eq!(
            resolve_named_branch(
                opacity,
                &value,
                modifier.as_ref(),
                &TailwindDesignSystem::default()
            ),
            None
        );
    }

}
