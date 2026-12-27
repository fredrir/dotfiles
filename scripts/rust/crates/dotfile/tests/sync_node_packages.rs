#![cfg(unix)]
#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use testkit::{Bin, Ran, TempDir, executable, tree_pairs};

const BUN: &str = r#"#!/bin/sh
printf '%s %s\n' "$(pwd -P)" "$*" >> "$BUN_LOG"
echo 'bun install v1.0.0'
echo 'Resolving dependencies' >&2
[ -z "$BUN_FAILS" ] && exit 0
echo 'error: GET https://registry.invalid/left-pad - 404' >&2
echo 'error: left-pad@1.0.0 failed to resolve' >&2
exit 1
"#;

struct Sandbox {
    temporary: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let temporary = tree_pairs(&[
            ("repo/config/target.dotfile", "{\n}\n"),
            ("repo/scripts/node/package.json", "{}\n"),
            ("home/", ""),
            ("bin/", ""),
        ]);
        let bin = temporary.path().join("bin");
        executable(&bin.join("bun"), BUN);
        executable(&bin.join("dot-zsh"), "#!/bin/sh\n");
        Self {
            root: temporary.path().join("repo"),
            home: temporary.path().join("home"),
            temporary,
        }
    }

    fn sync(&self, arguments: &[&str], fails: &str) -> Ran {
        Bin::new(env!("CARGO_BIN_EXE_dotfile"))
            .args(["sync"])
            .args(arguments)
            .env("DOTFILE_ROOT", &self.root)
            .env("DOTFILE_REEXECED", "1")
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin",
                    self.temporary.path().join("bin").display()
                ),
            )
            .env("BUN_LOG", self.log())
            .env("BUN_FAILS", fails)
            .env("CI", "1")
            .env("TERM", "dumb")
            .run()
    }

    fn log(&self) -> PathBuf {
        self.temporary.path().join("bun.log")
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.log()).unwrap_or_default()
    }
}

#[test]
fn node_packages_are_installed_without_showing_the_output() {
    let sandbox = Sandbox::new();

    let ran = sandbox.sync(&[], "");

    assert!(ran.success(), "{}\n{}", ran.stdout, ran.stderr);
    let workspace = fs::canonicalize(sandbox.root.join("scripts/node")).unwrap();
    assert_eq!(
        sandbox.calls(),
        format!("{} install\n", workspace.display())
    );
    for output in [&ran.stdout, &ran.stderr] {
        assert!(!output.contains("bun install"), "{output}");
        assert!(!output.contains("Resolving"), "{output}");
    }
}

#[test]
fn a_failed_install_shows_the_output_and_lets_the_sync_finish() {
    let sandbox = Sandbox::new();

    let ran = sandbox.sync(&[], "1");

    assert!(ran.success(), "{}\n{}", ran.stdout, ran.stderr);
    assert!(ran.stdout.contains("Synced"), "{}", ran.stdout);
    for line in [
        "warning: bun install: error: GET https://registry.invalid/left-pad - 404\n",
        "warning: bun install: error: left-pad@1.0.0 failed to resolve\n",
        "warning: bun install: exit status: 1\n",
    ] {
        assert!(ran.stderr.contains(line), "{}", ran.stderr);
    }
}

#[test]
fn a_dry_run_or_a_machine_without_bun_installs_nothing() {
    let sandbox = Sandbox::new();

    let planned = sandbox.sync(&["--dry-run"], "");
    assert!(planned.success(), "{}", planned.stderr);

    fs::remove_file(sandbox.temporary.path().join("bin/bun")).unwrap();
    let missing = sandbox.sync(&[], "");
    assert!(missing.success(), "{}", missing.stderr);

    assert!(sandbox.calls().is_empty());
    assert!(!missing.stderr.contains("bun"), "{}", missing.stderr);
}
