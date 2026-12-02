use std::sync::Arc;

use dotfmt_tailwind::engine::NativeEngine;
use dotfmt_tailwind::{Config, OrderSource, OrderTable, Sorter, sort_class_list, split_classes};
use proptest::prelude::*;

fn table() -> OrderTable {
    OrderTable::from_pairs([
        ("p-4".to_owned(), Some(1)),
        ("m-4".to_owned(), Some(2)),
        ("flex".to_owned(), Some(3)),
        ("hover:p-4".to_owned(), Some(4)),
        ("custom".to_owned(), None),
    ])
}

proptest! {
    #[test]
    fn tokenizer_never_panics(input in ".*") {
        let _ = split_classes(&input);
    }

    #[test]
    fn project_sorter_never_panics(input in ".*") {
        let _ = sort_class_list(&input, &table(), true);
    }

    #[test]
    fn fallback_sorter_never_panics(input in ".*") {
        let _ = sort_class_list(&input, &OrderTable::empty(), true);
    }

    #[test]
    fn sorters_are_idempotent_for_class_lists(
        classes in prop::collection::vec("[A-Za-z0-9_:./!-]{0,30}", 0..20)
    ) {
        let input = classes.join(" ");
        for table in [table(), OrderTable::empty()] {
            let once = sort_class_list(&input, &table, true);
            let twice = sort_class_list(&once, &table, true);
            prop_assert_eq!(once, twice);
        }
    }
}

#[test]
fn native_merge_decides_conflicting_pairs_independently_of_input_order() {
    let engine = NativeEngine::default_v4();
    let sorter = Sorter::native(
        Arc::new(NativeEngine::default_v4()),
        Config {
            merge: true,
            order: OrderSource::Rust,
            ..Config::default()
        },
    );
    let unmerged = Sorter::native(
        Arc::new(NativeEngine::default_v4()),
        Config {
            order: OrderSource::Rust,
            ..Config::default()
        },
    );
    for (left, right) in [
        ("p-2", "p-4"),
        ("border-2", "border-4"),
        ("block", "hidden"),
        ("space-x-2", "space-x-4"),
        ("text-sm", "text-lg"),
        ("bg-red-500", "bg-blue-500"),
        ("shadow-sm", "shadow-lg"),
    ] {
        let order = |list: String| {
            engine
                .sort_candidates(&list, false)
                .classes
                .into_iter()
                .map(|class| class.text)
                .collect::<Vec<String>>()
        };
        assert_eq!(
            order(format!("{left} {right}")),
            order(format!("{right} {left}")),
            "{left} vs {right}"
        );

        let forward = sorter.sort_list(&format!("{left} {right}"));
        let backward = sorter.sort_list(&format!("{right} {left}"));
        assert_eq!(forward, backward, "{left} vs {right}");
        assert_eq!(
            forward.split(' ').count(),
            1,
            "{left} {right} must merge to one class, got {forward}"
        );
        assert_eq!(
            unmerged
                .sort_list(&format!("{left} {right}"))
                .split(' ')
                .count(),
            2,
            "without merge the pair must survive"
        );
    }
}
