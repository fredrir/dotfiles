#![forbid(unsafe_code)]

mod common;

use common::dotfmt;
use std::fs;
use std::path::Path;
use testkit::tree_pairs;

const CONFIG: &str = "json {}\n";
const RAW: &str = "{\"a\":1}";
const FORMATTED: &str = "{\n  \"a\": 1\n}\n";

fn assert_formatted(root: &Path, formatted: &[&str], untouched: &[&str]) {
    for path in formatted {
        assert_eq!(
            fs::read_to_string(root.join(path)).unwrap(),
            FORMATTED,
            "{path}"
        );
    }
    for path in untouched {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), RAW, "{path}");
    }
}

fn owned(root: &Path, args: &[&str], paths: &[&str]) -> String {
    let input: String = paths.iter().map(|path| format!("{path}\0")).collect();
    let output = dotfmt(root).arg("--owns").args(args).stdin(&input).run();
    assert!(output.success(), "{output:?}");
    output.stdout.replace('\0', "\n")
}

#[test]
fn repository_ignore_sources_exclude_discovered_files() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        (".git/HEAD", "ref: refs/heads/main\n"),
        (".git/info/exclude", "excluded/\n"),
        (".config/git/ignore", "*.global.json\n"),
        (
            ".gitignore",
            "secret.json\ngen/\n*.local.json\n!keep.local.json\n",
        ),
        ("sub/.gitignore", "nested/\n"),
        ("secret.json", RAW),
        ("gen/out.json", RAW),
        ("x.local.json", RAW),
        ("keep.local.json", RAW),
        ("x.global.json", RAW),
        ("excluded/e.json", RAW),
        ("sub/nested/n.json", RAW),
        ("sub/keep.json", RAW),
        ("keep.json", RAW),
    ]);
    let output = dotfmt(root.path()).arg(".").run();
    assert!(output.success(), "{output:?}");
    assert_formatted(
        root.path(),
        &["keep.json", "keep.local.json", "sub/keep.json"],
        &[
            "secret.json",
            "gen/out.json",
            "x.local.json",
            "x.global.json",
            "excluded/e.json",
            "sub/nested/n.json",
        ],
    );
}

#[test]
fn explicit_paths_explain_and_owns_follow_gitignore() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        (".git/HEAD", "ref: refs/heads/main\n"),
        (".gitignore", "secret.json\ngen/\n"),
        ("secret.json", RAW),
        ("gen/out.json", RAW),
        ("keep.json", RAW),
    ]);
    let output = dotfmt(root.path())
        .args(["secret.json", "gen", "gen/out.json"])
        .run();
    assert!(output.success(), "{output:?}");
    assert_formatted(root.path(), &[], &["secret.json", "gen/out.json"]);

    let output = dotfmt(root.path()).args(["--explain", "secret.json"]).run();
    assert!(output.success(), "{output:?}");
    assert!(output.stdout.contains("skipped  excluded"), "{output:?}");

    let output = dotfmt(root.path())
        .args(["--explain", "gen/new.json"])
        .run();
    assert!(output.success(), "{output:?}");
    assert!(output.stdout.contains("skipped  excluded"), "{output:?}");

    assert_eq!(
        owned(
            root.path(),
            &[],
            &["secret.json", "gen/out.json", "gen/new.json", "keep.json"]
        ),
        "keep.json\n"
    );
}

#[test]
fn no_ignore_includes_ignored_files_but_keeps_skipped_directories() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        (".git/HEAD", "ref: refs/heads/main\n"),
        (".gitignore", "secret.json\n"),
        (".prettierignore", "pretty.json\n"),
        ("secret.json", RAW),
        ("pretty.json", RAW),
        ("node_modules/pkg/a.json", RAW),
    ]);
    assert_eq!(
        owned(
            root.path(),
            &["--no-ignore"],
            &["secret.json", "pretty.json", "node_modules/pkg/a.json"]
        ),
        "secret.json\npretty.json\n"
    );
    let output = dotfmt(root.path())
        .args(["--no-ignore", "--explain", "secret.json"])
        .run();
    assert!(output.success(), "{output:?}");
    assert!(output.stdout.contains("language json"), "{output:?}");

    let output = dotfmt(root.path()).args(["--no-ignore", "."]).run();
    assert!(output.success(), "{output:?}");
    assert_formatted(
        root.path(),
        &["secret.json", "pretty.json"],
        &["node_modules/pkg/a.json"],
    );
}

#[test]
fn gitignore_outside_a_repository_is_not_applied() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        (".gitignore", "a.json\n"),
        ("a.json", RAW),
    ]);
    let output = dotfmt(root.path()).arg(".").run();
    assert!(output.success(), "{output:?}");
    assert_formatted(root.path(), &["a.json"], &[]);
}

#[test]
fn ignore_files_above_the_repository_root_do_not_apply() {
    let outer = tree_pairs(&[
        (".prettierignore", "*.json\nproject/\n"),
        (".gitignore", "*.json\n"),
        ("project/dotfmt.dotfile", CONFIG),
        ("project/.git/HEAD", "ref: refs/heads/main\n"),
        ("project/a.json", RAW),
    ]);
    let root = outer.path().join("project");
    let output = dotfmt(&root).arg(".").run();
    assert!(output.success(), "{output:?}");
    assert_formatted(&root, &["a.json"], &[]);
}

#[test]
fn a_nested_negation_overrides_its_parent_unless_the_directory_is_ignored() {
    let root = tree_pairs(&[
        ("dotfmt.dotfile", CONFIG),
        (".git/HEAD", "ref: refs/heads/main\n"),
        (".prettierignore", "*.json\n!dotfmt.dotfile\n"),
        ("nested/.prettierignore", "!keep.json\n"),
        ("nested/keep.json", RAW),
        ("nested/skip.json", RAW),
        (".gitignore", "gen/\n"),
        ("gen/.gitignore", "!*.json\n"),
        ("gen/out.json", RAW),
    ]);
    let output = dotfmt(root.path()).arg(".").run();
    assert!(output.success(), "{output:?}");
    assert_formatted(
        root.path(),
        &["nested/keep.json"],
        &["nested/skip.json", "gen/out.json"],
    );
    assert_eq!(
        owned(
            root.path(),
            &[],
            &["nested/keep.json", "nested/skip.json", "gen/out.json"]
        ),
        "nested/keep.json\n"
    );
}

#[test]
fn a_linked_worktree_reads_the_common_exclude_file() {
    let outer = tree_pairs(&[
        ("main/.git/HEAD", "ref: refs/heads/main\n"),
        ("main/.git/info/exclude", "excluded.json\n"),
        ("main/.git/worktrees/tree/commondir", "../..\n"),
        ("tree/.git", "gitdir: ../main/.git/worktrees/tree\n"),
        ("tree/dotfmt.dotfile", CONFIG),
        ("tree/excluded.json", RAW),
        ("tree/keep.json", RAW),
    ]);
    let root = outer.path().join("tree");
    let output = dotfmt(&root).arg(".").run();
    assert!(output.success(), "{output:?}");
    assert_formatted(&root, &["keep.json"], &["excluded.json"]);
}

#[cfg(unix)]
#[test]
fn a_path_through_a_symlink_uses_the_repository_it_resolves_into() {
    let outer = tree_pairs(&[
        ("repo/dotfmt.dotfile", CONFIG),
        ("repo/.git/HEAD", "ref: refs/heads/main\n"),
        ("repo/.gitignore", "sub/secret.json\n"),
        ("repo/sub/secret.json", RAW),
        ("repo/sub/keep.json", RAW),
        ("elsewhere/dotfmt.dotfile", CONFIG),
    ]);
    let elsewhere = outer.path().join("elsewhere");
    std::os::unix::fs::symlink(outer.path().join("repo/sub"), elsewhere.join("link")).unwrap();
    let output = dotfmt(&elsewhere)
        .args(["link/secret.json", "link/keep.json"])
        .run();
    assert!(output.success(), "{output:?}");
    let repo = outer.path().join("repo");
    assert_formatted(&repo, &["sub/keep.json"], &["sub/secret.json"]);
}
