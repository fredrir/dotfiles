#![cfg(unix)]
#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use testkit::{Bin, TempDir, executable};

struct Fixture {
    temporary: TempDir,
    root: PathBuf,
    home: PathBuf,
    bin: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let temporary = TempDir::new().unwrap();
        let root = temporary.path().join("repo");
        let home = temporary.path().join("home");
        let bin = temporary.path().join("bin");
        for path in [
            root.join("config"),
            root.join("shared"),
            home.join(".config"),
            bin.clone(),
        ] {
            fs::create_dir_all(path).unwrap();
        }
        fs::write(
            root.join("config/target.dotfile"),
            "{\n  shared = ~/.config\n}\n",
        )
        .unwrap();
        assert!(
            Command::new("git")
                .arg("init")
                .arg("-q")
                .arg(&root)
                .status()
                .unwrap()
                .success()
        );
        Self {
            temporary,
            root,
            home,
            bin,
        }
    }
    fn write(&self, relative: &str, value: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }
    fn host(&self, name: &str, targets: &str) {
        self.write(
            "config/profile.dotfile",
            &format!("{name} {{\n  hostname = {name}\n}}\n"),
        );
        self.write("config/host", &format!("{name}\n"));
        self.write("config/target.dotfile", targets);
    }
    fn targets(&self) -> String {
        fs::read_to_string(self.root.join("config/target.dotfile")).unwrap()
    }
    fn command(&self) -> Bin {
        Bin::new(env!("CARGO_BIN_EXE_dotfile"))
            .env("DOTFILE_ROOT", &self.root)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.bin.display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("SHELL", "/bin/zsh")
            .env_remove("USER")
            .env_remove("SYSINFO_HOST")
            .env_remove("HWTUNE_HOST")
            .env_remove("SYSINFO_CONFIG")
            .env(
                "HWTUNE_BENCHMARKS",
                self.temporary.path().join("benchmarks"),
            )
            .current_dir(&self.root)
            .plain()
    }
    fn system(&self, text: &str) -> PathBuf {
        let target = self.temporary.path().join("etc");
        fs::create_dir_all(&target).unwrap();
        self.write("shared/service/.system", "");
        self.write("shared/service/etc/service.conf", text);
        self.write(
            "config/target.dotfile",
            &format!("{{\n  shared/service/etc = {}\n}}\n", target.display()),
        );
        target
    }
}

#[test]
fn system_dry_run_does_not_write_destinations_or_plaintext_staging_files() {
    let fixture = Fixture::new();
    let target = fixture.system("setting=true\n");
    let temp = fixture.temporary.path().join("private-tmp");
    fs::create_dir(&temp).unwrap();
    let result = fixture
        .command()
        .args(["system", "install", "--dry-run"])
        .env("TMPDIR", &temp)
        .run();
    assert_eq!(result.code(), Some(0), "{}", result.stderr);
    assert!(result.stdout.contains("sudo install -D -o root -g root"));
    assert!(!target.join("service.conf").exists());
    assert_eq!(fs::read_dir(temp).unwrap().count(), 0);
    assert!(!fixture.root.join(".cache/sync/sync.lock").exists());
}

#[test]
fn system_preflight_refuses_all_writes_when_one_template_is_unresolved() {
    let fixture = Fixture::new();
    let target = fixture.system("setting=true\n");
    fixture.write(
        "shared/service/etc/private.conf.tmpl",
        "password={{ absent }}\n",
    );
    let result = fixture.command().args(["system", "install", "-n"]).run();
    assert_eq!(result.code(), Some(1));
    assert!(result.stdout.contains("unresolved"), "{}", result.stdout);
    assert!(!target.join("service.conf").exists());
}

#[test]
fn system_private_diff_redacts_both_versions() {
    let fixture = Fixture::new();
    let target = fixture.system("setting=true\n");
    fixture.write("shared/service/etc/private.conf.tmpl", "secret-new-value\n");
    fs::write(target.join("private.conf"), "secret-old-value\n").unwrap();
    let result = fixture
        .command()
        .args(["system", "diff", "private.conf"])
        .run();
    assert_eq!(result.code(), Some(0), "{}", result.stderr);
    assert!(result.stdout.contains("private rendered content differs"));
    assert!(!result.stdout.contains("secret-new-value"));
    assert!(!result.stdout.contains("secret-old-value"));
}

#[test]
fn system_rejects_home_targets_and_symlink_aliases() {
    let fixture = Fixture::new();
    fixture.system("setting=true\n");
    let alias = fixture.temporary.path().join("alias");
    std::os::unix::fs::symlink(&fixture.home, &alias).unwrap();
    fixture.write(
        "config/target.dotfile",
        &format!("{{\n  shared/service/etc = {}\n}}\n", alias.display()),
    );
    let result = fixture.command().args(["system", "status"]).run();
    assert_eq!(result.code(), Some(1));
    assert!(result.stdout.contains("under $HOME"));
}

#[test]
fn system_add_validates_repository_components_before_copying() {
    let fixture = Fixture::new();
    let target = fixture.system("setting=true\n");
    let source = target.join("outside");
    fs::write(&source, "outside").unwrap();
    let result = fixture
        .command()
        .args(["system", "add"])
        .arg(&source)
        .args(["--pkg", "../../escape", "--group", "shared"])
        .run();
    assert_eq!(result.code(), Some(1));
    assert_eq!(fs::read_to_string(source).unwrap(), "outside");
    assert!(!fixture.temporary.path().join("escape").exists());
}

#[test]
fn add_then_remove_preserves_content_and_stages_only_relevant_paths() {
    let fixture = Fixture::new();
    let source = fixture.home.join(".config/widget/config.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, "a=1\n").unwrap();
    fixture.write("unrelated", "not staged");
    let added = fixture.command().arg("add").arg(&source).run();
    assert_eq!(added.code(), Some(0), "{}", added.stderr);
    assert!(source.is_symlink());
    assert_eq!(fs::read_to_string(&source).unwrap(), "a=1\n");
    let removed = fixture.command().args(["remove", "shared/widget"]).run();
    assert_eq!(removed.code(), Some(0), "{}", removed.stderr);
    assert!(!source.is_symlink());
    assert_eq!(fs::read_to_string(&source).unwrap(), "a=1\n");
    assert!(!fixture.root.join("shared/widget").exists());
    let output = Command::new("git")
        .arg("-C")
        .arg(&fixture.root)
        .args(["diff", "--cached", "--name-only"])
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|path| path == "unrelated")
    );
}

#[test]
fn add_rollback_restores_original_config_and_git_index_on_staging_failure() {
    let fixture = Fixture::new();
    let source = fixture.home.join(".config/widget.conf");
    fs::write(&source, "original\n").unwrap();
    fixture.write("kept", "already staged");
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&fixture.root)
            .args(["add", "kept"])
            .status()
            .unwrap()
            .success()
    );
    let index = fs::read(fixture.root.join(".git/index")).unwrap();
    executable(
        &fixture.bin.join("git"),
        "#!/bin/sh\nif [ \"$3\" = rev-parse ]; then printf '.git/index\\n'; exit 0; fi\nprintf 'failed deliberately\\n' >&2\nexit 72\n",
    );
    let result = fixture.command().arg("add").arg(&source).run();
    assert_eq!(result.code(), Some(1));
    assert!(result.stderr.contains("staging failed"));
    assert!(!source.is_symlink());
    assert_eq!(fs::read_to_string(&source).unwrap(), "original\n");
    assert!(!fixture.root.join("shared/widget").exists());
    assert_eq!(fs::read(fixture.root.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read_to_string(fixture.root.join("config/target.dotfile")).unwrap(),
        "{\n  shared = ~/.config\n}\n"
    );
}

#[test]
fn remove_preserves_foreign_live_edits_and_unfolds_managed_parent() {
    let fixture = Fixture::new();
    fixture.write("shared/widget/a", "repo-a");
    fixture.write("shared/widget/b", "repo-b");
    let live = fixture.home.join(".config/widget");
    std::os::unix::fs::symlink(fixture.root.join("shared/widget"), &live).unwrap();
    let result = fixture.command().args(["remove", "shared/widget/a"]).run();
    assert_eq!(result.code(), Some(0), "{}", result.stderr);
    assert!(live.is_dir());
    assert!(!live.is_symlink());
    assert!(!live.join("a").is_symlink());
    assert!(live.join("b").is_symlink());
    assert_eq!(fs::read_to_string(live.join("a")).unwrap(), "repo-a");
    fs::remove_file(live.join("b")).unwrap();
    fs::write(live.join("b"), "live-edit").unwrap();
    let result = fixture.command().args(["remove", "shared/widget/b"]).run();
    assert_eq!(result.code(), Some(0), "{}", result.stderr);
    assert_eq!(fs::read_to_string(live.join("b")).unwrap(), "live-edit");
}

#[test]
fn doctor_caches_package_inventory_and_reports_nothing_missing() {
    let fixture = Fixture::new();
    fixture.write("linux/arch/pkglist.txt", "one\non-path\n");
    fixture.write("linux/arch/aurlist.txt", "two\n");
    fixture.host(
        "archie",
        "{\n  shared = ~/.config\n}\n\narchie {\n  linux/arch = ~/.config\n}\n",
    );
    executable(&fixture.bin.join("on-path"), "#!/bin/sh\n");
    let log = fixture.temporary.path().join("pacman-calls");
    executable(
        &fixture.bin.join("pacman"),
        "#!/bin/sh\nprintf 'call\\n' >> \"$PROBE_LOG\"\nprintf 'one\\ntwo\\n'\n",
    );
    let result = fixture
        .command()
        .args(["doctor"])
        .env("PROBE_LOG", &log)
        .run();
    assert_eq!(
        result.code(),
        Some(0),
        "{}\n{}",
        result.stdout,
        result.stderr
    );
    assert_eq!(fs::read_to_string(log).unwrap(), "call\n");
    assert_eq!(result.stdout, "nothing missing\n\n");
}

#[test]
fn doctor_requires_the_unnamed_block_and_the_profiles_this_host_lists() {
    let fixture = Fixture::new();
    fixture.host("fixture", "{\n  shared = ~/.config\n}\n");
    fixture.write(
        "config/profile.dotfile",
        "fixture {\n  hostname = fixture\n\n  profiles {\n    home\n  }\n}\n",
    );
    fixture.write(
        "config/requirement.dotfile",
        "{\n  on-path\n  brew {\n    listed-pkg\n  }\n  pacman {\n    listed-pkg\n  }\n  optional {\n    extra-pkg\n  }\n}\n\nhome {\n  needed-pkg\n}\n\nelsewhere {\n  foreign-pkg\n}\n",
    );
    executable(&fixture.bin.join("on-path"), "#!/bin/sh\n");
    let log = fixture.temporary.path().join("manager-calls");
    for manager in ["brew", "pacman"] {
        executable(
            &fixture.bin.join(manager),
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$PROBE_LOG\"\nprintf 'listed-pkg\\n'\n",
        );
    }
    let result = fixture
        .command()
        .arg("doctor")
        .env("PROBE_LOG", &log)
        .run();
    assert_eq!(
        result.code(),
        Some(1),
        "{}\n{}",
        result.stdout,
        result.stderr
    );
    assert!(result.stdout.contains("  needed-pkg\n"), "{}", result.stdout);
    for absent in ["on-path", "listed-pkg", "extra-pkg", "foreign-pkg"] {
        assert!(!result.stdout.contains(absent), "{}", result.stdout);
    }
    if cfg!(target_os = "macos") {
        assert_eq!(
            fs::read_to_string(&log).unwrap(),
            "list --formula -1\nlist --cask -1\n"
        );
    }
    let all = fixture
        .command()
        .args(["doctor", "--all"])
        .env("PROBE_LOG", &log)
        .run();
    assert!(all.stdout.contains("  extra-pkg"), "{}", all.stdout);
    assert!(!all.stdout.contains("foreign-pkg"), "{}", all.stdout);
}

#[test]
fn doctor_names_the_line_of_an_entry_in_the_retired_syntax() {
    let fixture = Fixture::new();
    fixture.write(
        "config/requirement.dotfile",
        "{\n  git\n}\n\nunused {\n  ssh = openssh\n}\n",
    );
    let result = fixture.command().arg("doctor").run();
    assert_ne!(result.code(), Some(0));
    assert!(
        result
            .stderr
            .contains("config/requirement.dotfile: line 6: a package is a bare name"),
        "{}",
        result.stderr
    );
}

#[test]
fn doctor_reads_saved_benchmark_host() {
    let fixture = Fixture::new();
    fixture.host("fixture-host", "");
    hwtune::bench::store::Store::new(fixture.temporary.path().join("benchmarks"))
        .save_run(&hwtune::bench::record::Run {
            host: "fixture-host".into(),
            run_id: "run".into(),
            grade: "clean".into(),
            started: "2000-01-01T00:00:00Z".into(),
            ..Default::default()
        })
        .unwrap();
    let result = fixture.command().arg("doctor").run();
    assert_eq!(result.code(), Some(1));
    assert!(result.stdout.contains("last clean run was"));
}

#[test]
fn doctor_uses_hwtune_host_for_benchmark_history() {
    let fixture = Fixture::new();
    fixture.host("inventory-host", "");
    hwtune::bench::store::Store::new(fixture.temporary.path().join("benchmarks"))
        .save_run(&hwtune::bench::record::Run {
            host: "benchmark-host".into(),
            run_id: "run".into(),
            grade: "clean".into(),
            started: "2000-01-01T00:00:00Z".into(),
            ..Default::default()
        })
        .unwrap();
    let result = fixture
        .command()
        .arg("doctor")
        .env("HWTUNE_HOST", "benchmark-host")
        .env("SYSINFO_HOST", "inventory-host")
        .run();
    assert_eq!(result.code(), Some(1));
    assert!(result.stdout.contains("last clean run was"));
    assert!(!result.stdout.contains("no runs recorded"));
}

#[test]
fn add_maps_shared_files_for_everyone_and_the_rest_to_this_host() {
    let fixture = Fixture::new();
    fixture.host("archie", "{\n}\n\narchie {\n}\n");
    executable(&fixture.bin.join("dot-zsh"), "#!/bin/sh\n");
    for (path, arguments) in [
        (".config/widget/config.toml", vec!["--shared"]),
        (".config/widget/extra.toml", vec!["--shared"]),
        (".config/gadget/config.toml", vec!["--arch"]),
        (".profile", vec!["--arch", "--pkg", "shell"]),
    ] {
        let source = fixture.home.join(path);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "a=1\n").unwrap();
        let added = fixture
            .command()
            .arg("add")
            .arg(&source)
            .args(arguments)
            .run();
        assert!(added.success(), "{path}: {}", added.stderr);
    }
    assert_eq!(
        fixture.targets(),
        "{\n  shared/widget = ~/.config/widget\n}\n\narchie {\n  linux/arch/gadget = ~/.config/gadget\n  linux/arch/shell/.profile = ~/.profile\n}\n"
    );
    let synced = fixture
        .command()
        .args(["link", "--dry-run"])
        .env("CI", "1")
        .run();
    assert!(synced.success(), "{}", synced.stderr);
    let removed = fixture
        .command()
        .args(["remove", "linux/arch/gadget"])
        .run();
    assert!(removed.success(), "{}", removed.stderr);
    assert!(!fixture.targets().contains("gadget"));
}

#[test]
fn add_into_an_existing_package_maps_only_the_added_file() {
    let fixture = Fixture::new();
    fixture.write("shared/tools/ruff.toml", "a=1\n");
    fixture.write("shared/tools/unlinked.toml", "a=1\n");
    fixture.write(
        "config/target.dotfile",
        "{\n  shared/tools/ruff.toml = ~/.config/ruff/ruff.toml\n}\n",
    );
    let source = fixture.home.join(".config/taplo/taplo.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, "a=1\n").unwrap();
    let added = fixture
        .command()
        .arg("add")
        .arg(&source)
        .args(["--pkg", "tools"])
        .run();
    assert!(added.success(), "{}", added.stderr);
    assert_eq!(
        fixture.targets(),
        "{\n  shared/tools/ruff.toml = ~/.config/ruff/ruff.toml\n  shared/tools/taplo.toml = ~/.config/taplo/taplo.toml\n}\n"
    );
}

#[test]
fn an_unlisted_machine_cannot_add_host_files() {
    let fixture = Fixture::new();
    let source = fixture.home.join(".config/widget/config.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(&source, "a=1\n").unwrap();
    let before = fixture.targets();
    let added = fixture
        .command()
        .arg("add")
        .arg(&source)
        .arg("--arch")
        .run();
    assert_eq!(added.code(), Some(1));
    assert!(added.stderr.contains("not in config/profile.dotfile"));
    assert_eq!(fixture.targets(), before);
    assert!(!source.is_symlink());
}

#[test]
fn another_hosts_files_cannot_be_removed_from_this_one() {
    let fixture = Fixture::new();
    fixture.write("linux/arch/widget/a", "a");
    fixture.host("macie", "");
    fixture.write("config/profile.dotfile", "macie {\n}\n\narchie {\n}\n");
    fixture.write(
        "config/target.dotfile",
        "archie {\n  linux/arch/widget = ~/.config/widget\n}\n",
    );
    let removed = fixture
        .command()
        .args(["remove", "linux/arch/widget"])
        .run();
    assert_eq!(removed.code(), Some(1));
    assert!(
        removed
            .stderr
            .contains("linux/arch/widget belongs to archie, not this machine"),
        "{}",
        removed.stderr
    );
    assert!(fixture.root.join("linux/arch/widget/a").exists());
}

#[test]
fn symlinked_targets_cannot_redirect_transaction_writes() {
    let fixture = Fixture::new();
    let source = fixture.home.join(".config/widget.conf");
    fs::write(&source, "original\n").unwrap();
    let victim = fixture.temporary.path().join("victim");
    fs::write(&victim, "{\n}\n").unwrap();
    let targets = fixture.root.join("config/target.dotfile");
    fs::remove_file(&targets).unwrap();
    std::os::unix::fs::symlink(&victim, &targets).unwrap();
    let result = fixture.command().arg("add").arg(&source).run();
    assert_eq!(result.code(), Some(1));
    assert_eq!(fs::read_to_string(&victim).unwrap(), "{\n}\n");
    assert_eq!(fs::read_to_string(&source).unwrap(), "original\n");
    assert!(!source.is_symlink());
    assert!(targets.is_symlink());
    assert!(!fixture.root.join("shared/widget").exists());
}

#[test]
fn system_status_detects_mode_and_owner_drift() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let fixture = Fixture::new();
    let target = fixture.system("setting=true\n").join("service.conf");
    fs::write(&target, "setting=true\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o666)).unwrap();
    let result = fixture.command().args(["system", "status"]).run();
    assert_eq!(result.code(), Some(1));
    assert!(result.stdout.contains("mode 0666, want 0644"));
    if fs::metadata(&target).unwrap().uid() != 0 {
        assert!(result.stdout.contains("want root:root"));
    }
}

#[test]
fn failed_remove_staging_restores_folded_link_and_repository() {
    let fixture = Fixture::new();
    fixture.write("shared/widget/a", "original");
    let live = fixture.home.join(".config/widget");
    std::os::unix::fs::symlink(fixture.root.join("shared/widget"), &live).unwrap();
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(&fixture.root)
            .args(["add", "shared/widget/a"])
            .status()
            .unwrap()
            .success()
    );
    let index = fs::read(fixture.root.join(".git/index")).unwrap();
    let real_git = Command::new("/bin/sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    executable(
        &fixture.bin.join("git"),
        "#!/bin/sh\ncase \" $* \" in *' add '*) printf 'denied\\n' >&2; exit 71;; esac\nexec \"$REAL_GIT\" \"$@\"\n",
    );
    let result = fixture
        .command()
        .args(["remove", "shared/widget/a"])
        .env(
            "REAL_GIT",
            String::from_utf8(real_git.stdout).unwrap().trim(),
        )
        .run();
    assert_eq!(result.code(), Some(1));
    assert!(live.is_symlink());
    assert_eq!(fs::read_to_string(live.join("a")).unwrap(), "original");
    assert_eq!(fs::read(fixture.root.join(".git/index")).unwrap(), index);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_root_install_applies_ownership_modes_and_is_idempotent() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if !Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|output| output.stdout == b"0\n")
    {
        eprintln!("actual privileged install requires the disposable root test container");
        return;
    }
    if !Command::new("sudo")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        eprintln!("actual privileged install requires sudo in the disposable test container");
        return;
    }
    let fixture = Fixture::new();
    let target = fixture.system("setting=true\n");
    fixture.write("shared/service/etc/private.conf.tmpl", "private-example\n");
    fixture.write("shared/service/etc/script", "#!/bin/sh\nexit 0\n");
    fs::set_permissions(
        fixture.root.join("shared/service/etc/script"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let result = fixture.command().args(["system", "install", "--yes"]).run();
    assert_eq!(
        result.code(),
        Some(0),
        "{}\n{}",
        result.stdout,
        result.stderr
    );
    for (name, mode) in [
        ("service.conf", 0o644),
        ("private.conf", 0o600),
        ("script", 0o755),
    ] {
        let metadata = fs::metadata(target.join(name)).unwrap();
        assert_eq!(metadata.mode() & 0o7777, mode);
        assert_eq!((metadata.uid(), metadata.gid()), (0, 0));
    }
    let modified = fs::metadata(target.join("service.conf"))
        .unwrap()
        .modified()
        .unwrap();
    let status = fixture.command().args(["system", "status"]).run();
    assert_eq!(status.code(), Some(0), "{}", status.stdout);
    assert!(status.stdout.contains("3 current"));
    let again = fixture.command().args(["system", "install", "--yes"]).run();
    assert_eq!(again.code(), Some(0));
    assert!(again.stdout.contains("nothing to install"));
    assert_eq!(
        fs::metadata(target.join("service.conf"))
            .unwrap()
            .modified()
            .unwrap(),
        modified
    );
}
