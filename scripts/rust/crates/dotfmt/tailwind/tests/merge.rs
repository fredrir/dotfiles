//! `tailwind_merge` through the public sorter: a candidate is dropped when a
//! later rule in Tailwind's generated CSS sets every property it sets, within
//! the same variant stack and the same `!important` flag.
//!
//! Merging needs a design system, so only the native backend can do it. The
//! expectations follow Tailwind's generated CSS order, which is independent of
//! the order the classes appear in: within one property set the rule that
//! Tailwind emits last is the one that wins, and that is not always the class
//! written last.

use std::sync::Arc;

use dotfmt_tailwind::Config;
use dotfmt_tailwind::OrderSource;
use dotfmt_tailwind::Sorter;
use dotfmt_tailwind::engine::NativeEngine;

fn sorter(merge: bool, dedupe: bool) -> Sorter {
    Sorter::native(
        Arc::new(NativeEngine::default_v4()),
        Config {
            merge,
            dedupe,
            order: OrderSource::Rust,
            ..Config::default()
        },
    )
}

/// Merge, sort and dedupe a class list the way `tailwind_merge` does.
fn merged(list: &str) -> String {
    sorter(true, true).sort_list(list)
}

#[test]
fn merge_is_off_by_default() {
    assert_eq!(sorter(false, true).sort_list("p-2 p-4"), "p-2 p-4");
    assert_eq!(merged("p-2 p-4"), "p-4");
}

#[test]
fn later_rule_with_the_same_properties_wins() {
    assert_eq!(merged("p-2 p-4"), "p-4");
    assert_eq!(merged("border-2 border-4"), "border-4");
    assert_eq!(merged("block hidden"), "hidden");
    assert_eq!(merged("space-x-2 space-x-4"), "space-x-4");
    assert_eq!(merged("p-4 p-4"), "p-4");
}

#[test]
fn the_later_rule_in_tailwind_order_wins_over_the_last_class_written() {
    // Tailwind emits `.text-lg` before `.text-sm`, `.bg-blue-500` before
    // `.bg-red-500` and `.shadow-lg` before `.shadow-sm`, so the second class
    // of each pair is overridden by the first and dropping it changes nothing.
    assert_eq!(merged("text-sm text-lg"), "text-sm");
    assert_eq!(merged("bg-red-500 bg-blue-500"), "bg-red-500");
    assert_eq!(merged("shadow-sm shadow-lg"), "shadow-sm");
}

#[test]
fn a_shorthand_never_covers_a_longhand() {
    // Tailwind generates a shorthand before its longhands, so the longhand
    // wins the axes it sets and the shorthand still sets the others. The
    // sorter keeps both; `px-6 p-4` only comes back in Tailwind's order.
    assert_eq!(merged("p-4 px-6"), "p-4 px-6");
    assert_eq!(merged("px-6 p-4"), "p-4 px-6");
    assert_eq!(merged("p-2 p-4 px-6"), "p-4 px-6");
    assert_eq!(merged("py-2 p-4"), "p-4 py-2");
    assert_eq!(merged("m-2 mx-4"), "m-2 mx-4");
    assert_eq!(merged("size-4 h-4"), "size-4 h-4");
}

#[test]
fn a_shared_prefix_is_not_a_shared_property() {
    assert_eq!(merged("rotate-45 rotate-x-45"), "rotate-45 rotate-x-45");
    assert_eq!(merged("inset-2 inset-s-4"), "inset-2 inset-s-4");
    assert_eq!(
        merged("translate-y-4 translate-z-4"),
        "translate-y-4 translate-z-4"
    );
}

#[test]
fn unknown_properties_never_conflict() {
    // Merging keeps both; the sorter then puts them in Tailwind's own order.
    assert_eq!(merged("bg-[10px] bg-blue-500"), "bg-blue-500 bg-[10px]");
    assert_eq!(merged("bg-blue-500 bg-[10px]"), "bg-blue-500 bg-[10px]");
    assert_eq!(merged("text-lg leading-6"), "text-lg leading-6");
    assert_eq!(merged("custom p-2 p-4"), "custom p-4");
}

#[test]
fn variant_stack_and_importance_are_part_of_the_group() {
    assert_eq!(merged("hover:p-2 hover:p-4"), "hover:p-4");
    assert_eq!(merged("hover:p-2 p-4"), "p-4 hover:p-2");
    assert_eq!(merged("p-4! p-2"), "p-2 p-4!");
}

#[test]
fn merge_is_order_independent() {
    for (left, right) in [
        ("p-4 px-6", "px-6 p-4"),
        ("p-2 p-4 px-6", "px-6 p-4 p-2"),
        ("text-sm text-lg", "text-lg text-sm"),
        ("bg-red-500 bg-blue-500", "bg-blue-500 bg-red-500"),
        ("size-4 h-4", "h-4 size-4"),
        ("text-lg leading-6", "leading-6 text-lg"),
        ("inset-2 inset-s-4", "inset-s-4 inset-2"),
    ] {
        assert_eq!(merged(left), merged(right), "{left} vs {right}");
    }
}

#[test]
fn merge_and_sort_are_idempotent() {
    for input in [
        "p-2 p-4",
        "p-2 p-4 px-6",
        "custom p-2 p-4 hover:p-2 hover:p-4",
        "text-sm text-lg bg-red-500 bg-blue-500",
        "bg-[10px] bg-blue-500 text-lg leading-6",
    ] {
        let once = merged(input);
        assert_eq!(merged(&once), once, "{input}");
    }
}

#[test]
fn merging_without_dedupe_keeps_exact_duplicates() {
    assert_eq!(sorter(true, false).sort_list("p-4 p-4"), "p-4 p-4");
    assert_eq!(sorter(true, true).sort_list("p-4 p-4"), "p-4");
    assert_eq!(sorter(true, false).sort_list("p-4 p-2 p-4"), "p-4 p-4");
}
