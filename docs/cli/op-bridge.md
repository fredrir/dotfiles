# op-bridge

## Commands

<!-- cli:commands:start -->
| Command            | Description                                                                                         |
| ------------------ | --------------------------------------------------------------------------------------------------- |
| `op-bridge`        | Serves 1Password reads to archie and macie from macie, by vault tier.                               |
| `op-bridge daemon` | Serves reads until stopped; launchd runs it on macie, systemd on archie.                            |
| `op-bridge reload` | Clears both daemons' memory and refetches every `Dev` reference on macie; run after rotating a key. |
| `op-bridge setup`  | Installs the signed `~/Applications/op-bridge.app` on macie and restarts its launchd agent.         |
| `op-bridge op`     | Runs as `op`: reads go to the daemon, everything else to the real `op`.                             |
<!-- cli:commands:end -->

## Flags

<!-- cli:flags:start -->
| Flag                     | Description                                                                                               |
| ------------------------ | --------------------------------------------------------------------------------------------------------- |
| `--vault <VAULT>`        | Selects a vault served without Touch ID once fetched; repeat for more. Defaults to `Dev`.                 |
| `--prompt-vault <VAULT>` | Selects a vault that needs Touch ID per reference; repeat for more.                                       |
| `--identity <NAME>`      | Selects the code signing identity by any unique part of its name. Defaults to `Developer ID Application`. |
| `-n`, `--dry-run`        | Shows the missing setup steps without applying them.                                                      |
| `-h`, `--help`           | Shows help for the selected command and exits.                                                            |
| `--completions <SHELL>`  | Prints a shell completion script for the named shell and exits.                                           |
| `-V`, `--version`        | Prints the version and exits.                                                                             |
<!-- cli:flags:end -->

## Path

```
archie                                          macie
op read op://Dev/…                              op-bridge.app (launchd)
  └─ ~/.local/bin/op                            ├─ tier by vault
      └─ op-bridge.sock (systemd)               │
          ├─ Dev, kept: from memory             │
          └─ op-bridge-tunnel.sock ═ssh -R═════ broker.sock
                                                ├─ Secure: op signout, then 1Password's Touch ID
op read op://Dev/… (macie) ─────────────────────┤
                                                └─ op read (1Password app)
```

## Tiers

| Name | `Dev` (`--vault`) | `Secure` (`--prompt-vault`) |
| --- | --- | --- |
| 1Password Touch ID | first fetch after startup or wake | per reference |
| Held on macie | until macie sleeps | 4 h after last use, or until macie sleeps |
| Held on archie | until its daemon stops, e.g. a reboot | never |
| Callers | archie and macie | archie and macie |
| Refill | macie, with the first fetch after startup or wake | never |

| Name | Value |
| --- | --- |
| Configured | macie: `config/op-bridge/macie/com.fredrir.op-bridge.plist`; archie: `config/op-bridge/archie/op-bridge.service` |
| Sleep | wall clock more than 30 s ahead of the monotonic clock |
| Refill list | `~/.local/state/op-bridge/known.json`; references only, never values |
| Refill prompt | none; rides the session the first fetch unlocked |
| `Secure` prompt | `op signout --all` before each fetch; signout failed, nothing fetched |
| Kept on archie | answered without asking macie; no Touch ID after a wake |
| Rotated key | `op-bridge reload` on either host; clears both |
| Reload, other host unreachable | this host reloaded; exit 1 |
| Reload, daemon unreachable | exit 3; nothing cached |
| Tunnel | `ssh archie`, its own connection; retried every 10 s |
| `-R` | archie `$XDG_RUNTIME_DIR/op-bridge-tunnel.sock` → macie `~/.local/state/op-bridge/broker.sock` |
| `-L` | macie `~/.local/state/op-bridge/archie.sock` → archie `$XDG_RUNTIME_DIR/op-bridge.sock`; reloads only |
| Log | reference and outcome, never the value |

## `op`

`~/.local/bin/op` on both hosts, ahead of the real `op` in `PATH`.

| Call | Goes to |
| --- | --- |
| `op read [-n] op://Dev/…`, daemon up | the daemon |
| `Secure` declined or failed | error, exit 1 |
| `op` failed on macie, vault not served, macie unreachable and nothing kept | the real `op`, reason on stderr |
| daemon down, any other command | the real `op` |

| Env | Default |
| --- | --- |
| `OP_BRIDGE_SOCKET` | macie: `~/.local/state/op-bridge/broker.sock`; archie: `${XDG_RUNTIME_DIR:-/run/user/$UID}/op-bridge.sock` |
| `OP_BRIDGE_OP` | macie: `/opt/homebrew/bin/op`; archie: `/usr/bin/op` |
| `XDG_STATE_HOME` | `~/.local/state` |

Macie unreachable and nothing kept on archie, e.g. after an archie reboot; sign in on archie before starting pi, which cannot prompt:

```console
$ op account add          # once
$ eval $(op signin)
```

## pi

`auth.json` commands run once per pi process; `models.json` commands run on every request.

```json
{
  "deepseek": { "type": "api_key", "key": "!op read op://Dev/deepseek/credential" }
}
```

| Name | Value |
| --- | --- |
| File | `~/.pi/agent/auth.json` on both hosts |
| Custom providers | move `apiKey` from `models.json` to an `auth.json` entry |
| Timeout | 10 s; a missed prompt leaves the key unset until pi restarts |
| `pi -p` from agents | silent for `Dev` while macie is awake, or once archie keeps it |
| `openai-codex` | OAuth; pi rewrites it, stays in `auth.json` |

## Setup

Once on macie after `dotfile sync`, and again after a rebuild:

```console
$ op-bridge setup --dry-run
$ op-bridge setup
```

| Step | Value |
| --- | --- |
| App | `~/Applications/op-bridge.app`, `com.fredrir.op-bridge`, signed with `--identity` |
| Daemon | `~/Library/LaunchAgents/com.fredrir.op-bridge.plist`, runs the app's executable |
| Permission | Privacy & Security → Files & Folders → op-bridge → Data shared by 1Password |
| Why signed | the permission follows the signing team and bundle ID; an ad-hoc build loses it on rebuild |

Once on archie after `dotfile sync`; `restart` after a rebuild:

```console
$ systemctl --user enable --now op-bridge
```

## Operations

| Name | Value |
| --- | --- |
| Restart | macie: `launchctl kickstart -k gui/$(id -u)/com.fredrir.op-bridge`; archie: `systemctl --user restart op-bridge`, clears its memory |
| Log | macie: `~/Library/Logs/op-bridge.log`; archie: `journalctl --user -u op-bridge` |
| Tunnel up | `test -S "$XDG_RUNTIME_DIR/op-bridge-tunnel.sock"` on archie |