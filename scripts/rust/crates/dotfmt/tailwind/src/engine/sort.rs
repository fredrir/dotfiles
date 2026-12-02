use std::cmp::Ordering;

use biome_rowan::{AstNode, AstSeparatedList, NodeCache};
use biome_string_case::Collator;
use biome_tailwind_parser::parse_tailwind_with_options;
use biome_tailwind_syntax::TwRoot;

use super::preset_v3::V3_UTILITIES_LAYER;
use super::sort_variants::{VariantGroups, VariantWeight};
use super::v3_order::{self, V3Placement};
use crate::engine::{CandidatePlacement, Signature, TailwindDesignSystem};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SortedClass {
    pub text: String,
    pub known: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SortOutcome {
    pub classes: Vec<SortedClass>,
    pub had_unknown: bool,
}

impl SortOutcome {
    pub fn join(&self) -> String {
        let text_bytes: usize = self.classes.iter().map(|class| class.text.len()).sum();
        let separators = self.classes.len().saturating_sub(1);
        let mut result = String::with_capacity(text_bytes + separators);
        for class in &self.classes {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(&class.text);
        }
        result
    }

    pub fn into_texts(self) -> Vec<String> {
        self.classes.into_iter().map(|class| class.text).collect()
    }
}

pub fn sort_candidates(root: &TwRoot, design: &TailwindDesignSystem, dedupe: bool) -> SortOutcome {
    let mut classified = Vec::with_capacity(root.candidates().len());
    for candidate in root.candidates().iter().flatten() {
        let text = candidate.syntax().text_trimmed().to_string();
        let placement = CandidatePlacement::of(&candidate, design);
        classified.push((text, placement));
    }
    sort_classified(classified, dedupe)
}

pub(crate) fn sort_tokens(
    list: &str,
    design: &TailwindDesignSystem,
    dedupe: bool,
    prefix: Option<&str>,
) -> SortOutcome {
    let prefix = prefix.map(|prefix| format!("{prefix}:"));
    let classified = crate::sorter::split_classes(list)
        .into_iter()
        .map(|text| {
            let lookup = match &prefix {
                Some(prefix) => text
                    .strip_prefix(prefix)
                    .filter(|stripped| !stripped.is_empty()),
                None => Some(text),
            };
            let placement = lookup.and_then(|lookup| single_placement(lookup, design));
            (text.to_owned(), placement)
        })
        .collect();
    sort_classified(classified, dedupe)
}

fn single_placement(text: &str, design: &TailwindDesignSystem) -> Option<CandidatePlacement> {
    let mut cache = NodeCache::default();
    let parse = parse_tailwind_with_options(text, &mut cache, design.parser_options());
    if parse.has_errors() {
        return None;
    }
    let mut candidates = parse.tree().candidates().iter().flatten();
    let candidate = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    CandidatePlacement::of(&candidate, design)
}

fn sort_classified(
    classified: Vec<(String, Option<CandidatePlacement>)>,
    dedupe: bool,
) -> SortOutcome {
    let pending: Vec<PendingClass> = classified
        .into_iter()
        .map(|(text, placement)| PendingClass {
            text: CandidateText(text),
            placement,
        })
        .collect();

    let variant_groups = VariantGroups::new(
        pending
            .iter()
            .filter_map(|pending| pending.placement.as_ref())
            .flat_map(|placement| placement.variants.as_slice()),
    );
    let keyed: Vec<SortKey> = pending
        .into_iter()
        .map(|pending| pending.into_sort_key(&variant_groups))
        .collect();

    let (mut keyed, ellipses): (Vec<_>, Vec<_>) =
        keyed.into_iter().partition(|key| !key.is_ellipsis());

    let had_unknown = keyed.iter().any(|key| matches!(key, SortKey::Unknown(_)));

    keyed.sort_by(compare);

    if dedupe {
        let mut seen = std::collections::HashSet::new();
        keyed.retain(|key| {
            if key.is_known() {
                seen.insert(key.text().0.clone())
            } else {
                true
            }
        });
    }

    let mut classes = Vec::with_capacity(keyed.len() + ellipses.len());
    for key in keyed {
        classes.push(key.into_sorted());
    }
    for key in ellipses {
        classes.push(SortedClass {
            text: key.text().0.clone(),
            known: true,
        });
    }

    SortOutcome {
        classes,
        had_unknown,
    }
}

fn is_ellipsis_text(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some('…') => chars.next().is_none(),
        Some('.') => {
            chars.next() == Some('.') && chars.next() == Some('.') && chars.next().is_none()
        }
        _ => false,
    }
}

#[derive(Clone, Debug)]
struct PendingClass {
    text: CandidateText,
    placement: Option<CandidatePlacement>,
}

impl PendingClass {
    fn into_sort_key(self, variant_groups: &VariantGroups) -> SortKey {
        let Some(placement) = self.placement else {
            return SortKey::Unknown(self.text);
        };
        let Some(variant_weight) = variant_groups.weight_for(&placement.variants) else {
            return SortKey::Unknown(self.text);
        };
        SortKey::Known {
            variant_weight,
            signature: placement.signature,
            count: placement.count,
            text: self.text,
        }
    }
}

#[derive(Clone, Debug)]
enum SortKey {
    Unknown(CandidateText),
    Known {
        variant_weight: VariantWeight,
        signature: Signature,
        count: u8,
        text: CandidateText,
    },
}

impl SortKey {
    fn text(&self) -> &CandidateText {
        match self {
            Self::Unknown(text) | Self::Known { text, .. } => text,
        }
    }

    fn is_known(&self) -> bool {
        matches!(self, Self::Known { .. })
    }

    fn is_ellipsis(&self) -> bool {
        is_ellipsis_text(&self.text().0)
    }

    fn into_sorted(self) -> SortedClass {
        match self {
            Self::Unknown(text) => SortedClass {
                text: text.0,
                known: false,
            },
            Self::Known { text, .. } => SortedClass {
                text: text.0,
                known: true,
            },
        }
    }
}

pub(crate) fn sort_v3_tokens(
    list: &str,
    design: &TailwindDesignSystem,
    dedupe: bool,
    prefix: Option<&str>,
) -> SortOutcome {
    let classified: Vec<(String, Option<V3Placement>)> = crate::sorter::split_classes(list)
        .into_iter()
        .map(|text| (text.to_owned(), v3_order::place(text, design, prefix)))
        .collect();

    let pending: Vec<V3Key> = classified
        .into_iter()
        .map(|(text, placement)| match placement {
            Some(placement) => V3Key::Known {
                placement,
                text: CandidateText(text),
            },
            None => V3Key::Unknown(CandidateText(text)),
        })
        .collect();

    let (mut keyed, ellipses): (Vec<_>, Vec<_>) =
        pending.into_iter().partition(|key| !key.is_ellipsis());
    let had_unknown = keyed.iter().any(|key| matches!(key, V3Key::Unknown(_)));

    keyed.sort_by(compare_v3);

    if dedupe {
        let mut seen = std::collections::HashSet::new();
        keyed.retain(|key| match key {
            V3Key::Known { text, .. } => seen.insert(text.0.clone()),
            V3Key::Unknown(_) => true,
        });
    }

    let mut classes = Vec::with_capacity(keyed.len() + ellipses.len());
    for key in keyed {
        classes.push(key.into_sorted());
    }
    for key in ellipses {
        classes.push(SortedClass {
            text: key.text().0.clone(),
            known: true,
        });
    }

    SortOutcome {
        classes,
        had_unknown,
    }
}

#[derive(Clone, Debug)]
enum V3Key {
    Unknown(CandidateText),
    Known {
        placement: V3Placement,
        text: CandidateText,
    },
}

impl V3Key {
    fn text(&self) -> &CandidateText {
        match self {
            Self::Unknown(text) | Self::Known { text, .. } => text,
        }
    }

    fn is_ellipsis(&self) -> bool {
        is_ellipsis_text(&self.text().0)
    }

    fn into_sorted(self) -> SortedClass {
        match self {
            Self::Unknown(text) => SortedClass {
                text: text.0,
                known: false,
            },
            Self::Known { text, .. } => SortedClass {
                text: text.0,
                known: true,
            },
        }
    }
}

const V3_VARIANTS_LAYER: u32 = 5;

fn compare_v3(a: &V3Key, b: &V3Key) -> Ordering {
    match (a, b) {
        (V3Key::Unknown(_), V3Key::Unknown(_)) => Ordering::Equal,
        (V3Key::Unknown(_), V3Key::Known { .. }) => Ordering::Less,
        (V3Key::Known { .. }, V3Key::Unknown(_)) => Ordering::Greater,
        (
            V3Key::Known {
                placement: p1,
                text: t1,
            },
            V3Key::Known {
                placement: p2,
                text: t2,
            },
        ) => {
            v3_layer(p1)
                .cmp(&v3_layer(p2))
                .then_with(|| v3_parent_layer(p1).cmp(&v3_parent_layer(p2)))
                .then_with(|| compare_v3_screen(p1, p2))
                .then_with(|| p1.variants.cmp(&p2.variants))
                .then_with(|| p1.rank.cmp(&p2.rank))
                .then_with(|| t1.0.as_bytes().cmp(t2.0.as_bytes()))
        }
    }
}

fn compare_v3_screen(a: &V3Placement, b: &V3Placement) -> Ordering {
    match (a.screen, b.screen) {
        (Some(a), Some(b)) if a.descending == b.descending => {
            if a.descending {
                b.value.cmp(&a.value)
            } else {
                a.value.cmp(&b.value)
            }
        }
        _ => Ordering::Equal,
    }
}

fn v3_layer(placement: &V3Placement) -> u32 {
    if placement.variants.is_empty() {
        v3_parent_layer(placement)
    } else {
        V3_VARIANTS_LAYER
    }
}

fn v3_parent_layer(placement: &V3Placement) -> u32 {
    placement.rank / V3_UTILITIES_LAYER
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CandidateText(String);

impl CandidateText {
    fn compare(&self, other: &Self) -> Ordering {
        TwNameCollator.cmp(self.0.chars(), other.0.chars())
    }
}

struct TwNameCollator;

impl Collator for TwNameCollator {
    type Char = char;

    fn weight(&self, c: &char) -> impl Ord {
        *c
    }

    fn as_digit(&self, c: &char) -> Option<impl Ord> {
        c.is_ascii_digit().then_some(*c)
    }
}

fn compare(a: &SortKey, b: &SortKey) -> Ordering {
    match (a, b) {
        (SortKey::Unknown(_), SortKey::Unknown(_)) => Ordering::Equal,
        (SortKey::Unknown(_), SortKey::Known { .. }) => Ordering::Less,
        (SortKey::Known { .. }, SortKey::Unknown(_)) => Ordering::Greater,
        (
            SortKey::Known {
                variant_weight: v1,
                signature: s1,
                count: c1,
                text: t1,
            },
            SortKey::Known {
                variant_weight: v2,
                signature: s2,
                count: c2,
                text: t2,
            },
        ) => v1
            .cmp(v2)
            .then_with(|| s1.cmp(s2))
            .then_with(|| c2.cmp(c1))
            .then_with(|| t1.compare(t2)),
    }
}
