#![forbid(unsafe_code)]

use dotfile_lang::{edit, parse};

fn appended(source: &str) -> String {
    let nodes = parse(source).strict().unwrap();
    edit::append(source, nodes.last().unwrap().block().unwrap(), "new = 1")
}

fn removed(source: &str, name: &str) -> String {
    let nodes = parse(source).strict().unwrap();
    let node = nodes
        .iter()
        .flat_map(|node| &node.block().unwrap().nodes)
        .find(|node| node.name.text == name)
        .unwrap();
    let mut text = source.to_owned();
    text.replace_range(edit::removal(source, &node.span), "");
    text
}

#[test]
fn an_entry_lands_before_the_brace_that_really_closes_the_block() {
    for (source, expected) in [
        ("a {\n  b = 1\n}\n", "a {\n  b = 1\n  new = 1\n}\n"),
        ("a {}\n", "a {\n  new = 1\n}\n"),
        ("a { b = 1 }", "a { b = 1\n  new = 1\n}"),
        (
            "a {\n    b {\n    }\n#-\n}\n-#\n}",
            "a {\n    b {\n    }\n#-\n}\n-#\n    new = 1\n}",
        ),
        ("a {\n  # note }\n}", "a {\n  # note }\n  new = 1\n}"),
    ] {
        assert_eq!(appended(source), expected, "{source:?}");
    }
}

#[test]
fn a_removed_entry_takes_its_line_unless_something_else_shares_it() {
    for (source, expected) in [
        ("a {\n  b = 1\n  c = 2\n}", "a {\n  c = 2\n}"),
        ("a {\n  b = 1 # why\n  c = 2\n}", "a {\n  c = 2\n}"),
        ("a {\n  b = 1 #- why -#\n}", "a {\n}"),
        (
            "a {\n  b = 1 #- why\n  so -#\n}",
            "a {\n   #- why\n  so -#\n}",
        ),
        ("a { b = 1 }", "a {  }"),
        ("a {\n  b {\n    c\n  }\n}", "a {\n}"),
    ] {
        assert_eq!(removed(source, "b"), expected, "{source:?}");
    }
}
