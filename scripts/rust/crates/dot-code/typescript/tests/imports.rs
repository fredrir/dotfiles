#![forbid(unsafe_code)]

use std::path::Path;

use dot_code_core::apply;
use dot_code_typescript::remove_unused_imports;

fn remove(path: &str, language: &str, source: &str) -> String {
    let edits = remove_unused_imports(source, Path::new(path), language).expect("parses");
    apply(source, &edits)
}

fn ts(source: &str) -> String {
    remove("/project/a.ts", "typescript", source)
}

#[test]
fn fully_unused_declarations_are_deleted_with_their_line() {
    assert_eq!(
        ts(
            "import a from \"a\";\nimport { b, c } from \"b\";\nimport * as d from \"d\";\nexport {};\n"
        ),
        "export {};\n"
    );
}

#[test]
fn trailing_comments_go_with_the_line() {
    assert_eq!(
        ts("import a from \"a\"; // why\nexport {};\n"),
        "export {};\n"
    );
}

#[test]
fn shared_lines_keep_the_other_statement() {
    assert_eq!(
        ts("import a from \"a\"; import b from \"b\";\nb();\n"),
        "import b from \"b\";\nb();\n"
    );
}

#[test]
fn side_effect_imports_stay() {
    let source = "import \"./polyfill\";\nimport {} from \"./empty\";\n";
    assert_eq!(ts(source), source);
}

#[test]
fn unused_named_specifiers_are_removed_in_place() {
    assert_eq!(
        ts("import { a, b, c, d } from \"x\";\nc();\n"),
        "import { c } from \"x\";\nc();\n"
    );
    assert_eq!(
        ts("import { a, b, c } from \"x\";\na(c);\n"),
        "import { a, c } from \"x\";\na(c);\n"
    );
}

#[test]
fn multiline_lists_keep_their_layout() {
    assert_eq!(
        ts("import {\n  a,\n  b,\n  c,\n} from \"x\";\na(c);\n"),
        "import {\n  a,\n  c,\n} from \"x\";\na(c);\n"
    );
    assert_eq!(
        ts("import {\n  a,\n  b,\n  c,\n} from \"x\";\na();\n"),
        "import {\n  a,\n} from \"x\";\na();\n"
    );
}

#[test]
fn default_and_named_groups_are_trimmed_independently() {
    assert_eq!(
        ts("import a, { b, c } from \"x\";\nb();\n"),
        "import { b } from \"x\";\nb();\n"
    );
    assert_eq!(
        ts("import a, { b, c } from \"x\";\na();\n"),
        "import a from \"x\";\na();\n"
    );
    assert_eq!(
        ts("import a, * as b from \"x\";\nb();\n"),
        "import * as b from \"x\";\nb();\n"
    );
    assert_eq!(
        ts("import a, * as b from \"x\";\na();\n"),
        "import a from \"x\";\na();\n"
    );
}

#[test]
fn type_positions_reexports_and_jsx_count_as_uses() {
    let source = "import type { A } from \"a\";\nimport { B } from \"b\";\nimport { C } from \"c\";\nexport { B };\nconst c: A = 1;\nexport const d = <C />;\n";
    assert_eq!(remove("/project/a.tsx", "typescriptreact", source), source);
}

#[test]
fn react_stays_in_files_with_jsx() {
    let source = "import React from \"react\";\nexport const a = <></>;\n";
    assert_eq!(remove("/project/a.jsx", "javascriptreact", source), source);
    assert_eq!(
        remove(
            "/project/a.js",
            "javascript",
            "import React from \"react\";\nexport const a = 1;\n"
        ),
        "export const a = 1;\n"
    );
}

#[test]
fn unused_import_equals_are_deleted() {
    assert_eq!(
        ts("import fs = require(\"fs\");\nimport path = require(\"path\");\npath.join();\n"),
        "import path = require(\"path\");\npath.join();\n"
    );
}

#[test]
fn untitled_documents_fall_back_to_the_language() {
    assert_eq!(
        remove(
            "Untitled-1",
            "typescript",
            "import { a, type B } from \"x\";\nlet b: B;\n"
        ),
        "import { type B } from \"x\";\nlet b: B;\n"
    );
}

#[test]
fn syntax_errors_skip() {
    assert_eq!(
        remove_unused_imports(
            "import { a from \"x\";\n",
            Path::new("/project/a.ts"),
            "typescript"
        ),
        None
    );
}
