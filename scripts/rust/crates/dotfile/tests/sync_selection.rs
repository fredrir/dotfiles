#![forbid(unsafe_code)]

use std::ffi::OsString;

use dotfile_cli::sync::selection::normalize;

fn normalized(arguments: &[&str]) -> Vec<String> {
    normalize(arguments.iter().map(OsString::from).collect())
        .into_iter()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_host_spelled_as_a_flag_becomes_the_positional() {
    assert_eq!(normalized(&["--macie"]), ["macie"]);
    assert_eq!(normalized(&["--archie", "-n"]), ["archie", "-n"]);
}

#[test]
fn every_real_sync_flag_survives() {
    let flags = [
        "--dry-run",
        "--force",
        "--resolve",
        "--push",
        "--to",
        "--verbose",
        "--commands-only",
        "--rebuild",
        "--help",
        "--version",
    ];
    for flag in flags {
        assert_eq!(normalized(&[flag]), [flag], "{flag} was read as a host");
    }
}

#[test]
fn values_and_short_flags_are_untouched() {
    assert_eq!(
        normalized(&["--to", "archie", "-n", "-v"]),
        ["--to", "archie", "-n", "-v"]
    );
    assert_eq!(normalized(&["--resolve=live"]), ["--resolve=live"]);
}

#[test]
fn the_old_separator_is_accepted_and_dropped() {
    assert_eq!(normalized(&["--macie", "--", "-n"]), ["macie", "-n"]);
}
