#![forbid(unsafe_code)]

use dotfile_lang::{Document, ErrorKind, Kind, Node, item, key, parse, value};

fn outline(nodes: &[Node]) -> String {
    nodes
        .iter()
        .map(|node| match &node.kind {
            Kind::Item => node.name.text.clone(),
            Kind::Setting { value, .. } => format!("{}={}", node.name.text, value.text),
            Kind::Block(block) => format!("{}{{{}}}", node.name.text, outline(&block.nodes)),
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn read(source: &str) -> String {
    match parse(source).strict() {
        Ok(nodes) => outline(&nodes),
        Err(error) => error.to_string(),
    }
}

fn comments<'a>(source: &'a str, document: &Document) -> Vec<&'a str> {
    document
        .comments
        .iter()
        .map(|comment| &source[comment.span.clone()])
        .collect()
}

#[test]
fn a_hash_starts_a_comment_only_at_the_start_of_a_word() {
    let source = "# top\n{ # open\n  a = 1 # value\n  item # item\n  b { # nested\n  } # close\n  Mode#1 = part#2\n  c =#3\n  d = x\\ #4\n  e = \\#5\n  f = # empty\n}# tail";
    let document = parse(source);
    assert_eq!(
        comments(source, &document),
        [
            "# top", "# open", "# value", "# item", "# nested", "# close", "# empty", "# tail"
        ]
    );
    assert_eq!(
        outline(&document.strict().unwrap()),
        "{a=1|item|b{}|Mode#1=part#2|c=#3|d=x\\ #4|e=\\#5|f=}"
    );
}

#[test]
fn block_comments_span_lines_and_hide_everything_inside() {
    let source = "#- about\n  a { # not = read\n}\n-#\nhost {\n  a = 1 #- why -#\n  #- one -# b = 2\n  #-\n  c = 3\n  -#\n  d\n}";
    let document = parse(source);
    assert_eq!(
        comments(source, &document),
        [
            "#- about\n  a { # not = read\n}\n-#",
            "#- why -#",
            "#- one -#",
            "#-\n  c = 3\n  -#",
        ]
    );
    let nodes = document.strict().unwrap();
    assert_eq!(outline(&nodes), "host{a=1|b=2|d}");
    assert_eq!(nodes[0].line, 5);
    assert_eq!(nodes[0].block().unwrap().nodes[2].line, 11);
    for source in ["#- open", "{\n  a = 1 #- open\n}", "#-#"] {
        let error = parse(source).strict().unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnterminatedComment, "{source}");
    }
    assert_eq!(read("{\n  a = b-# #c\n  d = x#-y\n}"), "{a=b-#|d=x#-y}");
}

#[test]
fn blocks_nest_to_any_depth_and_only_the_outermost_may_be_unnamed() {
    assert_eq!(
        read("{\n  a = 1\n}\n\nhost {\n  b {\n    c {\n      d {}\n      e\n    }\n  }\n}\n{}"),
        "{a=1}|host{b{c{d{}|e}}}|{}"
    );
    assert_eq!(
        read("{ a = 1 } host { b { c } d = 2 }"),
        "{a=1}|host{b{c}|d=2}"
    );
    assert_eq!(read("a {\n  {\n  }\n}"), "line 2: block name missing");
}

#[test]
fn every_value_belongs_inside_a_block() {
    assert_eq!(read("a = 1"), "line 1: entry outside a block");
    assert_eq!(read("{}\nitem"), "line 2: entry outside a block");
}

#[test]
fn broken_structure_names_the_line_that_needs_the_fix() {
    for (source, expected) in [
        ("}", "line 1: unexpected }"),
        ("a {\n}\n}", "line 3: unexpected }"),
        ("a {\n  b = 1\n", "line 1: missing } for a"),
        ("\n{\n", "line 2: missing } for the unnamed block"),
        ("a {\n  b {", "line 2: missing } for b"),
        ("a {\n  = 1\n}", "line 2: expected a key before ="),
        (
            "a {\n  b = {\n    c\n  }\n}",
            "line 2: a block takes no =, write b {",
        ),
    ] {
        assert_eq!(read(source), expected, "{source:?}");
    }
}

#[test]
fn an_attached_brace_is_text_unless_it_ends_the_line() {
    assert_eq!(
        read(
            "{\n  lib{foo,bar}\n  ${HOME}/bin\n  lib{}\n  lib{ foo,bar}\n  a = ${HOME}/{b,c}\n  d = {}\n  /x{1,3}/\n  \\}\n  child{\n  }\n}"
        ),
        "{lib{foo,bar}|${HOME}/bin|lib{}|lib{ foo,bar}|a=${HOME}/{b,c}|d={}|/x{1,3}/|\\}|child{}}"
    );
}

#[test]
fn any_quote_wraps_text_the_grammar_would_otherwise_read() {
    assert_eq!(
        read(
            "{\n  a = \"x # y\"\n  b = 'say \"hi\"'\n  c = `it's`\n  \"d = e\" = 1\n  '#f'\n  g = \"\"\n  h = \"q\\\"\\\\\\w\"\n  i = it's \"fine\"\n}"
        ),
        "{a=x # y|b=say \"hi\"|c=it's|d = e=1|#f|g=|h=q\"\\\\w|i=it's \"fine\"}"
    );
    for (source, expected) in [
        ("{\n  a = \"x\n}", "line 2: unterminated quoted value"),
        (
            "{\n  a = \"x\" y\n}",
            "line 2: unexpected text after quoted value",
        ),
        (
            "{\n  'x' y\n}",
            "line 2: unexpected text after quoted value",
        ),
    ] {
        assert_eq!(read(source), expected);
    }
}

#[test]
fn file_patterns_keep_their_gitignore_meaning() {
    for name in ["include", "excluded-files"] {
        assert_eq!(
            read(&format!(
                "{name} {{\n  a=b.lua\n  a#b\n  \\#c # why\n  file{{x}}\n  open{{\n  name\\ \n  name\\ }}\n  \"d # e\"\n}}"
            )),
            format!("{name}{{a=b.lua|a#b|\\#c|file{{x}}|open{{|name\\ |name\\ }}|d # e}}")
        );
    }
    assert_eq!(
        read("lua {include{ *.custom }}\nexclude {*.min.js}"),
        "lua{include{*.custom}}|exclude{*.min.js}"
    );
}

#[test]
fn a_broken_document_still_yields_the_parts_that_read() {
    let source = "stray\nlua {\n  a = \"x\n  b = {\n    c\n  }\n  = 2\n  d = 4\n}\njson {\n  e = 5";
    let document = parse(source);
    assert_eq!(outline(&document.nodes), "lua{a=x|b{c}|d=4}|json{e=5}");
    let kinds: Vec<_> = document
        .errors
        .iter()
        .map(|error| (error.line, &source[error.span.clone()], error.kind.clone()))
        .collect();
    assert_eq!(
        kinds,
        [
            (1, "stray", ErrorKind::Outside),
            (3, "\"x", ErrorKind::UnterminatedQuote),
            (4, "=", ErrorKind::AssignedBlock("b".into())),
            (7, "=", ErrorKind::MissingKey),
            (10, "json", ErrorKind::Unclosed("json".into())),
        ]
    );
}

#[test]
fn byte_order_marks_and_carriage_returns_are_not_content() {
    assert_eq!(
        read("\u{feff}host {\r\n  a = 1\r\n  b\r\n}\r\n"),
        "host{a=1|b}"
    );
}

#[test]
fn writers_quote_only_what_would_not_read_back() {
    for plain in [
        "sexy-purple",
        "~/Library/Application Support/Code/User",
        "part#2",
        "/^tw[A-Z]\\w*$/",
        "${HOME}/{a,b}",
        "it's",
        "a = b",
    ] {
        assert_eq!(value(plain), plain);
    }
    for (text, written) in [
        ("", "\"\""),
        (" ", "\" \""),
        ("a # b", "\"a # b\""),
        ("#a", "\"#a\""),
        ("{", "\"{\""),
        ("a}", "\"a}\""),
        ("\"a\"", "'\"a\"'"),
        ("\"'", "`\"'`"),
        ("\"'` #\\", "\"\\\"'` #\\\\\""),
    ] {
        assert_eq!(value(text), written);
    }
    assert_eq!(item("a = b"), "\"a = b\"");
    assert_eq!(item("/x{1,3}/"), "/x{1,3}/");
    assert_eq!(key("a=b"), "\"a=b\"");
    assert_eq!(key("Mode (+)#1"), "Mode (+)#1");
    for text in [
        "", " ", "#", "a #b", "\\", "\\\\", "`'\"", "}", "= x", "x {",
    ] {
        for (source, nested) in [
            (
                format!("{{\nk = {}\n}}", value(text)),
                format!("{{k={text}}}"),
            ),
            (format!("{{\n{}\n}}", item(text)), format!("{{{text}}}")),
        ] {
            assert_eq!(read(&source), nested, "{source}");
        }
    }
}
