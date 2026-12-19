#![forbid(unsafe_code)]

use std::ops::Range;

use dot_code_core::block::{self, Bracket, Pairs};

fn spans(ranges: Vec<Range<usize>>) -> Vec<(usize, usize)> {
    ranges
        .into_iter()
        .map(|range| (range.start, range.end))
        .collect()
}

fn brackets(source: &str, opaque: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let opaque: Vec<Range<usize>> = opaque.iter().map(|(start, end)| *start..*end).collect();
    spans(block::brackets(source, &opaque))
}

fn enclosing(regions: &[Range<usize>], selection: Range<usize>) -> Vec<(usize, usize)> {
    spans(block::enclosing(regions, &selection))
}

#[test]
fn brackets_pair_up_by_shape_and_nesting() {
    assert_eq!(brackets("a(b[c]{d})", &[]), [(3, 6), (6, 9), (1, 10)]);
}

#[test]
fn brackets_inside_opaque_ranges_are_ignored() {
    let source = "f(\")\", x) // )";
    assert_eq!(brackets(source, &[(10, 14), (3, 4)]), [(1, 9)]);
}

#[test]
fn unbalanced_brackets_keep_the_pairs_that_do_match() {
    assert_eq!(brackets("f( { ) }", &[]), [(1, 6)]);
    assert_eq!(brackets(") [a] (", &[]), [(2, 5)]);
}

#[test]
fn pairs_close_the_nearest_open_bracket_of_the_same_shape() {
    let mut pairs = Pairs::default();
    pairs.open(Bracket::Curly, 0);
    pairs.open(Bracket::Round, 2);
    pairs.close(Bracket::Square, 4);
    pairs.close(Bracket::Curly, 6);
    pairs.close(Bracket::Round, 8);
    assert_eq!(spans(pairs.regions()), [(0, 6)]);
}

#[test]
fn a_cursor_is_enclosed_from_past_the_opener_to_right_after_the_closer() {
    let regions = [0..10, 2..6];
    assert_eq!(enclosing(&regions, 4..4), [(2, 6), (0, 10)]);
    assert_eq!(enclosing(&regions, 2..2), [(0, 10)]);
    assert_eq!(enclosing(&regions, 6..6), [(2, 6), (0, 10)]);
    assert_eq!(enclosing(&regions, 7..7), [(0, 10)]);
    assert!(enclosing(&regions, 0..0).is_empty());
    assert_eq!(enclosing(&regions, 10..10), [(0, 10)]);
    assert!(enclosing(&regions, 11..11).is_empty());
}

#[test]
fn a_selection_is_enclosed_by_the_regions_that_cover_it() {
    let regions = [0..10, 2..6];
    assert_eq!(enclosing(&regions, 3..5), [(2, 6), (0, 10)]);
    assert_eq!(enclosing(&regions, 2..6), [(2, 6), (0, 10)]);
    assert_eq!(enclosing(&regions, 2..7), [(0, 10)]);
    assert!(enclosing(&regions, 0..11).is_empty());
}
