#![cfg(unix)]
#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

use testkit::{Bin, Ran, TempDir, executable, tree_pairs};

struct Sandbox {
    temporary: TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let temporary = tree_pairs(&[
            (
                "repo/config/profile.dotfile",
                "archie {\n  hostname = archie\n}\n\nmacie {\n  hostname = macie\n}\n",
            ),
            (
                "repo/config/target.dotfile",
                "{\n  shared/git = ~/.config/git\n  zebra/editor = ~/.config/editor\n}\n\n\
                 archie {\n  config/units/archie = ~/.config/units\n}\n\n\
                 macie {\n  config/units/macie = ~/.config/agents\n  apple/editor = ~/.config/editor\n}\n",
            ),
            ("repo/shared/git/config", "shared\n"),
            ("repo/zebra/editor/rc", "shared\n"),
            ("repo/apple/editor/rc", "macie\n"),
            ("repo/config/units/archie/a.service", "archie\n"),
            ("repo/config/units/macie/a.plist", "macie\n"),
            ("home/.config/", ""),
            ("bin/", ""),
        ]);
        let root = temporary.path().join("repo");
        let home = temporary.path().join("home");
        executable(&temporary.path().join("bin/dot-zsh"), "#!/bin/sh\n");
        Self {
            temporary,
            root,
            home,
        }
    }

    fn sync(&self, hostname: &str, arguments: &[&str]) -> Ran {
        Bin::new(env!("CARGO_BIN_EXE_dotfile"))
            .arg("link")
            .args(arguments)
            .env("DOTFILE_ROOT", &self.root)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("HOSTNAME", hostname)
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin",
                    self.temporary.path().join("bin").display()
                ),
            )
            .env("CI", "1")
            .env_remove("SYSINFO_HOST")
            .env_remove("SYSINFO_CONFIG")
            .run()
    }

    fn live(&self, relative: &str) -> Option<String> {
        fs::read_to_string(self.home.join(".config").join(relative)).ok()
    }

    fn pin(&self) -> Option<String> {
        fs::read_to_string(self.root.join("config/host")).ok()
    }

    fn links(&self) -> [Option<String>; 4] {
        [
            "git/config",
            "editor/rc",
            "units/a.service",
            "agents/a.plist",
        ]
        .map(|path| self.live(path))
    }
}

fn some(value: &str) -> Option<String> {
    Some(format!("{value}\n"))
}

fn is_link(path: &Path) -> bool {
    path.ancestors().any(Path::is_symlink)
}

#[test]
fn each_host_links_the_unnamed_block_and_its_own() {
    for (host, expected) in [
        (
            "archie",
            [some("shared"), some("shared"), some("archie"), None],
        ),
        (
            "macie",
            [some("shared"), some("macie"), None, some("macie")],
        ),
    ] {
        let sandbox = Sandbox::new();
        sandbox.sync("elsewhere", &[host]);
        assert_eq!(sandbox.links(), expected, "{host}");
        assert_eq!(sandbox.pin(), some(host));
        assert!(is_link(&sandbox.home.join(".config/git/config")));
    }
}

#[test]
fn a_saved_host_outlives_a_hostname_change() {
    let sandbox = Sandbox::new();
    sandbox.sync("elsewhere", &["archie"]);
    fs::remove_dir_all(sandbox.home.join(".config")).unwrap();
    fs::create_dir(sandbox.home.join(".config")).unwrap();
    sandbox.sync("renamed", &[]);
    assert_eq!(sandbox.live("units/a.service"), some("archie"));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_listed_hostname_selects_the_host() {
    let sandbox = Sandbox::new();
    sandbox.sync("archie.local", &[]);
    assert_eq!(sandbox.live("units/a.service"), some("archie"));
    assert_eq!(sandbox.pin(), some("archie"));
}

#[test]
fn an_unlisted_machine_links_only_the_unnamed_block() {
    let sandbox = Sandbox::new();
    fs::write(
        sandbox.root.join("config/profile.dotfile"),
        "archie {\n  hostname = not-this-machine\n}\n",
    )
    .unwrap();
    let targets = sandbox.root.join("config/target.dotfile");
    let text = fs::read_to_string(&targets).unwrap();
    fs::write(&targets, &text[..text.find("macie {").unwrap()]).unwrap();
    sandbox.sync("elsewhere", &[]);
    assert_eq!(
        sandbox.links(),
        [some("shared"), some("shared"), None, None]
    );
    assert_eq!(sandbox.pin(), None);
}

#[test]
fn unknown_hosts_fail_before_anything_is_linked() {
    let sandbox = Sandbox::new();
    let unknown = sandbox.sync("elsewhere", &["ubuntu"]);
    assert_eq!(unknown.code(), Some(1));
    assert!(
        unknown
            .stderr
            .contains("unknown host 'ubuntu' (config/profile.dotfile lists: archie, macie)"),
        "{}",
        unknown.stderr
    );
    fs::write(sandbox.root.join("config/host"), "retired\n").unwrap();
    let pinned = sandbox.sync("archie", &[]);
    assert_eq!(pinned.code(), Some(1));
    assert!(pinned.stderr.contains("config/host"), "{}", pinned.stderr);
    assert_eq!(sandbox.links(), [None, None, None, None]);
}

#[test]
fn a_dry_run_saves_nothing() {
    let sandbox = Sandbox::new();
    sandbox.sync("elsewhere", &["archie", "--dry-run"]);
    assert_eq!(sandbox.links(), [None, None, None, None]);
    assert_eq!(sandbox.pin(), None);
}

#[test]
fn state_from_the_retired_profiles_is_discarded() {
    let sandbox = Sandbox::new();
    for name in ["profile", "overrides"] {
        fs::write(sandbox.root.join("config").join(name), "macos\n").unwrap();
    }
    sandbox.sync("elsewhere", &["macie"]);
    assert!(!sandbox.root.join("config/profile").exists());
    assert!(!sandbox.root.join("config/overrides").exists());
}

#[test]
fn an_explicit_host_is_this_machine_for_the_whole_run() {
    let sandbox = Sandbox::new();
    let mut context = dotfile_cli::context::Context::new(
        sandbox.root.clone(),
        sandbox.home.clone(),
        sandbox.root.join("config"),
        sandbox.home.join(".config"),
    )
    .unwrap();
    for host in ["archie", "macie"] {
        let selected = dotfile_cli::hosts::select(&mut context, Some(host)).unwrap();
        assert_eq!(selected.as_deref(), Some(host));
        assert_eq!(dotfile_cli::hosts::this(&context).as_deref(), Some(host));
    }
}
