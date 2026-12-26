use super::*;

const TEXT: &str = "# every machine\n{\n  shared/vim = ~/.vim\n  config/theme/bat = ~/.config/bat\n}\n\narchie {\n  linux/arch/lact/etc = /etc\n  shared/vscode = ~/.config/Code/User\n}\n\nmacie {\n  shared/vscode = ~/Library/Application Support/Code/User\n}\n";

fn parse(text: &str) -> Result<Targets, String> {
    Targets::parse(text, &["archie".to_string(), "macie".to_string()])
}

#[test]
fn groups_follow_the_unnamed_block_then_the_host() {
    let targets = parse(TEXT).unwrap();
    assert_eq!(targets.groups(None), ["shared", "config"]);
    assert_eq!(targets.groups(Some("macie")), ["shared", "config"]);
    assert_eq!(
        targets.groups(Some("archie")),
        ["shared", "config", "linux/arch"]
    );
    assert_eq!(targets.all_groups(), ["shared", "config", "linux/arch"]);
}

#[test]
fn packages_a_host_touches_are_layered_over_shared_ones() {
    let targets = parse(TEXT).unwrap();
    let archie = Some("archie");
    assert!(!targets.is_layered(archie, "shared", "shared/vim"));
    assert!(targets.is_layered(archie, "shared", "shared/vscode"));
    assert!(targets.is_layered(archie, "linux/arch", "linux/arch/lact"));
    assert!(targets.is_layered(archie, "linux/arch", "linux/arch/unmapped"));
    assert!(!targets.is_layered(None, "shared", "shared/vscode"));
}

#[test]
fn owners_name_every_host_mapping_a_path() {
    let targets = parse(TEXT).unwrap();
    assert_eq!(
        targets.owners("shared/vscode/settings.json"),
        ["archie", "macie"]
    );
    assert_eq!(targets.owners("linux/arch/lact/etc"), ["archie"]);
    assert!(targets.owners("shared/vim").is_empty());
    assert!(targets.owners("shared/vscode-insiders").is_empty());
}

#[test]
fn malformed_rules_name_their_line() {
    for (text, expected) in [
        (
            "{\n}\nmackie {\n}\n",
            "line 3: unknown host 'mackie' (config/profile.dotfile lists: archie, macie)",
        ),
        (
            "{\n  shared/vim\n}\n",
            "line 2: expected <path> = <destination>",
        ),
        (
            "{\n  ../escape = ~/x\n}\n",
            "line 2: invalid repository path: \"../escape\"",
        ),
        ("shared/vim = ~/.vim\n", "line 1: entry outside a block"),
        ("{\n", "line 1: missing } for the unnamed block"),
        (
            "archie {\n  shared {\n    shared/vim = ~/.vim\n  }\n}\n",
            "line 2: archie takes no nested block: shared",
        ),
    ] {
        assert_eq!(parse(text).unwrap_err(), expected);
    }
}

#[test]
fn inserted_rules_land_in_their_block() {
    let rule = Rule::new("shared/new", "~/.new");
    let shared = insert(TEXT, None, &rule).unwrap();
    assert!(shared.contains("  config/theme/bat = ~/.config/bat\n  shared/new = ~/.new\n}\n"));
    let macie = insert(TEXT, Some("macie"), &rule).unwrap();
    assert!(macie.ends_with("Code/User\n  shared/new = ~/.new\n}\n"));
    assert_eq!(remove(&macie, "shared/new").unwrap(), TEXT);
}

#[test]
fn inserting_creates_or_expands_a_missing_block_and_keeps_the_final_newline_style() {
    let rule = Rule::new("a/b", "~/b");
    assert_eq!(insert("", None, &rule).unwrap(), "{\n  a/b = ~/b\n}\n");
    assert_eq!(
        insert("{\n}", Some("macie"), &rule).unwrap(),
        "{\n}\n\nmacie {\n  a/b = ~/b\n}"
    );
    assert_eq!(
        insert("macie {}\n", Some("macie"), &rule).unwrap(),
        "macie {\n  a/b = ~/b\n}\n"
    );
}

#[test]
fn removal_drops_a_path_and_everything_below_it_from_every_block() {
    let text = "{\n  a/b = ~/b\n  a/bc = ~/bc\n}\n\nmacie {\n  a/b/c = ~/c\n}\n";
    assert_eq!(
        remove(text, "a/b").unwrap(),
        "{\n  a/bc = ~/bc\n}\n\nmacie {\n}\n"
    );
}
