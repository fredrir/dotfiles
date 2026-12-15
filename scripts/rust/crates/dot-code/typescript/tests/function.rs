#![forbid(unsafe_code)]

mod common;

use common::{actions, kinds, run, unmark};
use dot_code_core::{Feature, Request, Trigger, apply};
use dot_code_typescript::{CONVERT_TO_ARROW, CONVERT_TO_REGULAR, TypeScript};
use serde_json::json;

const TOGGLE: &str = "refactor.rewrite.function.dotCode";

fn toggle_in(language: &str, marked: &str) -> String {
    let (source, selection) = unmark(marked);
    let only = [TOGGLE.to_string()];
    let found = TypeScript::default().code_actions(&Request {
        source: &source,
        language,
        selection,
        trigger: Trigger::Invoked,
        only: &only,
    });
    assert_eq!(found.len(), 1, "{marked}: {found:#?}");
    assert_eq!(found[0].disabled, None, "{marked}");
    apply(&source, &found[0].edits)
}

fn toggle(marked: &str) -> String {
    toggle_in("typescriptreact", marked)
}

fn refusal(marked: &str, kind: &str) -> &'static str {
    let (_, found) = actions(marked, Trigger::Invoked, &[kind], json!({}));
    assert_eq!(found.len(), 1, "{marked}: {found:#?}");
    assert_eq!(found[0].kind, kind, "{marked}");
    found[0]
        .disabled
        .unwrap_or_else(|| panic!("{marked} is not refused"))
}

#[test]
fn declarations_become_const_arrows() {
    let applied = run(
        "export async function lo‸ad(id: string): Promise<Item> {\n  const item = await get(id);\n  return item;\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "export const load = async (id: string): Promise<Item> => {\n  const item = await get(id);\n  return item;\n};\n"
    );
    assert_eq!(applied.renamed, None);
}

#[test]
fn single_returns_collapse_into_concise_bodies() {
    let applied = run(
        "function ad‸d(a: number, b: number): number {\n  return a + b;\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "const add = (a: number, b: number): number => a + b;\n"
    );
}

#[test]
fn returned_objects_and_sequences_gain_parentheses() {
    let object = run(
        "function ma‸ke() {\n  return { a: 1 };\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(object.text, "const make = () => ({ a: 1 });\n");
    let sequence = run(
        "function ne‸xt() {\n  return count++, count;\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(sequence.text, "const next = () => (count++, count);\n");
}

#[test]
fn multiline_returns_keep_their_shape() {
    let applied = run(
        "function Ca‸rd() {\n  return (\n    <div>\n      hi\n    </div>\n  );\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "const Card = () => (\n  <div>\n    hi\n  </div>\n);\n"
    );
}

#[test]
fn comments_beside_the_return_keep_the_block() {
    let applied = run(
        "function an‸swer() {\n  // Deep thought.\n  return 42;\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "const answer = () => {\n  // Deep thought.\n  return 42;\n};\n"
    );
}

#[test]
fn files_without_semicolons_stay_without() {
    let applied = run(
        "const base = 1\nfunction ad‸d(a: number) {\n  return a + base\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "const base = 1\nconst add = (a: number) => a + base\n"
    );
    let back = run(
        "const base = 1\nconst ad‸d = (a: number) => a + base\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        back.text,
        "const base = 1\nfunction add(a: number) {\n  return a + base\n}\n"
    );
}

#[test]
fn default_exports_split_into_a_const_and_an_export() {
    let named = run(
        "export default function Pa‸ge() {\n  return <main />;\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        named.text,
        "const Page = () => <main />;\n\nexport default Page;\n"
    );
    let anonymous = run(
        "export default function () {\n  ru‸n();\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(anonymous.text, "export default () => {\n  run();\n};\n");
}

#[test]
fn lone_type_parameters_follow_the_file_type() {
    let marked = "function i‸d<T>(value: T) {\n  return value;\n}\n";
    assert_eq!(
        toggle_in("typescriptreact", marked),
        "const id = <T,>(value: T) => value;\n"
    );
    assert_eq!(
        toggle_in("typescript", marked),
        "const id = <T>(value: T) => value;\n"
    );
    assert_eq!(
        toggle("const i‸d = <T,>(value: T) => value;\n"),
        "function id<T>(value: T) {\n  return value;\n}\n"
    );
    assert_eq!(
        toggle(
            "function pi‸ck<T extends object, K extends keyof T>(item: T, key: K) {\n  return item[key];\n}\n"
        ),
        "const pick = <T extends object, K extends keyof T>(item: T, key: K) => item[key];\n"
    );
}

#[test]
fn function_expressions_become_arrows_in_place() {
    let callback = run(
        "const ids = items.map(function (item) {\n  return it‸em.id;\n});\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(callback.text, "const ids = items.map((item) => item.id);\n");
    let named = run(
        "const start = fun‸ction boot() {\n  go();\n};\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(named.text, "const start = () => {\n  go();\n};\n");
}

#[test]
fn arrows_gain_parentheses_where_functions_needed_none() {
    let member = run(
        "const bound = fun‸ction () {\n  go();\n}.bind(scope);\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        member.text,
        "const bound = (() => {\n  go();\n}).bind(scope);\n"
    );
    let fallback = run(
        "const handler = given || fun‸ction () {\n  go();\n};\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        fallback.text,
        "const handler = given || (() => {\n  go();\n});\n"
    );
    let invoked = run("(fun‸ction () {\n  go();\n})();\n", CONVERT_TO_ARROW);
    assert_eq!(invoked.text, "(() => {\n  go();\n})();\n");
}

#[test]
fn methods_become_arrow_properties() {
    let applied = run(
        "class Store {\n  static async lo‸ad<T>(id: T): Promise<T> {\n    return this.get(id);\n  }\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "class Store {\n  static load = async <T,>(id: T): Promise<T> => this.get(id);\n}\n"
    );
    let computed = run(
        "class Store {\n  private [ke‸y](value: string) {\n    log(value);\n    super.save(value);\n  }\n}\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        computed.text,
        "class Store {\n  private [key] = (value: string) => {\n    log(value);\n    super.save(value);\n  };\n}\n"
    );
}

#[test]
fn object_methods_become_arrow_properties() {
    let applied = run(
        "const api = {\n  async lo‸ad(id: string) {\n    return get(id);\n  },\n  [name]() {},\n};\n",
        CONVERT_TO_ARROW,
    );
    assert_eq!(
        applied.text,
        "const api = {\n  load: async (id: string) => get(id),\n  [name]() {},\n};\n"
    );
    let computed = run("const api = { [na‸me]() {} };\n", CONVERT_TO_ARROW);
    assert_eq!(computed.text, "const api = { [name]: () => {} };\n");
}

#[test]
fn const_arrows_become_declarations() {
    let concise = run(
        "const ad‸d = (a: number, b: number) => a + b;\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        concise.text,
        "function add(a: number, b: number) {\n  return a + b;\n}\n"
    );
    let block = run(
        "export const load = async (id: string): Promise<Item> => {\n  return ge‸t(id);\n};\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        block.text,
        "export async function load(id: string): Promise<Item> {\n  return get(id);\n}\n"
    );
}

#[test]
fn the_whole_declaration_line_reaches_the_arrow() {
    let expected = "export function add(a: number) {\n  return a + 1;\n}\n";
    for marked in [
        "‸export const add = (a: number) => a + 1;\n",
        "export co‸nst add = (a: number) => a + 1;\n",
        "export const add = (a: number) => a + 1;‸\n",
    ] {
        assert_eq!(toggle(marked), expected, "{marked}");
    }
    assert_eq!(
        toggle("‸export function add(a: number) {\n  return a + 1;\n}\n"),
        "export const add = (a: number) => a + 1;\n"
    );
}

#[test]
fn concise_bodies_become_return_statements() {
    let object = run("const ma‸ke = () => ({ a: 1 });\n", CONVERT_TO_REGULAR);
    assert_eq!(object.text, "function make() {\n  return { a: 1 };\n}\n");
    let markup = run(
        "const Ca‸rd = () => (\n  <div>\n    hi\n  </div>\n);\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        markup.text,
        "function Card() {\n  return (\n    <div>\n      hi\n    </div>\n  );\n}\n"
    );
}

#[test]
fn other_arrows_become_function_expressions_in_place() {
    let callback = run(
        "const ids = items.map(item => it‸em.id);\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        callback.text,
        "const ids = items.map(function (item) {\n  return item.id;\n});\n"
    );
    let annotated = run(
        "const Ca‸rd: FC<Props> = async ({ title }) => {\n  return title;\n};\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        annotated.text,
        "const Card: FC<Props> = async function ({ title }) {\n  return title;\n};\n"
    );
    let reassigned = run("let ru‸n = () => {};\n", CONVERT_TO_REGULAR);
    assert_eq!(reassigned.text, "let run = function () {};\n");
    let statement = run("‸() => run();\n", CONVERT_TO_REGULAR);
    assert_eq!(statement.text, "(function () {\n  return run();\n});\n");
    let exported = run("export default () => ru‸n();\n", CONVERT_TO_REGULAR);
    assert_eq!(
        exported.text,
        "export default function () {\n  return run();\n}\n"
    );
    let looped = run("for (const ru‸n = () => {}; ; ) {}\n", CONVERT_TO_REGULAR);
    assert_eq!(looped.text, "for (const run = function () {}; ; ) {}\n");
}

#[test]
fn arrow_properties_become_methods() {
    let applied = run(
        "class Store {\n  private readonly lo‸ad = async (id: string) => {\n    return this.get(id);\n  };\n}\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        applied.text,
        "class Store {\n  private async load(id: string) {\n    return this.get(id);\n  }\n}\n"
    );
    let concise = run(
        "class Store {\n  static #co‸unt = () => this.items.length;\n}\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        concise.text,
        "class Store {\n  static #count() {\n    return this.items.length;\n  }\n}\n"
    );
}

#[test]
fn arrow_entries_become_object_methods() {
    let applied = run(
        "const api = {\n  lo‸ad: async (id: string) => get(id),\n};\n",
        CONVERT_TO_REGULAR,
    );
    assert_eq!(
        applied.text,
        "const api = {\n  async load(id: string) {\n    return get(id);\n  },\n};\n"
    );
    let computed = run("const api = { [na‸me]: () => {} };\n", CONVERT_TO_REGULAR);
    assert_eq!(computed.text, "const api = { [name]() {} };\n");
}

#[test]
fn toggling_twice_round_trips() {
    for (marked, anchor) in [
        (
            "export const ad‸d = (a: number, b: number): number => a + b;\n",
            "add",
        ),
        (
            "export async function lo‸ad(id: string) {\n  const item = await get(id);\n  return item;\n}\n",
            "load",
        ),
        (
            "const Ca‸rd = () => (\n  <div>\n    hi\n  </div>\n);\n",
            "Card",
        ),
        ("const ma‸ke = <T,>(value: T) => ({ value });\n", "make"),
        (
            "class Store {\n  static lo‸ad = async (id: string) => this.get(id);\n}\n",
            "load",
        ),
        (
            "const api = {\n  lo‸ad(id: string) {\n    track(id);\n    return get(id);\n  },\n};\n",
            "load",
        ),
        ("const ids = items.map((item) => it‸em.id);\n", "function"),
    ] {
        let original = marked.replace('‸', "");
        let once = toggle(marked);
        assert_ne!(once, original);
        let again = once.replacen(anchor, &format!("‸{anchor}"), 1);
        assert_eq!(toggle(&again), original, "{once}");
    }
}

#[test]
fn the_innermost_function_is_the_one_toggled() {
    assert_eq!(
        toggle(
            "function outer() {\n  return items.map(function (item) {\n    return it‸em.id;\n  });\n}\n"
        ),
        "function outer() {\n  return items.map((item) => item.id);\n}\n"
    );
    assert_eq!(
        toggle("function ou‸ter() {\n  return function () {\n    return this.value;\n  };\n}\n"),
        "const outer = () => function () {\n  return this.value;\n};\n"
    );
}

#[test]
fn functions_that_cannot_be_arrows_explain_why() {
    for (marked, reason) in [
        (
            "function re‸ad() {\n  return this.value;\n}\n",
            "The function uses its own this",
        ),
        (
            "function re‸ad(this: Store) {}\n",
            "The function uses its own this",
        ),
        (
            "function co‸unt() {\n  return arguments.length;\n}\n",
            "The function uses its own arguments",
        ),
        (
            "const api = {\n  re‸ad() {\n    return this.value;\n  },\n};\n",
            "The function uses its own this",
        ),
        (
            "function* id‸s() {\n  yield 1;\n}\n",
            "Generators cannot be arrow functions",
        ),
        (
            "function parse(a: string): void;\nfunction pa‸rse(a: unknown) {}\n",
            "Overloaded functions cannot become arrow functions",
        ),
        (
            "class Store {\n  load(a: string): void;\n  lo‸ad(a: unknown) {}\n}\n",
            "Overloaded methods cannot become arrow functions",
        ),
        (
            "run();\nfunction ru‸n() {}\n",
            "Uses before the definition rely on function hoisting",
        ),
        (
            "function che‸ck(value: unknown): asserts value is string {}\n",
            "Assertion functions must stay explicitly declared",
        ),
        (
            "const f = function fa‸ct(n: number): number {\n  return n > 1 ? n * fact(n - 1) : 1;\n};\n",
            "The function refers to itself by name",
        ),
        (
            "const store = new (fun‸ction () {})();\n",
            "Arrow functions cannot be constructed",
        ),
        (
            "class Store {\n  get va‸lue() {\n    return 1;\n  }\n}\n",
            "Constructors and accessors stay methods",
        ),
        (
            "class Store {\n  con‸structor() {}\n}\n",
            "Constructors and accessors stay methods",
        ),
        (
            "class Store {\n  @bound\n  lo‸ad() {}\n}\n",
            "Decorated methods stay methods",
        ),
        (
            "declare function lo‸ad(): void;\n",
            "Only functions with a body become arrow functions",
        ),
    ] {
        assert_eq!(refusal(marked, CONVERT_TO_ARROW), reason, "{marked}");
    }
}

#[test]
fn arrows_that_cannot_be_functions_explain_why() {
    for (marked, reason) in [
        (
            "class Store {\n  run() {\n    return items.map((item) => th‸is.load(item));\n  }\n}\n",
            "The arrow function uses the enclosing this",
        ),
        (
            "function run() {\n  return () => argu‸ments.length;\n}\n",
            "The arrow function uses the enclosing arguments",
        ),
        (
            "class Store {\n  on‸Click: Handler = (event) => {\n    log(event);\n  };\n}\n",
            "The property's type annotation would be lost",
        ),
        (
            "class Store {\n  @bound\n  on‸Click = () => {};\n}\n",
            "Decorated properties stay properties",
        ),
    ] {
        assert_eq!(refusal(marked, CONVERT_TO_REGULAR), reason, "{marked}");
    }
}

#[test]
fn uses_inside_other_functions_do_not_count_as_hoisting() {
    assert_eq!(
        toggle(
            "export function first() {\n  return second();\n}\n\nfunction sec‸ond() {\n  return 2;\n}\n"
        ),
        "export function first() {\n  return second();\n}\n\nconst second = () => 2;\n"
    );
}

#[test]
fn refusals_stay_silent_outside_the_keybind() {
    let (_, general) = actions(
        "function re‸ad() {\n  return this.value;\n}\n",
        Trigger::Invoked,
        &[],
        json!({}),
    );
    assert!(general.is_empty());
}

#[test]
fn the_lightbulb_only_shows_on_the_head() {
    for (marked, kind) in [
        (
            "function ad‸d(a: number) {\n  return a;\n}\n",
            CONVERT_TO_ARROW,
        ),
        ("const ad‸d = (a: number) => a;\n", CONVERT_TO_REGULAR),
        (
            "class Store {\n  lo‸ad(id: string) {}\n}\n",
            CONVERT_TO_ARROW,
        ),
    ] {
        let (_, head) = actions(marked, Trigger::Automatic, &[], json!({}));
        assert_eq!(kinds(&head), [kind], "{marked}");
    }
    for marked in [
        "function add(a: num‸ber) {\n  return a;\n}\n",
        "function add(a: number) {\n  return ‸a;\n}\n",
        "const add = (a: number) => ‸a;\n",
    ] {
        let (_, rest) = actions(marked, Trigger::Automatic, &[], json!({}));
        assert!(rest.is_empty(), "{marked}");
    }
}
