# dotfile

| Area | Source |
| --- | --- |
| Command tree, dispatch | `src/cli.rs` |
| Hosts, targets, block syntax | `src/hosts.rs`, `src/config/` |
| Atomic writes, recovery journals, path resolution | `src/fs.rs`, `src/fs/transaction.rs` |
| Repository and workstation locks | `src/lock.rs` |
| Cancellable processes, terminal ownership | `src/process.rs`, `hostkit::process` |
| SOPS, age, recipients, templates, scanning | `src/secret/` |
| Root-owned file inspection and installation | `src/system/` |
| Add/remove, adoption, Git staging | `src/manage/` |
| Palette model, validation, emitters, picker | `src/theme/` |
| Workstation checks | `src/doctor/` |
| Reconciliation and remote sync | `src/sync/`, `src/push/` |
| Host flags, age identity | `src/sync/selection.rs` |
| Toolchain discovery, build, install | `src/tooling/` |
| Docs, keybind parsers, README capture, benchmark tables | `src/docs/` |
| Package inventory | `src/artifacts/packages.rs` |
| Metadata and completion providers | `src/surface/`, `workstation::surface` |
| Authored reference text | `assets/cli-reference.json` |

| Runtime | Requirement |
| --- | --- |
| Dotfile commands | Native Rust executable |
| Encryption | External `sops`; `age-keygen` for `--using` files |
| Age identity | 1Password, `identities` in `config/key.dotfile`; sops reads it via `SOPS_AGE_KEY_CMD` |
| Shared key file | sops' default `keys.txt`, written by `dotfile sync` for other projects; never read here |
| Git operations | External `git`; literal pathspecs and bounded blob batches |
| System installation | Linux, `sudo install`, then `systemctl enable --now` for tracked presets; dry-run on macOS |
| User units | Linked `~/.config/systemd/user` units; stale → `daemon-reload`, running → `try-restart` |
| Node packages | `bun install` in `scripts/node` on every sync; silent unless it fails, then warns; skipped without `bun` |
| Daemon-owned lines | `.system`: `preserve { /destination = line prefix }`; installed line kept, no drift |
| Completion shell | Zsh |
| Remote sync | Matching native push protocol; install with `./setup.sh --commands-only` |
| `sync -p` upstream | No fetch; `git push` only when ahead, beside the peer preflight; rejection = behind |
| `sync -p` peer | Commits pushed over SSH into the peer's upstream ref; `git fetch` if that fails |
| `sync -p` peer rebase | Stash, rebase, pop; any conflict restores the peer untouched |
| `sync -p` peer prompt | Conflicting uncommitted changes only; discard = `reset --hard` + `clean -fd`; `--force`: yes |
| `sync -p` peer commits | Rebased onto incoming; a conflicting commit fails, never discarded |
| Secret stamps | `.cache/sync/secrets`: ciphertext SHA-256 + destination metadata; match skips `sops -d` |
| Bootstrap | `setup.sh` builds `dotfile`; `dotfile sync` installs everything else |
| Interrupted mutations | Recovered under the next mutation lock; ambiguous or edited paths are preserved |
| Documentation writes | Render/validate all outputs, then durable transaction; unchanged files retain timestamps |
| Documentation defaults | CLI, keybinds, packages; README and benchmarks require `--only` |
| Sysinfo colors | Native versioned palette JSON |
| Commit/push review | `i` inspect, `a` accept exact contents, `q` / Enter abort |
| Accepted findings | Local `.git/dotfile/scan-approvals.json`; path, SHA-256, pattern labels only |
| Review limits | Canary/encryption violations block; CI and unavailable terminals fail closed |

```sh
cargo build --profile commands --locked --manifest-path scripts/rust/Cargo.toml -p dotfile-cli
dotfile dev check -l rust -p dotfile-cli
```

| Contract | Coverage |
| --- | --- |
| All theme profiles and emitters | `tests/unit/theme_tests.rs`, `tests/theme_cli.rs` |
| Color expressions | `tests/unit/theme_tests.rs` |
| Picker, preview, signals | `tests/theme_cli.rs` |
| Real encryption, rotation, revocation, recovery, Git history | `tests/secret_e2e.rs` |
| Interactive review, exact staged contents, approvals, commit/push hooks | `tests/secret_scan_review.rs` |
| System ownership/modes, add/remove, doctor | `tests/system_manage_doctor.rs` |
| Preserved daemon-owned lines | `tests/unit/system/preserve_tests.rs`, `tests/system_install_process.rs` |
| Native metadata, permissions, locks | `tests/surface_native.rs` |
| Documentation checks, JSON/diff, atomicity | `tests/docs_cli.rs` |
| Keybind parsers, platform deduplication, source links | `tests/docs_keybinds.rs` |
| JSONC spans, merge decisions, ignore patterns | `tests/unit/sync/merge_tests.rs`, `tests/native_sync_core.rs` |
| Comment-preserving JSONC edits and adoption | `tests/unit/sync/adoption_tests.rs` |
| Sync UI and remote protocol | `tests/native_sync_core.rs`, `tests/sync_push.rs`, `tests/sync_*` |

```sh
dotfile docs
dotfile docs --check
dotfile docs --only keybinds --diff
dotfile docs --only cli,keybinds --check --json
dotfile docs --only readme
dotfile docs --only benchmarks
scripts/rust/target/debug/dotfile --completions zsh | zsh -n

# Install the workstation commands.
./setup.sh --commands-only
```

```sh
# Review the Git index; approvals apply to identical blobs in later pushes.
dotfile secret scan --staged --review
# Review outgoing ranges together.
dotfile secret scan --commits 'origin/main..HEAD' --review
# Forget local approvals.
rm -f "$(git rev-parse --git-path dotfile/scan-approvals.json)"
```

## Toolchain

`setup.sh` compiles `dotfile` and execs `dotfile sync`, the single entry point
for installs, updates and reconciliation. Every other command is built and
installed by `src/tooling/` as sync's first phase.

| Language | Built from | Binaries derived from | Driver |
| --- | --- | --- | --- |
| Rust | `scripts/rust` | workspace `[[bin]]` targets, else `src/main.rs` | `cargo` |
| Go | `scripts/go` | `cmd/<name>` | `go` |

| Behaviour | Value |
| --- | --- |
| Staleness | sha256 of inputs, stamped in `.cache/sync/<language>` |
| Staleness cache | `.cache/sync/<language>.inputs`, keyed by input metadata |
| Build order | all stale languages in parallel |
| Rust profile | `commands`: no LTO, incremental |
| Rust profile override | `[package.metadata.dotfile] profile = "release"` |
| Rust profiles | one Cargo invocation each, in parallel |
| Install | one `fs::transaction`; binaries and stamps commit together |
| Unchanged binary | left in place, keeps its mtime |
| Missing `cargo` | fatal |
| Missing `go` | warns, skips the Go commands |

| Invocation | Effect |
| --- | --- |
| `./setup.sh` | build `dotfile`, then `dotfile sync` |
| `dotfile sync` | install stale commands, then reconcile |
| `dotfile sync --commands-only` | install commands, stop |
| `dotfile sync --rebuild` | rebuild regardless of stamps |
| `dotfile sync archie` | reconcile as that host; saved in `config/host` |
| `dotfile sync --archie` | host spelled as a flag; same as `dotfile sync archie` |

| Host selection | Value |
| --- | --- |
| Order | argument, `SYSINFO_HOST`, `config/host`, hostname match in `config/profile.dotfile` |
| Unlisted machine | links the unnamed block only |
| Unknown name | fatal; lists the known hosts |

| `config/target.dotfile` | Applies to |
| --- | --- |
| `{ … }` | every machine |
| `<host> { … }` | that host; layered over the unnamed block |
| Package group | `linux/<name>` or the first path component; active when the host maps a path in it |
| `linux/arch/pkglist.txt`, `aurlist.txt`, `macos/Brewfile` | hosts where `linux/arch` or `macos` is active |
| Unmapped links | left in place; only links to deleted files are pruned |

| `config/requirement.dotfile` | Meaning |
| --- | --- |
| `{ … }` | every machine |
| `<profile> { … }` | hosts listing `<profile>` under `profiles { … }` in `config/profile.dotfile` |
| Unlisted profile | block is checked for syntax, never required |
| `name` | package; present in the manager's inventory or as a command of that name on `PATH` |
| `name { <manager> = <package> }` | package name per manager; the first manager the machine has wins |
| `<manager> { … }` | `brew`, `pacman`, `yay`, `apt`, `cargo`, `uv`; skipped on machines without it |
| `font { <family> = <package> }` | font family; the package is optional |
| `optional { … }` | listed by `doctor --all`, never a failure |
| Same name twice | required outranks optional; a later package name replaces an earlier one |
| Inventory | `brew list`, `pacman -Qq`; other managers are checked on `PATH` only |