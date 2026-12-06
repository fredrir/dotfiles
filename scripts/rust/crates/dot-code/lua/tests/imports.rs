#![forbid(unsafe_code)]

use dot_code_core::apply;
use dot_code_lua::remove_unused_imports;

fn remove(source: &str) -> String {
    let edits = remove_unused_imports(source).expect("parses");
    apply(source, &edits)
}

#[test]
fn unused_requires_are_deleted_with_their_line() {
    assert_eq!(
        remove(
            "local a = require \"a\"\nlocal b = require(\"b\")\nlocal c = require \"c\"\nreturn c\n"
        ),
        "local c = require \"c\"\nreturn c\n"
    );
}

#[test]
fn trailing_comments_and_semicolons_go_with_the_line() {
    assert_eq!(
        remove(
            "local wezterm = require \"wezterm\" ---@type Wezterm\nlocal a = require \"a\";\nreturn {}\n"
        ),
        "return {}\n"
    );
}

#[test]
fn field_chains_count_as_requires() {
    assert_eq!(
        remove("local a = require(\"a\").b.c\nlocal d = require(\"d\")[\"e\"]\nreturn d\n"),
        "local d = require(\"d\")[\"e\"]\nreturn d\n"
    );
}

#[test]
fn calls_on_required_modules_stay() {
    let source = "local a = require(\"a\").setup()\nlocal b = require \"b\":new()\nlocal c = pcall(require, \"c\")\n";
    assert_eq!(remove(source), source);
}

#[test]
fn multiple_names_keep_the_used_ones() {
    assert_eq!(
        remove("local a, b <const>, c = require \"a\", require \"b\", require \"c\"\nreturn b\n"),
        "local b <const> = require \"b\"\nreturn b\n"
    );
}

#[test]
fn uses_in_nested_scopes_and_fields_count() {
    let source = "local a = require \"a\"\nlocal b = require \"b\"\nlocal function f()\n  return a.x\nend\nfunction b.g() end\nreturn f\n";
    assert_eq!(remove(source), source);
}

#[test]
fn shadowed_uses_do_not_count() {
    assert_eq!(
        remove("local a = require \"a\"\nlocal function f(a)\n  return a\nend\nreturn f\n"),
        "local function f(a)\n  return a\nend\nreturn f\n"
    );
}

#[test]
fn nested_requires_stay() {
    let source = "local function f()\n  local a = require \"a\"\nend\nreturn f\n";
    assert_eq!(remove(source), source);
}

#[test]
fn syntax_errors_skip() {
    assert_eq!(remove_unused_imports("local a = require(\"a\"\n"), None);
}
