#![forbid(unsafe_code)]

use std::fs;

use dotfile_cli::context::Context;
use dotfile_cli::lock::SyncLock;
use testkit::{TempDir, tree, tree_pairs};

#[test]
fn concurrent_runs_are_refused_and_release_restores_access() {
    let directory = TempDir::new().unwrap();
    let first = SyncLock::acquire(directory.path()).unwrap();
    assert!(SyncLock::acquire(directory.path()).is_err());
    drop(first);
    assert!(SyncLock::acquire(directory.path()).is_ok());
}

#[test]
fn stale_owner_is_replaced() {
    let directory = tree(&["sync.lock=999999\n"]);
    assert!(SyncLock::acquire(directory.path()).is_ok());
}

#[cfg(unix)]
#[test]
fn invalid_owner_pids_do_not_probe_process_groups() {
    for owner in ["0", "4294967295"] {
        let directory = tree(&[&format!("sync.lock={owner}\n")]);
        assert!(SyncLock::acquire(directory.path()).is_ok());
    }
}

#[test]
fn legacy_state_moves_into_the_cache_directory() {
    let temporary = tree_pairs(&[
        ("repo/config/sync.lock", "11\n"),
        ("repo/config/setup.lock", "22\n"),
        ("repo/config/sync/go", "go-digest\n"),
        ("repo/config/sync/secrets", "{}"),
        ("home/.config/", ""),
    ]);
    let root = temporary.path().join("repo");
    let home = temporary.path().join("home");
    let context = Context::new(
        root.clone(),
        home.clone(),
        root.join("config"),
        home.join(".config"),
    )
    .unwrap();
    let state = root.join(".cache/sync");
    assert_eq!(context.sync_state_dir(), state);
    assert_eq!(fs::read_to_string(state.join("sync.lock")).unwrap(), "11\n");
    assert_eq!(
        fs::read_to_string(state.join("setup.lock")).unwrap(),
        "22\n"
    );
    assert_eq!(fs::read_to_string(state.join("go")).unwrap(), "go-digest\n");
    assert_eq!(fs::read_to_string(state.join("secrets")).unwrap(), "{}");
    assert!(!root.join("config/sync").exists());
    assert!(!root.join("config/sync.lock").exists());
    assert!(!root.join("config/setup.lock").exists());
}
