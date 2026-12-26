#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Output;

use testkit::{GitSandbox, stderr, stdout};

const NOTED: &str = "// note\nlet x = 1;\n";
const PURGED: &str = "let x = 1;\n";

fn purge_in(sandbox: &GitSandbox, cwd: &Path, arguments: &[&str]) -> Output {
    sandbox
        .bin(env!("CARGO_BIN_EXE_doc-purge"), cwd)
        .env("XDG_CONFIG_HOME", sandbox.home())
        .args(arguments)
        .stdin("")
        .output()
}

fn purge(sandbox: &GitSandbox, arguments: &[&str]) -> Output {
    purge_in(sandbox, &sandbox.work(), arguments)
}

fn git(sandbox: &GitSandbox, arguments: &[&str]) -> String {
    sandbox.git(&sandbox.work(), arguments)
}

fn sample() -> GitSandbox {
    let sandbox = GitSandbox::committed();
    for name in ["clean.rs", "staged.rs", "unstaged.rs", "sub/staged.rs"] {
        sandbox.write(name, "// old\n");
    }
    sandbox.write("clean.rs", NOTED);
    git(&sandbox, &["add", "-A"]);
    git(&sandbox, &["commit", "--quiet", "-m", "sources"]);
    sandbox.write("staged.rs", NOTED);
    sandbox.write("sub/staged.rs", NOTED);
    git(&sandbox, &["add", "-A"]);
    sandbox.write("unstaged.rs", NOTED);
    sandbox.write("new/untracked.rs", NOTED);
    sandbox.write("ignored_dir/ignored.rs", NOTED);
    sandbox
}

fn assert_purged(sandbox: &GitSandbox, purged: &[&str]) {
    for name in [
        "clean.rs",
        "staged.rs",
        "sub/staged.rs",
        "unstaged.rs",
        "new/untracked.rs",
        "ignored_dir/ignored.rs",
    ] {
        let expected = if purged.contains(&name) {
            PURGED
        } else {
            NOTED
        };
        assert_eq!(sandbox.read(name), expected, "{name}");
    }
}

#[test]
fn staged_purges_only_the_staged_files_and_leaves_the_index_alone() {
    let sandbox = sample();
    let before = git(&sandbox, &["ls-files", "--stage"]);
    let output = purge(&sandbox, &["--staged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_purged(&sandbox, &["staged.rs", "sub/staged.rs"]);
    assert_eq!(git(&sandbox, &["ls-files", "--stage"]), before);
}

#[test]
fn unstaged_purges_modified_and_untracked_files() {
    let sandbox = sample();
    let output = purge(&sandbox, &["--unstaged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_purged(&sandbox, &["unstaged.rs", "new/untracked.rs"]);
}

#[test]
fn git_purges_staged_and_unstaged_files() {
    for arguments in [&["--git", "-y"][..], &["--staged", "--unstaged", "-y"][..]] {
        let sandbox = sample();
        let output = purge(&sandbox, arguments);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_purged(
            &sandbox,
            &[
                "staged.rs",
                "sub/staged.rs",
                "unstaged.rs",
                "new/untracked.rs",
            ],
        );
    }
}

#[test]
fn a_file_both_staged_and_modified_is_purged_without_being_staged() {
    let sandbox = sample();
    let edited = "// note\nlet x = 1;\nlet y = 2;\n";
    sandbox.write("staged.rs", edited);
    let output = purge(&sandbox, &["--staged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("staged.rs"), "let x = 1;\nlet y = 2;\n");
    assert_eq!(git(&sandbox, &["show", ":staged.rs"]), NOTED.trim_end());
}

#[test]
fn a_subdirectory_still_covers_the_whole_repository() {
    let sandbox = sample();
    let output = purge_in(&sandbox, &sandbox.path("sub"), &["--git", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_purged(
        &sandbox,
        &[
            "staged.rs",
            "sub/staged.rs",
            "unstaged.rs",
            "new/untracked.rs",
        ],
    );
}

#[test]
fn a_target_narrows_the_files() {
    let sandbox = sample();
    let output = purge(&sandbox, &["sub", "unstaged.rs", "--git", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_purged(&sandbox, &["sub/staged.rs", "unstaged.rs"]);
}

#[test]
fn a_target_is_read_from_its_own_repository() {
    let sandbox = sample();
    let output = purge_in(&sandbox, sandbox.home(), &["work/sub", "--staged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_purged(&sandbox, &["sub/staged.rs"]);
}

#[test]
fn a_type_filter_applies_to_the_listed_files() {
    let sandbox = sample();
    sandbox.write("a.py", "x = 1  # note\n");
    let output = purge(&sandbox, &["--git", "-y", "-t", "py"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("a.py"), "x = 1\n");
    assert_purged(&sandbox, &[]);
}

#[test]
fn a_configuration_exclude_applies_to_the_listed_files() {
    let sandbox = sample();
    sandbox.write("doc-purge.dotfile", "excluded_files {\n  staged.rs\n}\n");
    let output = purge(&sandbox, &["--git", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_purged(&sandbox, &["unstaged.rs", "new/untracked.rs"]);
}

#[test]
fn check_and_dry_report_the_listed_files_and_write_nothing() {
    let sandbox = sample();
    let output = purge(&sandbox, &["--staged", "--check"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("staged.rs"));
    assert!(!stdout(&output).contains("unstaged.rs"));
    let output = purge(&sandbox, &["--git", "--dry"]);
    assert_eq!(output.status.code(), Some(0));
    assert_purged(&sandbox, &[]);
}

#[test]
fn a_repository_without_changes_has_nothing_to_purge() {
    let sandbox = GitSandbox::committed();
    let output = purge(&sandbox, &["--git", "--check"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("nothing to purge"));
}

#[test]
fn a_repository_without_commits_lists_its_staged_files() {
    let sandbox = GitSandbox::plain();
    git(&sandbox, &["init", "--quiet", "."]);
    sandbox.write("staged.rs", NOTED);
    git(&sandbox, &["add", "-A"]);
    sandbox.write("untracked.rs", NOTED);
    let output = purge(&sandbox, &["--staged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("staged.rs"), PURGED);
    assert_eq!(sandbox.read("untracked.rs"), NOTED);
}

#[test]
fn deleted_files_are_not_listed() {
    let sandbox = sample();
    git(&sandbox, &["rm", "--quiet", "--cached", "clean.rs"]);
    std::fs::remove_file(sandbox.path("unstaged.rs")).unwrap();
    let output = purge(&sandbox, &["--staged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("clean.rs"), NOTED);
    let output = purge(&sandbox, &["--unstaged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("clean.rs"), PURGED);
}

#[test]
fn renamed_hidden_and_oddly_named_files_are_listed() {
    let sandbox = sample();
    git(&sandbox, &["mv", "clean.rs", "moved.rs"]);
    sandbox.write(".hidden/a.rs", NOTED);
    sandbox.write("with space \u{e5}.rs", NOTED);
    sandbox.write("[a]*.rs", NOTED);
    git(&sandbox, &["add", "-A"]);
    let output = purge(&sandbox, &["--staged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    for name in [
        "moved.rs",
        ".hidden/a.rs",
        "with space \u{e5}.rs",
        "[a]*.rs",
    ] {
        assert_eq!(sandbox.read(name), PURGED, "{name}");
    }
}

#[test]
fn a_vendored_file_is_left_alone_unless_it_is_the_target() {
    let sandbox = sample();
    sandbox.write("vendor/lib/a.rs", NOTED);
    let output = purge(&sandbox, &["--unstaged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("in a vendored or build directory"));
    assert_eq!(sandbox.read("vendor/lib/a.rs"), NOTED);
    let output = purge(&sandbox, &["vendor", "--unstaged", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("vendor/lib/a.rs"), PURGED);
}

#[test]
fn a_conflicted_file_is_left_alone() {
    let sandbox = GitSandbox::committed();
    git(&sandbox, &["checkout", "--quiet", "-b", "other"]);
    sandbox.write("a.rs", "// theirs\n");
    git(&sandbox, &["add", "-A"]);
    git(&sandbox, &["commit", "--quiet", "-m", "theirs"]);
    git(&sandbox, &["checkout", "--quiet", "-"]);
    sandbox.write("a.rs", "// ours\n");
    git(&sandbox, &["add", "-A"]);
    git(&sandbox, &["commit", "--quiet", "-m", "ours"]);
    let merge = sandbox
        .command("git", &sandbox.work())
        .args(["merge", "--quiet", "other"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let before = sandbox.read("a.rs");
    for flag in ["--staged", "--unstaged", "--git"] {
        let output = purge(&sandbox, &[flag, "-y"]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(stdout(&output).contains("has merge conflicts"), "{flag}");
        assert_eq!(sandbox.read("a.rs"), before, "{flag}");
    }
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_is_not_followed() {
    let sandbox = sample();
    std::os::unix::fs::symlink("clean.rs", sandbox.path("link.rs")).unwrap();
    let output = purge(&sandbox, &["--git", "-y"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(sandbox.read("clean.rs"), NOTED);
}

#[test]
fn outside_a_repository_is_an_error() {
    let sandbox = GitSandbox::plain();
    let output = purge(&sandbox, &["--staged"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("not a git repository"));
}

#[test]
fn a_missing_target_is_an_error() {
    let sandbox = sample();
    let output = purge(&sandbox, &["nope", "--git"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("no such file or directory"));
}

#[test]
fn the_git_flags_refuse_modes_that_read_no_files() {
    let sandbox = sample();
    for flag in ["--staged", "--unstaged", "--git"] {
        for other in [&["--stdin", "a.rs"][..], &["--owns"], &["--uncovered"]] {
            let output = purge(&sandbox, &[&[flag], other].concat());
            assert_eq!(output.status.code(), Some(2), "{flag} {other:?}");
            assert!(stderr(&output).contains("cannot be used with"));
        }
    }
}
