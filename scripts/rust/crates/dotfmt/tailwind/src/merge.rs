//! Tailwind conflict merging: drop a candidate whose declarations a later
//! candidate in the same variant stack overrides completely.
//!
//! Merging needs a design system. A candidate's rank is the position Tailwind
//! generates its rule at, read from the engine's own order
//! ([NativeEngine::sort_candidates]): the generated CSS is independent of the
//! attribute order and always emits a shorthand before its longhands, so the
//! rule that comes later wins and the rank decides the conflict — never the
//! input order. The properties a candidate sets come from
//! [CandidateProperties]. The table backend (`tailwind/src/order.rs`) is the
//! CSS `@apply` fallback and the test harness: it has no design system, so
//! `tailwind_merge` cannot run there. The table backend deliberately does not
//! merge and keeps its plain `dedupe` only.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use biome_rowan::{AstSeparatedList, NodeCache};
use biome_tailwind_parser::parse_tailwind_with_options;

use crate::engine::{
    CandidatePlacement, CandidateProperties, NativeEngine, PrefixStyle, TailwindDesignSystem,
};

/// The candidate group a class belongs to: only rules under the same variant
/// stack and with the same `!important` flag override each other.
type Group<'a> = (&'a str, bool);

pub(crate) fn merge_tokens<'a>(
    classes: &[&'a str],
    engine: &NativeEngine,
    dedupe: bool,
) -> Vec<&'a str> {
    if classes.len() < 2 {
        return classes.to_vec();
    }
    let info: Vec<ClassInfo<'_>> = classes
        .iter()
        .map(|class| ClassInfo::of(class, engine))
        .collect();
    let mut keep = vec![true; classes.len()];

    if dedupe {
        // A duplicate of a known candidate is redundant whatever it sets. An
        // unknown one keeps its duplicates, as the sorter does.
        let mut seen = HashSet::new();
        for (index, class) in info.iter().enumerate() {
            if class.known && !seen.insert(class.text) {
                keep[index] = false;
            }
        }
    }

    let mut groups: HashMap<Group<'_>, Vec<usize>> = HashMap::new();
    for (index, class) in info.iter().enumerate() {
        groups
            .entry((class.variant, class.important))
            .or_default()
            .push(index);
    }
    for members in groups.values() {
        merge_group(classes, &info, &mut keep, members, engine);
    }

    classes
        .iter()
        .enumerate()
        .filter_map(|(index, class)| keep[index].then_some(*class))
        .collect()
}

/// Drops every candidate of one group that a higher-ranked candidate of the
/// same group covers completely.
///
/// The members are scanned in descending rank, so every candidate already kept
/// outranks the one being decided — Tailwind generates its rule later, and
/// overrides it wherever it sets the same property. Only survivors justify a
/// drop, which makes the scan idempotent: a dropped candidate never causes
/// another drop that the candidate dropping it doesn't cause itself.
fn merge_group(
    classes: &[&str],
    info: &[ClassInfo<'_>],
    keep: &mut [bool],
    members: &[usize],
    engine: &NativeEngine,
) {
    if members.len() < 2 {
        return;
    }
    // Rank the group with one engine sort. Ranks are only compared inside the
    // group, so the group's own order is enough: every member carries the same
    // variant stack and therefore the same variant weight, which leaves the
    // utility signature and the candidate text — exactly Tailwind's order
    // between rules of one variant context.
    let joined = members
        .iter()
        .map(|&index| classes[index])
        .collect::<Vec<_>>()
        .join(" ");
    let outcome = engine.sort_candidates(&joined, false);
    if outcome.classes.len() != members.len() {
        // The list didn't parse back into one candidate per member; leave the
        // group alone rather than guess a rank.
        return;
    }
    let ranks: Vec<Option<usize>> = members
        .iter()
        .map(|&index| {
            outcome
                .classes
                .iter()
                .position(|class| class.text == classes[index])
        })
        .collect();
    if ranks.iter().any(Option::is_none) {
        return;
    }
    // Descending rank. Equal ranks mean equal texts (the candidate text is the
    // engine's last tie-break), so duplicates stay in input order and neither
    // drops the other.
    let mut order: Vec<usize> = (0..members.len())
        .filter(|&slot| keep[members[slot]])
        .collect();
    order.sort_by(|&left, &right| ranks[right].cmp(&ranks[left]));

    let mut winners: Vec<usize> = Vec::new();
    for slot in order {
        let index = members[slot];
        let covered = winners.iter().any(|&winner| {
            ranks[winner] > ranks[slot]
                && match (&info[members[winner]].properties, &info[index].properties) {
                    (Some(winner), Some(loser)) => winner.covers(loser),
                    _ => false,
                }
        });
        if covered {
            keep[index] = false;
        } else {
            winners.push(slot);
        }
    }
}

/// What merge needs to know about one candidate.
struct ClassInfo<'a> {
    text: &'a str,
    /// The variant stack text, empty for a plain utility.
    variant: &'a str,
    important: bool,
    /// Whether the engine resolves the candidate at all.
    known: bool,
    /// `None` when its properties can't be told, see
    /// [CandidateProperties::of]. Such a candidate ignores every conflict.
    properties: Option<CandidateProperties>,
}

impl<'a> ClassInfo<'a> {
    fn of(text: &'a str, engine: &NativeEngine) -> Self {
        let (leading_important, rest) = strip_importance(text);
        let (variant, utility) = split_variant(rest);
        let (utility_important, _) = strip_importance(utility);
        let (known, properties) = resolve(text, engine);
        Self {
            text,
            variant,
            important: leading_important || utility_important,
            known,
            properties,
        }
    }
}

/// Where Tailwind places the candidate and what it sets, or `(false, None)`
/// when it generates nothing for it.
///
/// A prefixed design system ranks a token after stripping the prefix, which is
/// also all this reads the properties from: a token the engine doesn't
/// recognize must not look known here. How the prefix joins the utility name is
/// the design system's business: v4 separates it from the variants (`tw:p-4`),
/// while v3 concatenates it with the utility name, after the variants and after
/// a negative sign (`hover:tw-p-4`, `-tw-mt-2`).
fn resolve(class: &str, engine: &NativeEngine) -> (bool, Option<CandidateProperties>) {
    let design = engine.design();
    let Some(lookup) = unprefixed(class, design) else {
        return (false, None);
    };
    let mut cache = NodeCache::default();
    let parse = parse_tailwind_with_options(&lookup, &mut cache, design.parser_options());
    if parse.has_errors() {
        return (false, None);
    }
    let mut candidates = parse.tree().candidates().iter().flatten();
    let Some(candidate) = candidates.next() else {
        return (false, None);
    };
    if candidates.next().is_some() {
        return (false, None);
    }
    (
        CandidatePlacement::of(&candidate, design).is_some(),
        CandidateProperties::of(&candidate, design),
    )
}

/// The candidate text with the design system's class prefix removed.
///
/// `None` when the token does not carry the prefix at all: it is unknown in
/// that project, so the merger must not claim it or read properties from it.
fn unprefixed<'a>(class: &'a str, design: &TailwindDesignSystem) -> Option<Cow<'a, str>> {
    let Some((style, prefix)) = design.prefix_style() else {
        return Some(Cow::Borrowed(class));
    };
    match style {
        PrefixStyle::Separator => class
            .strip_prefix(prefix)?
            .strip_prefix(':')
            .filter(|rest| !rest.is_empty())
            .map(Cow::Borrowed),
        PrefixStyle::Concatenated => {
            // The v3 prefix is stored the way discovery yields it, without its
            // trailing separator (`tw`), while classes spell `tw-p-4`. The
            // separator is re-derived from the prefix style, so both shapes
            // strip correctly.
            let prefix = design.concatenated_prefix()?;
            // v3 applies the prefix to the utility name, so the variant stack,
            // the `!` marker and a negative sign stay in front of it.
            let (_, utility) = split_variant(class);
            let head = &class[..class.len() - utility.len()];
            let (bang, utility) = match utility.strip_prefix('!') {
                Some(rest) => ("!", rest),
                None => ("", utility),
            };
            let (sign, utility) = match utility.strip_prefix('-') {
                Some(rest) => ("-", rest),
                None => ("", utility),
            };
            let rest = utility
                .strip_prefix(prefix.as_ref())
                .filter(|rest| !rest.is_empty())?;
            Some(Cow::Owned(format!("{head}{bang}{sign}{rest}")))
        }
    }
}

fn strip_importance(class: &str) -> (bool, &str) {
    let mut important = false;
    let mut class = class;
    if let Some(rest) = class.strip_prefix('!') {
        important = true;
        class = rest;
    }
    if let Some(rest) = class.strip_suffix('!') {
        important = true;
        class = rest;
    }
    (important, class)
}

/// The variant stack and the utility of `class`, split at the last colon
/// outside brackets, parentheses and quotes.
fn split_variant(class: &str) -> (&str, &str) {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let mut last_colon = None;
    for (offset, character) in class.char_indices() {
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
            ':' if depth == 0 => last_colon = Some(offset),
            _ => {}
        }
    }
    match last_colon {
        Some(offset) => (&class[..offset], &class[offset + 1..]),
        None => ("", class),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn merge<'a>(classes: &[&'a str], dedupe: bool) -> Vec<&'a str> {
        let engine = NativeEngine::default_v4();
        merge_tokens(classes, &engine, dedupe)
    }

    fn merged(input: &str) -> String {
        let tokens = crate::sorter::split_classes(input);
        merge(&tokens, true).join(" ")
    }

    /// The acceptance table for the property-set + engine-rank model.
    #[test]
    fn merges_conflicting_candidates_by_engine_rank() {
        let cases = [
            // A later rule with the same properties wins.
            ("p-2 p-4", "p-4"),
            ("border-2 border-4", "border-4"),
            ("block hidden", "hidden"),
            ("p-4 p-4", "p-4"),
            // Within a family the engine orders by text, and Tailwind emits
            // that order, so the later rule is the text-later candidate.
            ("text-sm text-lg", "text-sm"),
            ("bg-red-500 bg-blue-500", "bg-red-500"),
            ("shadow-sm shadow-lg", "shadow-sm"),
            ("space-x-2 space-x-4", "space-x-4"),
            // A shorthand sorts before its longhands, so it never covers one.
            ("p-4 px-6", "p-4 px-6"),
            ("px-6 p-4", "px-6 p-4"),
            ("p-2 p-4 px-6", "p-4 px-6"),
            ("py-2 p-4", "py-2 p-4"),
            ("m-2 mx-4", "m-2 mx-4"),
            ("size-4 h-4", "size-4 h-4"),
            // Different properties despite a shared prefix.
            ("rotate-45 rotate-x-45", "rotate-45 rotate-x-45"),
            ("inset-2 inset-s-4", "inset-2 inset-s-4"),
            ("translate-y-4 translate-z-4", "translate-y-4 translate-z-4"),
            // Unknown properties (None) never conflict.
            ("bg-[10px] bg-blue-500", "bg-[10px] bg-blue-500"),
            ("text-lg leading-6", "text-lg leading-6"),
            // Different groups.
            ("p-4! p-2", "p-4! p-2"),
            ("hover:p-2 p-4", "hover:p-2 p-4"),
            ("hover:p-2 hover:p-4", "hover:p-4"),
            // Unknown candidates are kept and justify nothing.
            ("custom p-2 p-4", "custom p-4"),
        ];
        for (input, expected) in cases {
            assert_eq!(merged(input), expected, "input: {input}");
        }
    }

    /// The merge decision must not depend on the attribute order: the engine
    /// ranks the same way for either input order.
    #[test]
    fn merge_is_order_independent() {
        let cases = [
            ("p-4 px-6", "px-6 p-4"),
            ("p-2 p-4 px-6", "px-6 p-4 p-2"),
            ("text-sm text-lg", "text-lg text-sm"),
            ("bg-red-500 bg-blue-500", "bg-blue-500 bg-red-500"),
            ("shadow-sm shadow-lg", "shadow-lg shadow-sm"),
            ("size-4 h-4", "h-4 size-4"),
            ("text-lg leading-6", "leading-6 text-lg"),
            ("inset-2 inset-s-4", "inset-s-4 inset-2"),
        ];
        for (left, right) in cases {
            let (left_merged, right_merged) = (merged(left), merged(right));
            let mut one: Vec<&str> = left_merged.split(' ').collect();
            let mut two: Vec<&str> = right_merged.split(' ').collect();
            one.sort_unstable();
            two.sort_unstable();
            assert_eq!(one, two, "input: {left} vs {right}");
        }
    }

    #[test]
    fn merge_is_idempotent() {
        let cases = [
            "p-2 p-4",
            "p-2 p-4 px-6",
            "text-sm text-lg bg-red-500 bg-blue-500",
            "custom p-2 p-4 hover:p-2 hover:p-4",
            "p-4 p-4 p-4",
            "bg-[10px] bg-blue-500 text-lg leading-6",
        ];
        for input in cases {
            let once = merged(input);
            let twice = merged(&once);
            assert_eq!(once, twice, "input: {input}");
        }
    }

    #[test]
    fn dedupe_is_opt_in() {
        assert_eq!(merge(&["p-4", "p-4"], false), vec!["p-4", "p-4"]);
        assert_eq!(merge(&["p-4", "p-4"], true), vec!["p-4"]);
        assert_eq!(
            merge(&["custom", "custom"], false),
            vec!["custom", "custom"]
        );
        assert_eq!(merge(&["custom", "custom"], true), vec!["custom", "custom"]);
    }

    #[test]
    fn a_negative_utility_is_a_different_rule_of_the_same_property() {
        assert_eq!(merged("-mt-2 mt-2"), "mt-2");
        assert_eq!(merged("mt-2 -mt-2"), "mt-2");
    }

    #[test]
    fn an_empty_property_list_is_not_a_shared_property() {
        // The logical sizes have no `PROPERTY_INDEX` entry, so both index
        // lists are empty even though the two utilities set different
        // properties. Their placements differ, so neither covers the other.
        assert_eq!(merged("inline-4 block-4"), "inline-4 block-4");
        // Utilities of one placement do cover each other.
        assert_eq!(merged("select-none select-text"), "select-text");
        assert_eq!(merged("ease-linear ease-in"), "ease-linear");
    }

    #[test]
    fn arbitrary_properties_cover_each_other_by_name() {
        assert_eq!(merged("[--gap:1rem] [--gap:2rem]"), "[--gap:2rem]");
        assert_eq!(merged("[gap:1rem] [--gap:2rem]"), "[gap:1rem] [--gap:2rem]");
    }

    #[test]
    fn variants_are_compared_by_their_text() {
        assert_eq!(
            merged("[&:hover]:p-4 [&:hover]:p-2"),
            "[&:hover]:p-4",
            "an arbitrary variant with the same text is one group, and the\n             later rule in Tailwind's order wins"
        );
        assert_eq!(
            merged("hover:focus:p-2 focus:hover:p-4"),
            "hover:focus:p-2 focus:hover:p-4",
            "a different variant stack is a different group"
        );
        assert_eq!(
            merged("hover:!p-4 hover:!p-2"),
            "hover:!p-4",
            "utility-level importance is part of the group"
        );
        assert_eq!(merged("hover:!p-4 hover:p-2"), "hover:!p-4 hover:p-2");
    }

    fn prefixed_engine(prefix: &str, version: Option<u32>) -> NativeEngine {
        NativeEngine::from_theme(
            &crate::project::ThemeModel {
                version,
                prefix: Some(prefix.to_owned()),
                ..crate::project::ThemeModel::default()
            },
            crate::engine::EngineOptions::default(),
        )
        .expect("prefixed theme")
    }

    fn merged_with(engine: &NativeEngine, input: &str) -> String {
        let tokens = crate::sorter::split_classes(input);
        merge_tokens(&tokens, engine, true).join(" ")
    }

    /// A bare `@import "tailwindcss" prefix(tw)` v4 project spells its classes
    /// `tw:p-4`, with the prefix as a separator segment.
    #[test]
    fn merges_a_v4_separator_prefix() {
        let model = crate::project::parse::parse("@import \"tailwindcss\" prefix(tw);\n", Some(4));
        let engine = NativeEngine::from_theme(&model, crate::engine::EngineOptions::default())
            .expect("v4 prefixed theme");
        assert_eq!(
            engine.design().prefix_style(),
            Some((PrefixStyle::Separator, "tw"))
        );
        for (input, expected) in [
            ("tw:p-2 tw:p-4", "tw:p-4"),
            ("tw:p-4 tw:p-2", "tw:p-4"),
            ("tw:hover:p-2 tw:hover:p-4", "tw:hover:p-4"),
            ("tw:block tw:hidden", "tw:hidden"),
            // An unprefixed token is unknown in that project, so it neither
            // conflicts nor justifies dropping anything.
            ("p-2 p-4 tw:p-2", "p-2 p-4 tw:p-2"),
        ] {
            assert_eq!(merged_with(&engine, input), expected, "{input}");
        }
    }

    /// A v3 project prefix is concatenated with the utility name (`tw-` +
    /// `p-4`), not separated from the variants by `:`. Reading it as a v4
    /// prefix made every candidate look unknown, so merging silently did
    /// nothing at all in a v3 prefix project.
    ///
    /// Discovery yields the configured prefix without its separator (`tw`), so
    /// that is the primary shape; merge re-derives the `-` from the prefix
    /// style. The raw `tw-` shape stays accepted for hand-built themes.
    #[test]
    fn merges_a_v3_concatenated_prefix() {
        let discovered = prefixed_engine("tw", Some(3));
        assert_eq!(
            discovered.design().prefix_style(),
            Some((PrefixStyle::Concatenated, "tw"))
        );
        let with_separator = prefixed_engine("tw-", Some(3));
        for engine in [&discovered, &with_separator] {
            for (input, expected) in [
                ("tw-p-2 tw-p-4", "tw-p-4"),
                ("tw-p-4 tw-p-2", "tw-p-4"),
                ("hover:tw-p-2 hover:tw-p-4", "hover:tw-p-4"),
                ("-tw-mt-2 tw-mt-2", "tw-mt-2"),
                ("tw-block tw-hidden", "tw-hidden"),
                // An unprefixed token is unknown in that project, so it neither
                // conflicts nor justifies dropping anything.
                ("p-2 p-4 tw-p-2", "p-2 p-4 tw-p-2"),
            ] {
                assert_eq!(merged_with(engine, input), expected, "{input}");
            }
        }
    }

    proptest! {
        /// Merging only removes candidates, never adds or reorders them.
        #[test]
        fn merge_keeps_a_subsequence(
            classes in prop::collection::vec("[A-Za-z0-9_:./!\\[\\]-]{0,24}", 0..12)
        ) {
            let refs: Vec<&str> = classes.iter().map(String::as_str).collect();
            let merged = merge(&refs, true);
            prop_assert!(merged.len() <= refs.len());
            let mut rest = refs.iter();
            for class in &merged {
                prop_assert!(rest.any(|candidate| candidate == class));
            }
        }

        /// Merging the merged list changes nothing.
        #[test]
        fn merge_is_idempotent_for_any_list(
            classes in prop::collection::vec("[A-Za-z0-9_:./!\\[\\]-]{0,24}", 0..12)
        ) {
            let refs: Vec<&str> = classes.iter().map(String::as_str).collect();
            let once = merge(&refs, true);
            let twice = merge(&once, true);
            prop_assert_eq!(once, twice);
        }

        /// Two lists that are permutations of each other merge to the same set.
        #[test]
        fn merge_is_order_independent_for_any_list(
            classes in prop::collection::vec("[A-Za-z0-9_:./!\\[\\]-]{0,24}", 0..10)
        ) {
            let refs: Vec<&str> = classes.iter().map(String::as_str).collect();
            let mut reversed = refs.clone();
            reversed.reverse();
            let mut one = merge(&refs, false);
            let mut two = merge(&reversed, false);
            one.sort_unstable();
            two.sort_unstable();
            prop_assert_eq!(one, two);
        }
    }
}
