#![forbid(unsafe_code)]

mod common;

use std::path::Path;

use common::unmark;
use dot_code_typescript::enclosing_blocks;

fn presses_in(file: &str, language: &str, marked: &str) -> Vec<String> {
    let (source, mut selection) = unmark(marked);
    let mut selected = Vec::new();
    loop {
        let blocks = enclosing_blocks(
            &source,
            Path::new(file),
            language,
            std::slice::from_ref(&selection),
        )
        .expect("parses");
        let [block] = blocks.as_slice() else {
            panic!("one block per selection, got {blocks:?}");
        };
        let Some(block) = block else {
            return selected;
        };
        assert!(
            block.start <= selection.start && selection.end <= block.end && *block != selection,
            "{block:?} does not grow {selection:?}"
        );
        selected.push(source[block.clone()].to_string());
        selection = block.clone();
    }
}

fn presses(marked: &str) -> Vec<String> {
    presses_in("/project/a.tsx", "typescriptreact", marked)
}

fn select(marked: &str) -> String {
    presses(marked)
        .into_iter()
        .next()
        .expect("an enclosing block")
}

#[test]
fn a_jsx_expression_is_selected_with_its_braces() {
    let marked = "const a = (\n  <span className=\"min-w-0 flex-1 truncate\">\n    {fi‸le.relPath}\n  </span>\n);\n";
    assert_eq!(
        presses(marked),
        [
            "{file.relPath}",
            "<span className=\"min-w-0 flex-1 truncate\">\n    {file.relPath}\n  </span>",
            "const a = (\n  <span className=\"min-w-0 flex-1 truncate\">\n    {file.relPath}\n  </span>\n);",
        ]
    );
}

#[test]
fn a_cursor_between_children_selects_the_parent_element() {
    let element = "<div\n    key={file.relPath}\n    className=\"flex items-center gap-1.5 py-px\"\n  >\n    <span className=\"min-w-0 flex-1 truncate\">\n      {file.relPath}\n    </span>\n    <span className=\"shrink-0 text-xs text-ok\">\n      +{file.added}\n    </span>\n  </div>";
    let marked = format!("const a = [\n  {element},\n];\n").replacen(
        "<span className=\"shrink-0",
        "‸<span className=\"shrink-0",
        1,
    );
    assert_eq!(select(&marked), element);
}

#[test]
fn a_cursor_on_a_tag_selects_its_own_element() {
    assert_eq!(
        presses("const a = <div><b cla‸ss=\"x\">t</b></div>;\n")[..2],
        ["<b class=\"x\">t</b>", "<div><b class=\"x\">t</b></div>"]
    );
    assert_eq!(select("const a = <div><b>t</‸b></div>;\n"), "<b>t</b>");
    assert_eq!(select("const a = <div><br ‸/></div>;\n"), "<br />");
    assert_eq!(select("const a = <>‸<b>t</b></>;\n"), "<><b>t</b></>");
}

#[test]
fn a_cursor_right_before_a_block_is_not_inside_it() {
    assert_eq!(
        select("const a = <div>{x}‸<b>t</b></div>;\n"),
        "{x}",
        "the block it follows wins over the one it precedes"
    );
    assert_eq!(
        select("const a = <div>{x} ‸<b>t</b></div>;\n"),
        "<div>{x} <b>t</b></div>"
    );
    assert_eq!(select("f(‸[1], 2);\n"), "f([1], 2);");
    assert_eq!(select("f([‸1], 2);\n"), "[1]");
    assert_eq!(select("f([1‸], 2);\n"), "[1]");
    assert_eq!(
        select("function f() {\n  ‸if (a) { b(); }\n}\n"),
        "function f() {\n  if (a) { b(); }\n}"
    );
}

#[test]
fn a_cursor_right_after_a_block_selects_that_block() {
    let switch = "switch (code) {\n      case \"a\":\n        break;\n    }";
    let method = format!("log(code: string) {{\n    {switch}\n  }}");
    let marked = format!("class A {{\n  {method}\n}}\n").replacen("    }\n", "    }‸\n", 1);
    assert_eq!(presses(&marked)[..2], [switch, method.as_str()]);
    for (marked, block) in [
        ("const a = <div><b>t</b>‸{x}</div>;\n", "<b>t</b>"),
        ("const a = <div><br />‸</div>;\n", "<br />"),
        ("const a = <div>{x}‸</div>;\n", "{x}"),
        ("const a = <div key={x}‸ />;\n", "key={x}"),
        ("f([1]‸, 2);\n", "[1]"),
        ("f({ a: 1 }‸);\n", "{ a: 1 }"),
        ("f(a)‸;\n", "f(a);"),
        ("a.b(c)‸.d(e);\n", "a.b(c).d(e);"),
        ("useEffect(() => {}‸, []);\n", "() => {}"),
        ("if (a)‸ { b(); }\n", "if (a) { b(); }"),
        (
            "if (a) { b(); }‸ else { c(); }\n",
            "if (a) { b(); } else { c(); }",
        ),
        ("function f(a)‸ {}\n", "function f(a) {}"),
        ("const a = { b: [1]‸, c: 2 };\n", "b: [1]"),
        ("const a = `b ${c}‸ d`;\n", "const a = `b ${c} d`;"),
        ("if (a) {}‸x.y.z();\n", "if (a) {}"),
        ("f(a)‸(b);\n", "f(a)(b);"),
    ] {
        assert_eq!(select(marked), block, "{marked}");
    }
}

#[test]
fn a_cursor_past_a_block_without_touching_it_is_outside() {
    assert_eq!(
        select("function g() {\n  f(a);‸\n}\n"),
        "function g() {\n  f(a);\n}"
    );
    assert_eq!(
        select("function g() {\n  if (a) { b(); } ‸\n}\n"),
        "function g() {\n  if (a) { b(); } \n}"
    );
    assert!(presses("f(a);‸\n").is_empty());
    assert!(presses("f(a) ‸;\n").is_empty());
}

#[test]
fn a_jsx_attribute_comes_along_with_its_value() {
    assert_eq!(
        presses("const a = <div style={{ top: ‸1 }} />;\n")[..3],
        [
            "{ top: 1 }",
            "style={{ top: 1 }}",
            "<div style={{ top: 1 }} />"
        ]
    );
    assert_eq!(select("const a = <div {...pro‸ps} />;\n"), "{...props}");
    assert_eq!(
        select("const a = <div className=\"a‸ b\" />;\n"),
        "<div className=\"a b\" />"
    );
}

#[test]
fn statements_are_selected_with_their_head() {
    assert_eq!(
        presses("function f() {\n  if (ready) {\n    ru‸n();\n  }\n}\n"),
        [
            "if (ready) {\n    run();\n  }",
            "function f() {\n  if (ready) {\n    run();\n  }\n}",
        ]
    );
    assert_eq!(
        select("if (rea‸dy) {\n  run();\n}\n"),
        "if (ready) {\n  run();\n}"
    );
    for marked in [
        "for (const a of b) { ‸ }",
        "for (const a in b) { ‸ }",
        "for (let i = 0; i ‸< 1; i++) {}",
        "while (a) { ‸ }",
        "do { ‸ } while (a);",
        "switch (a) { ‸ }",
        "outer: for (;;) { ‸ }",
        "try { ‸ } catch (error) { } finally { }",
        "try { } catch (err‸or) { } finally { }",
        "try { } catch (error) { ‸ } finally { }",
        "try { } catch (error) { } finally { ‸ }",
    ] {
        assert_eq!(select(marked), marked.replace('‸', ""), "{marked}");
    }
    assert_eq!(select("{ ‸ }\nf();\n"), "{  }");
    assert_eq!(
        select("switch (a) { case 1: { ‸ } default: }"),
        "case 1: {  }"
    );
}

#[test]
fn every_branch_selects_the_whole_if_chain() {
    let chain = "if (a) { b(); } else if (c) { d(); } else { e(); }";
    for needle in ["b()", "d()", "e()"] {
        let marked = chain.replacen(needle, &format!("‸{needle}"), 1);
        assert_eq!(select(&marked), chain, "{marked}");
    }
}

#[test]
fn a_braceless_body_is_not_a_block() {
    assert_eq!(presses("function f() {\n  if (a) g(‸b);\n}\n")[0], "g(b);");
}

#[test]
fn functions_are_selected_from_their_body_or_parameters() {
    for marked in [
        "export function f(a: string) { ‸ }",
        "export function f(a‸: string) {  }",
        "export default async function () { ‸ }",
        "export const f = async (a: string) => { ‸ };",
        "const f = (a‸) => a;",
        "const f = function () { ‸ };",
        "const f = () => g(‸1);",
        "const f = () => (‸{ a: 1 });",
    ] {
        assert_eq!(select(marked), marked.replace('‸', ""), "{marked}");
    }
}

#[test]
fn members_are_selected_with_their_key() {
    let class = "class A extends B {\n  static async run(a: string) { ‸ }\n}\n";
    assert_eq!(
        presses(class),
        [
            "static async run(a: string) {  }",
            "class A extends B {\n  static async run(a: string) {  }\n}",
        ]
    );
    for (marked, member) in [
        ("class A { constructor() { ‸ } }", "constructor() {  }"),
        ("class A { get a() { ‸ } }", "get a() {  }"),
        (
            "class A { private a = () => { ‸ }; }",
            "private a = () => {  };",
        ),
        ("class A { static { ‸ } }", "static {  }"),
        ("const a = { b() { ‸ }, c: 1 };", "b() {  }"),
        ("const a = { b: () => { ‸ }, c: 1 };", "b: () => {  }"),
        ("const a = { b: { ‸ }, c: 1 };", "b: {  }"),
        ("const a = { b: [‸], c: 1 };", "b: []"),
        ("const a = { [b‸]: 1, c: 1 };", "[b]: 1"),
        ("const { a: { ‸b } } = c;", "a: { b }"),
    ] {
        assert_eq!(select(marked), member, "{marked}");
    }
}

#[test]
fn values_are_selected_with_the_statement_that_names_them() {
    for marked in [
        "const a = { ‸ };",
        "export const a = [‸] as const;",
        "const { a, ‸b } = c;",
        "const [a, ‸b] = c;",
        "let a = await f(‸1);",
        "a.b = { ‸ };",
        "module.exports = function () { ‸ };",
        "export default { ‸ };",
        "f(‸1);",
        "new F(‸1);",
        "void f(‸1);",
        "const a = `b ${‸c} d`;",
        "const a = b`c ${‸d}`;",
        "const a = (‸b + c) satisfies number;",
        "const a = <T,>(b‸: T) => b;",
    ] {
        assert_eq!(select(marked), marked.replace('‸', ""), "{marked}");
    }
    assert_eq!(select("function f() { return { ‸ }; }"), "return {  };");
    assert_eq!(
        select("function f() { throw new Error(‸a); }"),
        "throw new Error(a);"
    );
    assert_eq!(select("let a = { ‸ }, b = 1;"), "a = {  }");
}

#[test]
fn values_inside_larger_expressions_stay_on_their_own() {
    for (marked, block) in [
        ("f({ ‸ });", "{  }"),
        ("f([‸]);", "[]"),
        ("f(g(‸1));", "g(1)"),
        ("f(() => { ‸ });", "() => {  }"),
        ("const a = b ? { ‸ } : c;", "{  }"),
        ("const a = b + f(‸1);", "f(1)"),
        ("const a = (‸b + c) * d;", "(b + c)"),
        ("const a = [{ ‸ }];", "{  }"),
        ("if (f(‸1)) {}", "f(1)"),
        ("function f({ a‸ }: P) {}", "{ a }"),
        ("const a: { b‸: 1 } = c;", "{ b: 1 }"),
        ("@D(‸1) class A {}", "D(1)"),
    ] {
        assert_eq!(select(marked), block, "{marked}");
    }
}

#[test]
fn call_chains_are_selected_whole() {
    let chain = "const a = items\n  .filter((item) => item.ok)\n  .map((item) => item.value);";
    let marked = chain.replacen("item.ok", "item.ok‸", 1);
    assert_eq!(select(&marked), chain);
    assert_eq!(
        presses("expect(f(‸1)).toBe(2);\n"),
        ["f(1)", "expect(f(1)).toBe(2);"]
    );
    assert_eq!(
        presses("(function () { ‸ })();\n"),
        ["function () {  }", "(function () {  })();"]
    );
    assert_eq!(select("a[b‸].c!.d?.e(1);\n"), "a[b].c!.d?.e(1);");
    assert_eq!(select("a[f(‸1)] = 2;\n"), "f(1)");
}

#[test]
fn callbacks_grow_into_their_call() {
    let marked = "useEffect(() => {\n  ru‸n();\n}, [run]);\n";
    assert_eq!(
        presses(marked),
        [
            "() => {\n  run();\n}",
            "useEffect(() => {\n  run();\n}, [run]);",
        ]
    );
    let list = "const a = <ul>{items.map((item) => (\n  <li>‸</li>\n))}</ul>;";
    assert_eq!(
        presses(list)[..4],
        [
            "<li></li>",
            "(item) => (\n  <li></li>\n)",
            "items.map((item) => (\n  <li></li>\n))",
            "{items.map((item) => (\n  <li></li>\n))}",
        ]
    );
}

#[test]
fn elements_are_never_widened_to_their_statement() {
    assert_eq!(
        presses("function A() {\n  return <div>‸</div>;\n}\n"),
        ["<div></div>", "function A() {\n  return <div></div>;\n}"]
    );
    assert_eq!(
        presses("function A() {\n  return (\n    <div>‸</div>\n  );\n}\n")[..2],
        ["<div></div>", "return (\n    <div></div>\n  );"]
    );
}

#[test]
fn type_declarations_are_selected_whole() {
    for marked in [
        "export interface A extends B { ‸ }",
        "export type A = { ‸ };",
        "type A = [‸string, number];",
        "type A = (a‸: string) => void;",
        "type A = { [K in ‸B]: C };",
        "export enum A { ‸ }",
        "declare module \"a\" { ‸ }",
        "namespace A { ‸ }",
        "declare global { ‸ }",
        "import { a‸, b } from \"c\";",
        "export { a‸, b };",
    ] {
        assert_eq!(select(marked), marked.replace('‸', ""), "{marked}");
    }
    for (marked, block) in [
        ("interface A { b: { ‸ }; c: 1 }", "b: {  };"),
        ("interface A { b: { ‸ }, c: 1 }", "b: {  }"),
        ("interface A { b: { ‸ }\n c: 1 }", "b: {  }"),
        (
            "interface A { b(a‸: string): void; c: 1 }",
            "b(a: string): void;",
        ),
        (
            "interface A { [key‸: string]: 1, c: 1 }",
            "[key: string]: 1",
        ),
        (
            "interface A { new (a‸: string): A, c: 1 }",
            "new (a: string): A",
        ),
        ("type A = { ‸ } | null;", "{  }"),
        ("type A = B<{ ‸ }>;", "{  }"),
        ("function f(): { ‸ } {}", "{  }"),
    ] {
        assert_eq!(select(marked), block, "{marked}");
    }
}

#[test]
fn brackets_in_strings_comments_and_text_are_not_blocks() {
    assert_eq!(
        select("function f() {\n  // (‸)\n  return \"[\" + /[(]/ + `{`;\n}\n"),
        "function f() {\n  // ()\n  return \"[\" + /[(]/ + `{`;\n}"
    );
    assert_eq!(select("const a = <p>(‸) [x]</p>;\n"), "<p>() [x]</p>");
    assert_eq!(
        select("function f() {\n  return \"(‸)\";\n}\n"),
        "function f() {\n  return \"()\";\n}"
    );
}

#[test]
fn a_selection_grows_to_the_next_block() {
    assert_eq!(
        select("function f() {\n  if (a) «{ b(); }»\n}\n"),
        "if (a) { b(); }"
    );
    assert_eq!(
        select("function f() {\n  «if (a) { b(); }»\n}\n"),
        "function f() {\n  if (a) { b(); }\n}"
    );
    assert_eq!(select("f(«a», [b]);\n"), "f(a, [b]);");
    assert_eq!(select("f([«b»]);\n"), "[b]");
    assert_eq!(select("f(a, «[b]»);\n"), "f(a, [b]);");
}

#[test]
fn nothing_is_selected_outside_every_block() {
    assert!(presses("const a = 1;‸\nf(a);\n").is_empty());
    assert!(presses("«f(a);»\n").is_empty());
    assert!(presses("‸f(a);\n").is_empty());
}

#[test]
fn other_script_languages_are_read_by_their_own_grammar() {
    assert_eq!(
        presses_in("/project/a.ts", "typescript", "const a = <T>(‸b);\n"),
        ["const a = <T>(b);"]
    );
    assert_eq!(
        presses_in(
            "/project/a.jsx",
            "javascriptreact",
            "const a = <b>{‸c}</b>;\n"
        )[..2],
        ["{c}", "<b>{c}</b>"]
    );
    assert_eq!(
        presses_in("/project/a.js", "javascript", "module.exports = { ‸ };\n"),
        ["module.exports = {  };"]
    );
}

#[test]
fn unparseable_source_is_left_to_the_caller() {
    let cursor = 10..10;
    assert_eq!(
        enclosing_blocks(
            "if (a) { f( }",
            Path::new("/project/a.ts"),
            "typescript",
            std::slice::from_ref(&cursor)
        ),
        None
    );
}

#[test]
fn every_selection_gets_its_own_block() {
    let source = "f(a);\ng([b]);\nc;\n";
    assert_eq!(
        enclosing_blocks(
            source,
            Path::new("/project/a.ts"),
            "typescript",
            &[2..2, 9..9, 14..14]
        ),
        Some(vec![Some(0..5), Some(8..11), None])
    );
}
