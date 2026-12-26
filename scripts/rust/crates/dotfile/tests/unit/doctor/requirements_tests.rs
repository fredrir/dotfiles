use super::*;

const SOURCE: &str = "\
{
  git
  python {
    brew = python3
    pacman = python
  }
  optional {
    wezterm
    gh {
      pacman = github-cli
    }
  }
}

home {
  wezterm
  gh
}

arch-linux {
  pacman {
    openssh
    font {
      Noto Sans = noto-fonts
      Bare Family
    }
    optional {
      memtester
    }
  }
  yay {
    fan2go-git
  }
  cargo {
    kondo
  }
}

macie {
  brew {
    mosh
    font {
      Noto Sans = font-noto-sans
    }
  }
}
";

fn found(profiles: &[&str], native: Option<Manager>) -> Vec<String> {
    let profiles: Vec<String> = profiles.iter().map(|name| name.to_string()).collect();
    resolve(SOURCE, &profiles, native)
        .unwrap()
        .into_iter()
        .map(|requirement| {
            format!(
                "{}{}{} <- {}:{}",
                if requirement.kind == Kind::Font {
                    "font "
                } else {
                    ""
                },
                requirement.name,
                if requirement.optional { "?" } else { "" },
                requirement.manager.map_or("none", Manager::program),
                requirement.package,
            )
        })
        .collect()
}

#[test]
fn an_unlisted_machine_gets_only_the_unnamed_block() {
    assert_eq!(
        found(&[], Some(Manager::Pacman)),
        [
            "gh? <- pacman:github-cli",
            "git <- pacman:git",
            "python <- pacman:python",
            "wezterm? <- pacman:wezterm",
        ]
    );
}

#[test]
fn profiles_add_their_blocks_and_a_required_entry_outranks_an_optional_one() {
    assert_eq!(
        found(&["macie", "home"], Some(Manager::Brew)),
        [
            "gh <- brew:gh",
            "git <- brew:git",
            "mosh <- brew:mosh",
            "python <- brew:python3",
            "wezterm <- brew:wezterm",
            "font Noto Sans <- brew:font-noto-sans",
        ]
    );
}

#[test]
fn a_later_bare_entry_keeps_the_package_an_earlier_one_named() {
    assert_eq!(
        found(&["home"], Some(Manager::Pacman))[0],
        "gh <- pacman:github-cli"
    );
}

#[test]
fn manager_blocks_apply_only_where_the_machine_has_that_manager() {
    assert_eq!(
        found(&["arch-linux"], Some(Manager::Pacman)),
        [
            "fan2go-git <- yay:fan2go-git",
            "gh? <- pacman:github-cli",
            "git <- pacman:git",
            "kondo <- cargo:kondo",
            "memtester? <- pacman:memtester",
            "openssh <- pacman:openssh",
            "python <- pacman:python",
            "wezterm? <- pacman:wezterm",
            "font Bare Family <- pacman:",
            "font Noto Sans <- pacman:noto-fonts",
        ]
    );
    assert_eq!(
        found(&["arch-linux"], Some(Manager::Brew)),
        [
            "gh? <- brew:gh",
            "git <- brew:git",
            "kondo <- cargo:kondo",
            "python <- brew:python3",
            "wezterm? <- brew:wezterm",
        ]
    );
    assert_eq!(
        found(&["arch-linux"], None),
        [
            "gh? <- none:gh",
            "git <- none:git",
            "kondo <- cargo:kondo",
            "python <- none:python",
            "wezterm? <- none:wezterm",
        ]
    );
}

#[test]
fn a_mapping_takes_the_first_manager_the_machine_has() {
    let text = "{\n  wezterm {\n    brew = wezterm\n    yay = wezterm-nightly-bin\n    cargo = wezterm-cli\n  }\n}\n";
    for (native, expected) in [
        (Some(Manager::Brew), (Some(Manager::Brew), "wezterm")),
        (
            Some(Manager::Pacman),
            (Some(Manager::Aur), "wezterm-nightly-bin"),
        ),
        (Some(Manager::Apt), (Some(Manager::Cargo), "wezterm-cli")),
    ] {
        let requirement = resolve(text, &[], native).unwrap().remove(0);
        assert_eq!(
            (requirement.manager, requirement.package.as_str()),
            expected
        );
    }
}

#[test]
fn every_block_is_checked_even_when_this_machine_skips_it() {
    for (text, expected) in [
        (
            "optional {\n  git\n}\n",
            "line 1: 'optional' needs an enclosing { } or <profile> { } block",
        ),
        (
            "pacman {\n  git\n}\n",
            "line 1: 'pacman' needs an enclosing { } or <profile> { } block",
        ),
        ("two words {\n}\n", "line 1: invalid profile name: two words"),
        (
            "other {\n  ssh = openssh\n}\n",
            "line 2: a package is a bare name; to rename it per manager write ssh { <manager> = <package> }",
        ),
        ("other {\n  ?gh\n}\n", "line 2: invalid package name: ?gh"),
        (
            "other {\n  font Noto Sans\n}\n",
            "line 2: invalid package name: font Noto Sans",
        ),
        (
            "other {\n  font {\n    Noto Sans = noto fonts\n  }\n}\n",
            "line 3: invalid package name: noto fonts",
        ),
        (
            "other {\n  font {\n    = noto-fonts\n  }\n}\n",
            "line 3: expected a key before =",
        ),
        (
            "other {\n  pacmn {\n    git\n  }\n}\n",
            "line 3: expected <manager> = <package> inside 'pacmn'",
        ),
        (
            "other {\n  python {\n    aur = python\n  }\n}\n",
            "line 3: expected <manager> = <package> inside 'python'",
        ),
        (
            "other {\n  python {\n    brew {\n    }\n  }\n}\n",
            "line 3: expected <manager> = <package> inside 'python'",
        ),
        (
            "other {\n  brew {\n    python {\n      brew = python3\n    }\n  }\n}\n",
            "line 3: 'python' maps managers to packages, so it cannot sit inside a manager block",
        ),
        ("other {\n  git\n", "line 1: missing } for other"),
    ] {
        assert_eq!(
            resolve(text, &[], Some(Manager::Brew)).unwrap_err(),
            expected,
            "{text:?}"
        );
    }
}

#[test]
fn the_tracked_file_resolves_for_every_tracked_host() {
    let text = include_str!("../../../../../../../config/requirement.dotfile");
    let hosts = sysinfo::inventory::parse_hosts(include_str!(
        "../../../../../../../config/profile.dotfile"
    ))
    .unwrap();
    for host in hosts {
        for native in [Manager::Brew, Manager::Pacman, Manager::Apt] {
            if let Err(error) = resolve(text, &host.profiles, Some(native)) {
                panic!("{} with {}: {error}", host.name, native.program());
            }
        }
    }
}
