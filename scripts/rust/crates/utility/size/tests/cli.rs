#![forbid(unsafe_code)]

use testkit::{Bin, stderr, stdout};

#[test]
fn completions_are_available() {
    let output = Bin::new(env!("CARGO_BIN_EXE_size"))
        .args(["--completions", "zsh"])
        .output();
    assert!(output.status.success());
    assert!(stdout(&output).contains("#compdef size"));
}

#[test]
fn help_describes_this_tool() {
    let output = Bin::new(env!("CARGO_BIN_EXE_size")).arg("--help").output();
    assert!(stdout(&output).starts_with("Sizes and line counts for files and directories"));
}

#[test]
fn a_missing_target_fails() {
    let output = Bin::new(env!("CARGO_BIN_EXE_size"))
        .arg("definitely-not-here")
        .output();
    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("no such file or directory"));
}

#[test]
fn limit_zero_is_rejected() {
    let output = Bin::new(env!("CARGO_BIN_EXE_size"))
        .args(["-R", "-L", "0"])
        .output();
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("depth must be at least 1"));
}

#[cfg(unix)]
#[test]
fn root_symlinks_are_followed() {
    let root = tempfile::tempdir().unwrap();
    let real_dir = root.path().join("real");
    std::fs::create_dir(&real_dir).unwrap();
    std::fs::write(real_dir.join("file.txt"), "one\ntwo\n").unwrap();

    let dir_link = root.path().join("dir-link");
    std::os::unix::fs::symlink(&real_dir, &dir_link).unwrap();

    let scalar = Bin::new(env!("CARGO_BIN_EXE_size"))
        .args(["-A"])
        .arg(&dir_link)
        .output();
    assert!(scalar.status.success());
    assert_eq!(stdout(&scalar).trim(), "8 B");

    let listed = Bin::new(env!("CARGO_BIN_EXE_size"))
        .args(["-r", "-A"])
        .arg(&dir_link)
        .output();
    assert!(listed.status.success());
    assert!(stdout(&listed).contains("file.txt"));

    let file_link = root.path().join("file-link");
    std::os::unix::fs::symlink(real_dir.join("file.txt"), &file_link).unwrap();
    let lines = Bin::new(env!("CARGO_BIN_EXE_size"))
        .args(["-l"])
        .arg(&file_link)
        .output();
    assert!(lines.status.success());
    assert_eq!(stdout(&lines).trim(), "2");
}

#[cfg(unix)]
#[test]
fn unreadable_entries_exit_one_with_warning() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let locked = root.path().join("secret");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("a.txt"), "hello\n").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

    let output = Bin::new(env!("CARGO_BIN_EXE_size"))
        .arg(root.path())
        .output();

    let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("could not be read"));
}

#[cfg(unix)]
mod on_a_terminal {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use testkit::Bin;
    use testkit::pty::{open_pty, read_available, stdio};

    fn listing_on_a_pty(directory: &Path, variables: &[(&str, &str)]) -> Vec<u8> {
        let (master, slave, _) = open_pty(24, 80);
        let (input, output, errors) = stdio(&slave);
        let mut child = Bin::new(env!("CARGO_BIN_EXE_size"))
            .arg("-r")
            .arg(directory)
            .env_remove("NO_COLOR")
            .env_remove("CLICOLOR")
            .env_remove("EZA_COLORS")
            .env_remove("LS_COLORS")
            .env("TERM", "xterm-256color")
            .envs(variables.iter().copied())
            .stdio(input, output, errors)
            .spawn();
        drop(slave);

        let mut captured = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            read_available(&master, &mut captured, 100);
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                panic!("the listing did not finish before the deadline");
            }
        };
        read_available(&master, &mut captured, 0);
        assert!(status.success(), "{:?}", String::from_utf8_lossy(&captured));
        captured
    }

    fn painted(output: &[u8]) -> bool {
        output.windows(2).any(|window| window == b"\x1b[")
    }

    #[test]
    fn a_terminal_is_painted_unless_the_environment_refuses() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.txt"), "one\ntwo\n").unwrap();

        let plain = listing_on_a_pty(root.path(), &[]);
        assert!(painted(&plain), "{:?}", String::from_utf8_lossy(&plain));

        let refused = listing_on_a_pty(root.path(), &[("CLICOLOR", "0")]);
        assert!(
            !painted(&refused),
            "{:?}",
            String::from_utf8_lossy(&refused)
        );

        let dumb = listing_on_a_pty(root.path(), &[("TERM", "dumb")]);
        assert!(!painted(&dumb), "{:?}", String::from_utf8_lossy(&dumb));
    }

    #[test]
    fn file_colors_prefer_eza_and_overlay_ls_colors() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(root.path().join("b.rs"), "fn main() {}\n").unwrap();

        for (variables, expected) in [
            (
                vec![("EZA_COLORS", "*.txt=01;35"), ("LS_COLORS", "*.txt=01;34")],
                "01;35",
            ),
            (
                vec![("EZA_COLORS", ""), ("LS_COLORS", "*.txt=38;2;10;20;30")],
                "38;2;10;20;30",
            ),
            (vec![("LS_COLORS", "*.txt=38;5;123")], "38;5;123"),
        ] {
            let output = listing_on_a_pty(root.path(), &variables);
            let text = String::from_utf8_lossy(&output);
            assert!(
                text.contains(&format!("\x1b[{expected}m\u{f15c} a.txt\x1b[0m")),
                "{text:?}"
            );
        }

        // EZA_COLORS overlays LS_COLORS rather than wiping unrelated extensions.
        let overlaid = listing_on_a_pty(
            root.path(),
            &[("LS_COLORS", "*.rs=01;31"), ("EZA_COLORS", "*.txt=01;35")],
        );
        let text = String::from_utf8_lossy(&overlaid);
        assert!(
            text.contains("\x1b[01;35m\u{f15c} a.txt\x1b[0m"),
            "{text:?}"
        );
        assert!(text.contains("\x1b[01;31m\u{e68b} b.rs\x1b[0m"), "{text:?}");

        let output = listing_on_a_pty(
            root.path(),
            &[("EZA_COLORS", "*.txt=01;35"), ("NO_COLOR", "1")],
        );
        assert!(!painted(&output), "{:?}", String::from_utf8_lossy(&output));
    }
}
