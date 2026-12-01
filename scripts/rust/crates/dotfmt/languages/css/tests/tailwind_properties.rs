//! Property tests for Tailwind CSS formatting: idempotence, no class loss in
//! `@apply`, and no corruption of sensitive strings/params.
//!
//! Run: `cargo test -p dotfmt-css --test tailwind_properties`
//!
//! Pending: depends on the CSS shield/apply fixes. The tests intentionally use
//! only public `dotfmt-css` APIs and a tiny explicit order table.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use dotfmt_css::config::Config;
use dotfmt_css::dialect::Dialect;
use dotfmt_css::format;
use dotfmt_tailwind::{OrderTable, Sorter, split_classes};
use proptest::prelude::*;

const CLASSES: &[&str] = &[
    "m-2",
    "p-4",
    "flex",
    "block",
    "items-center",
    "justify-between",
    "text-sm",
    "font-bold",
    "hover:bg-red-500",
    "md:flex",
    "unknown",
    "custom-card",
    "bg-[url(\"/a b.svg\")]",
    "content-[\";\"]",
    "grid-cols-[repeat(2,minmax(0,1fr))]",
];

fn sorter() -> Sorter {
    let pairs = CLASSES
        .iter()
        .enumerate()
        .map(|(index, class)| ((*class).to_owned(), Some(index as i64)));
    Sorter::new(
        Arc::new(OrderTable::from_pairs(pairs)),
        dotfmt_tailwind::Config::default(),
    )
}

fn config() -> Config {
    let mut config = Config {
        tailwind_sorter: Some(sorter()),
        ..Config::default()
    };
    config.tailwind.mode = dotfmt_tailwind::Mode::On;
    config
}

fn format_tailwind(input: &str) -> Result<String, dotfmt_core::diagnostic::Diagnostic> {
    format(
        Path::new("globals.css"),
        input,
        &config(),
        Dialect::Tailwind,
    )
}

fn apply_prelude(output: &str) -> &str {
    let start = output.find("@apply ").expect("formatted @apply") + "@apply ".len();
    let rest = &output[start..];
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    for (offset, character) in rest.char_indices() {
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
            ';' if depth == 0 => return &rest[..offset],
            _ => {}
        }
    }
    panic!("apply terminator not found in {output:?}");
}

fn assert_same_multiset(before: &[&str], after: &[&str], context: &str) {
    let mut before = before.to_vec();
    let mut after = after.to_vec();
    before.sort_unstable();
    after.sort_unstable();
    assert_eq!(
        after, before,
        "class loss/reordering changed the multiset: {context}"
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn generated_tailwind_documents_are_idempotent(
        rules in prop::collection::vec(
            (
                prop::collection::vec(prop::sample::select(CLASSES), 1..6),
                any::<bool>(),
                any::<bool>(),
            ),
            1..5,
        )
    ) {
        let document = rules
            .into_iter()
            .map(|(classes, important, comment)| {
                let mut list = classes.join(" ");
                if important {
                    list.push_str(" !important");
                }
                if comment {
                    list.push_str(" /* note */");
                }
                format!("a{{@apply {list};}}")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let once = format_tailwind(&document).expect("first pass");
        let twice = format_tailwind(&once).expect("second pass");
        prop_assert_eq!(once, twice, "document {:?}", document);
    }

    #[test]
    fn apply_sorting_never_loses_a_class(
        indexes in prop::collection::vec(0..CLASSES.len(), 0..8)
    ) {
        let mut seen = HashSet::new();
        let classes: Vec<&str> = indexes
            .into_iter()
            .filter_map(|index| {
                let class = CLASSES[index];
                seen.insert(class).then_some(class)
            })
            .collect();
        prop_assume!(!classes.is_empty());
        let input = format!("a{{@apply {};}}", classes.join(" "));
        let output = format_tailwind(&input).expect("apply formatting");
        let after = split_classes(apply_prelude(&output));
        assert_same_multiset(&classes, &after, &input);
    }

    #[test]
    fn sensitive_css_strings_never_lose_characters(
        value in "[A-Za-z0-9 _.,:/?#@!$%&*+=()\\[\\]-]{0,40}"
    ) {
        prop_assume!(!value.contains("*/"));
        for document in [
            format!("a{{content:\"{value}\";}}"),
            format!("@source inline(\"{value}\");"),
            format!("@plugin \"fixture\" {{ option: \"{value}\"; }}"),
            format!("@theme {{ --fixture: \"{value}\"; }}"),
        ] {
            let output = format_tailwind(&document)
                .unwrap_or_else(|error| panic!("format failed: {error}\ndocument: {document:?}"));
            prop_assert!(
                output.contains(&value),
                "value {:?} corrupted in {:?} -> {:?}",
                value,
                document,
                output
            );
            let twice = format_tailwind(&output).expect("second pass");
            prop_assert_eq!(
                twice,
                output,
                "sensitive document not idempotent: {:?}",
                document
            );
        }
    }

    #[test]
    fn arbitrary_values_with_spaces_stay_single_tokens(
        inner in "[A-Za-z0-9 _.,:/?#@!$%&*+=()\\[\\]-]{0,30}"
    ) {
        let class = format!("bg-[url('{inner}')]");
        let document = format!("a{{@apply p-4 m-2 {} flex;}}", class);
        let output = format_tailwind(&document).expect("arbitrary format");
        prop_assert!(
            output.contains("bg-[url(") && output.contains(&inner),
            "arbitrary value corrupted: {:?} -> {:?}",
            document,
            output
        );
    }
}
