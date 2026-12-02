#![forbid(unsafe_code)]

mod common;

use common::dotfmt;
use std::fs;
use std::path::Path;
use testkit::tree_pairs;

const GLOBAL: &str = ".config/dotfmt/dotfmt.dotfile";
const RAW: &str = "{\"a\":{\"b\":1}}";

fn json(indent: &str, final_newline: bool) -> String {
    let text = format!("{{\n{indent}\"a\": {{\n{indent}{indent}\"b\": 1\n{indent}}}\n}}");
    if final_newline { text + "\n" } else { text }
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

#[test]
fn editorconfig_overrides_the_global_config_without_a_project_config() {
    let root = tree_pairs(&[
        (
            GLOBAL,
            "{\n  final_newline = false\n}\njson {\n  indent = 6\n}\n",
        ),
        (
            "repo/.editorconfig",
            "root = true\n\n[*]\nindent_size = 4\ninsert_final_newline = true\n",
        ),
        ("repo/a.json", RAW),
    ]);
    let output = dotfmt(root.path()).arg("repo/a.json").run();
    assert!(output.success(), "{output:?}");
    assert_eq!(read(root.path(), "repo/a.json"), json("    ", true));

    fs::write(root.path().join("repo/a.json"), RAW).unwrap();
    let output = dotfmt(root.path())
        .args(["--no-editorconfig", "repo/a.json"])
        .run();
    assert!(output.success(), "{output:?}");
    assert_eq!(read(root.path(), "repo/a.json"), json("      ", false));
}

#[test]
fn project_configs_win_conflicts_and_keep_other_editorconfig_values() {
    let root = tree_pairs(&[
        (GLOBAL, "{\n  final_newline = false\n}\njson {}\n"),
        ("dotfmt.dotfile", "json {\n  indent = 3\n}\n"),
        (
            "repo/.editorconfig",
            "root = true\n\n[*]\nindent_size = 4\ninsert_final_newline = true\n",
        ),
        ("repo/sub/dotfmt.dotfile", "json {\n  indent = 2\n}\n"),
        ("repo/a.json", RAW),
        ("repo/sub/b.json", RAW),
    ]);
    let output = dotfmt(root.path())
        .args(["repo/a.json", "repo/sub/b.json"])
        .run();
    assert!(output.success(), "{output:?}");
    assert_eq!(read(root.path(), "repo/a.json"), json("   ", true));
    assert_eq!(read(root.path(), "repo/sub/b.json"), json("  ", true));

    let output = dotfmt(root.path())
        .args(["--explain", "repo/sub/b.json"])
        .run();
    assert!(output.success(), "{output:?}");
    let sources: Vec<&str> = output
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("config   "))
        .collect();
    assert_eq!(sources.len(), 4, "{output:?}");
    assert!(sources[0].ends_with(GLOBAL), "{output:?}");
    assert!(sources[1].ends_with("repo/.editorconfig"), "{output:?}");
    assert!(sources[2].ends_with("dotfmt.dotfile"), "{output:?}");
    assert!(
        sources[3].ends_with("repo/sub/dotfmt.dotfile"),
        "{output:?}"
    );
}

#[test]
fn sections_nearer_files_root_and_unset_follow_the_specification() {
    let root = tree_pairs(&[
        (
            GLOBAL,
            "{\n  final_newline = true\n  indent = 5\n}\njson {}\nlua {}\n",
        ),
        (
            "outer/.editorconfig",
            "root = true\n\n[*]\nindent_size = 7\n",
        ),
        (
            "outer/repo/.editorconfig",
            "root = true\n\n[*]\nindent_size = 4\n\n[*.lua]\nindent_style = tab\n",
        ),
        (
            "outer/repo/sub/.editorconfig",
            "[nested.json]\nindent_size = unset\n\n[*.json]\nindent_size = 2\n\n[nested.json]\nindent_size = unset\n",
        ),
        ("outer/repo/a.json", RAW),
        ("outer/repo/sub/b.json", RAW),
        ("outer/repo/sub/nested.json", RAW),
        ("outer/repo/a.lua", "if x then\nprint(1)\nend\n"),
    ]);
    let output = dotfmt(root.path()).arg("outer/repo").run();
    assert!(output.success(), "{output:?}");
    assert_eq!(read(root.path(), "outer/repo/a.json"), json("    ", true));
    assert_eq!(read(root.path(), "outer/repo/sub/b.json"), json("  ", true));
    assert_eq!(
        read(root.path(), "outer/repo/sub/nested.json"),
        json("     ", true)
    );
    assert_eq!(
        read(root.path(), "outer/repo/a.lua"),
        "if x then\n\tprint(1)\nend\n"
    );
}

#[test]
fn tab_indentation_reaches_json_and_skips_languages_without_tabs() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", "json {}\nyaml {}\n"),
        (
            "repo/.editorconfig",
            "root = true\n\n[*]\nindent_style = tab\n",
        ),
        ("repo/a.json", RAW),
        ("repo/a.yaml", "a:\n    b: 1\n"),
    ]);
    let output = dotfmt(root.path()).arg("repo").run();
    assert!(output.success(), "{output:?}");
    assert_eq!(
        read(root.path(), "repo/a.json"),
        "{\n\t\"a\": {\n\t\t\"b\": 1\n\t}\n}\n"
    );
    assert!(!read(root.path(), "repo/a.yaml").contains('\t'));
}

#[test]
fn every_language_accepts_every_mapped_property() {
    let blocks = [
        "bib",
        "conf",
        "env",
        "ignore",
        "ini",
        "json",
        "latex",
        "lua",
        "markdown",
        "plist",
        "toml",
        "yaml",
        "typescript",
        "javascript",
        "css",
        "html",
    ]
    .map(|language| format!("{language} {{}}\n"))
    .concat();
    let root = tree_pairs(&[
        ("dotfmt.dotfile", &blocks),
        (
            ".editorconfig",
            "root = true\n\n[*]\nindent_style = tab\nindent_size = 4\ntab_width = 4\nmax_line_length = 100\nend_of_line = crlf\ninsert_final_newline = true\ntrim_trailing_whitespace = true\ncharset = utf-8\n",
        ),
        ("a.json", "{}\n"),
    ]);
    let output = dotfmt(root.path()).args(["--check", "a.json"]).run();
    assert!(output.success(), "{output:?}");
}

#[test]
fn a_malformed_editorconfig_is_a_configuration_error() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", "json {}\n"),
        (".editorconfig", "root = true\n\n[*]\nnot a property\n"),
        ("a.json", RAW),
    ]);
    let output = dotfmt(root.path()).arg("a.json").run();
    assert!(!output.success(), "{output:?}");
    assert!(output.stderr.contains(".editorconfig"), "{output:?}");
    assert_eq!(read(root.path(), "a.json"), RAW);
}
