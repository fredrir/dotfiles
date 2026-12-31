## dot-term mux: macie ⇄ archie

Both machines run a `dot-term-mux-server`. Each dials the other over mutual TLS
on the cable, direct Wi-Fi, regular LAN, or Tailscale route, in that order. No
SSH is involved in the mux path; the LAN route borrows only the
`home-lan-connect` resolver.

Peer-facing port is 8443 on both hosts. A column that differs from its bind is
reached through `socat`.

## Host switching

| Name | Value |
| --- | --- |
| `attach_mux archie`, `attach_mux macie` | Fresh shell replaces the invoking split; sibling panes and existing sessions remain |
| `attach_mux` | Fresh shell on the GUI computer's peer |
| `Primary+.` | Toggle the invoking split: local → peer; remote → GUI computer |
| `CMD+OPT+d` / `CTRL+ALT+d` | Toggle the invoking split: elsewhere → darkie; darkie → GUI computer |
| Working directory | Archie/Macie/Darkie attach and host toggle mirror `~/…`; outside home, try the same absolute path; unavailable directory falls back to `~/` with a notice |
| `attach_mux <ssh-host>` | SSH session replaces the invoking split; see [SSH domains](#ssh-domains) |
| `attach_mux --adopt [host]` | Selector: `__detached` tabs and the host's unowned panes; picked one opens as a tab |
| `CMD+SHIFT+a` / `CTRL+SHIFT+a` | `attach_mux --adopt` for the peer |
| Request | Shell emits `ATTACH_MUX`; GUI resolves its localmux pane ID, replies via pane input |
| TLS layouts | `local_pane_layout=true`; localmux owns tabs/splits, remote tabs are adopted only |
| Backing tabs | Remote workspace `__backing:<origin>`; hidden from the remote's GUI |
| Orphans | First attach after a localmux restart moves them into `__detached` |
| `attach_mux <GUI computer>` | Fresh shell in localmux's `local` domain |
| Failure | Source pane stays open; shell prints the error (exit 1); picker/keybind: DotTerm log |
| Timeout | 15s per `dot-term cli` call; shell waits 60s for the GUI's reply |
| Prerequisite | Updated DotTerm GUI, CLI and localmux server; reload shell definitions |
| `dot-term-restart` | GUI always; each mux only when its dot-term `mux_digest` changed |
| `dot-term-restart -d` | `git pull --ff-only` dot-term on macie and archie, deploy both, then restart |
| `dot-term-restart -m` | Restart muxes regardless |
| Running digest | macie: `~/.local/state/dot-term/mux-digest` from `dot-term-mux-serve`; archie: `/proc/<pid>/exe` |
| Localmux restart | Detached; log: `~/Library/Logs/dot-term-restart.log`; failure: macOS notification |
| Mux restart | `[Y/n]` prompt naming the machines; terminates their local sessions; remote shells return as orphans |
| macOS Local Network | Allow `dot-term-mux-server` per DotTerm update; else cable/LAN: `No route to host` |

| Route | macie `tls_servers` | macie peer-facing | archie `tls_servers` | archie peer-facing |
| --- | --- | --- | --- | --- |
| cable | 127.0.0.1:8443 | 10.77.77.1:8443 | 10.77.77.2:8443 | 10.77.77.2:8443 |
| wifi | 127.0.0.1:8444 | 10.77.78.1:8443 | 10.77.78.2:8443 | 10.77.78.2:8443 |
| lan | 127.0.0.1:8446 | `<macie-lan>`:8443 | 127.0.0.1:8446 | `<archie-lan>`:8443 |
| tailscale | 127.0.0.1:8445 | 100.75.71.79:8443 | 100.124.205.100:8443 | 100.124.205.100:8443 |

| Route | `tls_clients` name | macie `remote_address` | archie `remote_address` |
| --- | --- | --- | --- |
| cable | `<peer>-cable` | 10.77.77.2:8443 | 10.77.77.1:8443 |
| wifi | `<peer>-wifi` | 10.77.78.2:8443 | 10.77.78.1:8443 |
| lan | `<peer>-lan` | 127.0.0.1:8447 | 127.0.0.1:8447 |
| tailscale | `<peer>-tailscale` | 100.124.205.100:8443 | 100.75.71.79:8443 |

## SSH domains

| Name | Value |
| --- | --- |
| DotTerm mux | `ssh-mux.lua` hosts; unix domain via `ssh -T <host> dot-term cli proxy` |
| Transport | OpenSSH: `~/.ssh/config`, ControlMaster, ProxyCommand |
| Remote | DotTerm at the host's `dot_term` path; its mux server starts on demand |
| Requires | `wezterm.mux.local_pane_layout_domains` containing `unix` (dot-term) |
| Disconnect | ssh drop closes the local panes; shells keep running in the remote mux |
| Plain SSH | every other literal `Host` in `~/.ssh/config`; `multiplexing = "None"` |
| Excluded | `macie`, `archie`; they attach over TLS |
| `dotfiles` | `ssh-mux.lua` host with this repository; proxy names `localmux`'s socket, attach mirrors `~/…` |
| Resolution | DotTerm's SSH client at connect time; `Match exec` is unsupported there |
| `Include` | relative to `~/.ssh`; DotTerm does not expand `~` |
| ProxyCommand | runs with localmux's `PATH`; the launchd job prepends `/opt/homebrew/bin` |
| New host | restart localmux; reloading the config does not register new domains |

```console
$ attach_mux ntnu
$ attach_mux darkie
$ attach_mux fredrir-04
```

### darkie

One-way: macie reaches darkie, darkie reaches nothing.

| Name | Value |
| --- | --- |
| Transport | `ssh -T darkie env WEZTERM_UNIX_SOCKET=… dot-term cli --prefer-mux --no-auto-start proxy` over Tailscale; no port is opened for the mux |
| Withheld | SSH private key, mTLS certificate, age identity; none is issued to darkie |
| `hosts.lua` | `darkie` has no `target` and no routes: no `tls_servers`, `tls_clients` or SSH mux domains |
| Mux | `dot-term-mux.service` on `localmux.sock`; `cli` connects before it reads the config, so the proxy names that socket |
| Without a login session | `sudo loginctl enable-linger darkie` |
| Restart | `systemctl --user restart dot-term-mux`; terminates the shells on darkie |
| Clipboard | copy is OSC 52; `dclip -o` needs the certificate darkie does not have, so paste from the GUI |

## The LAN route

Both LAN addresses are DHCP, so neither is a literal in `hosts.lua`, and
`tls_clients` accepts no proxy command. Both ends are relayed instead.

| Name | Value |
| --- | --- |
| Resolver | `~/dotfiles/scripts/shell/home-lan-connect --resolve <peer>.local` |
| Cache | `~/.local/state/home-lan-connect/<peer>.local`; fresh for 1 minute |
| Refresh | both relays run `--refresh` every poll; stale or missing → mDNS |
| Accepted | both ends inside 192.168.50.0/24 |
| mDNS scope | avahi denies `macie0`, `macie1` and `archie0`; see [ssh.md](ssh.md) |
| Server relay | `<own-lan>:8443` → `127.0.0.1:8446`, `range=<peer-lan>/32` |
| Client relay | `127.0.0.1:8447` → `<peer-lan>:8443`, sourced from `<own-lan>` |
| Restart | relay exits when the resolved pair moves; launchd or systemd restarts |

The subnet filter is what stops `archie.local` advertised on `archie-direct`
from masquerading as the regular LAN. `range=` is defence in depth. Mutual TLS
is the control that rejects a stranger: a client with no `CN=fredrir`
certificate is dropped with TLS alert 40 before any mux traffic.

## Connection information

Remote mux panes carry a validated `HWIRE_SESSION` environment stamp with the
origin host, destination host, selected route, and TLS marker. That lets
`hwire -i` describe the actual pane rather than whichever route is preferred
now:

```console
$ hwire -i
CABLE - TLS                                                      macie --> archie
```

`WEZTERM_HOSTNAME` is only the hostname of the process environment; whether it
is empty or set cannot identify the mux domain or prove which route carried the
connection. `hwire` therefore accepts only the validated session stamp as TLS
evidence. `hwire -iv` shows that evidence and the selected domain.

Attached shells start under `env -i`; `attach-mux.lua` restores only:

| Env | Value |
| --- | --- |
| `HOME` | destination home |
| `TERM` | `xterm-256color` |
| `COLORTERM` | `truecolor` |
| `PATH` | `/usr/local/bin:/usr/bin:/bin` |
| `HWIRE_SESSION` | validated route stamp |

`COLORTERM=truecolor` is required: without it `ui-theme` detects `Ansi256` and
the `ui_indexed` fallback paints `#1c1c1c` instead of `#15152b`.

## dclip

Clipboard for attached remote shells: OSC 52 reaches the GUI computer's
clipboard on copy, but DotTerm ignores OSC 52 reads. `dclip serve` on both
hosts answers `dclip -o` over the same mutual TLS certificates and routes as
the mux. Peer-facing port is 8453.

| Route | macie `dclip serve` | macie peer-facing | archie `dclip serve` | archie peer-facing |
| --- | --- | --- | --- | --- |
| cable | 127.0.0.1:8453 | 10.77.77.1:8453 | 10.77.77.2:8453 | 10.77.77.2:8453 |
| wifi | 127.0.0.1:8454 | 10.77.78.1:8453 | 10.77.78.2:8453 | 10.77.78.2:8453 |
| lan | 127.0.0.1:8457 | `<macie-lan>`:8453 | 127.0.0.1:8457 | `<archie-lan>`:8453 |
| tailscale | 127.0.0.1:8456 | 100.75.71.79:8453 | 100.124.205.100:8453 | 100.124.205.100:8453 |

| Name | Value |
| --- | --- |
| LAN dial | `127.0.0.1:8458` → `<peer-lan>:8453`, sourced from `<own-lan>` |
| Relays | `dot-term-mux-route`, as for the mux |
| Logs | macie: `~/Library/Logs/dclip*.log`; archie: `journalctl --user -u dclip` |
| Restart | `launchctl kickstart -k gui/$(id -u)/com.fredrir.dclip`, `systemctl --user restart dclip` |
| nvim | `utils/clipboard.lua`, same modes as `dclip`; non-native copy is nvim's OSC 52 plus `~/.cache/nvim/clipboard` |
| nvim paste | ssh and no clipboard: the cache; mux: the cache within 1 s of a yank, else `dclip -o` |
| dot-git | Copy selected paths and commit hashes with `dclip` |

```
config/dclip/macie/com.fredrir.dclip.plist
config/dclip/macie/com.fredrir.dclip-route.{cable,wifi,lan,tailscale}.plist
config/dclip/macie/com.fredrir.dclip-dial.lan.plist
config/dclip/archie/dclip.service
config/dclip/archie/dclip-route-lan.service
config/dclip/archie/dclip-dial-lan.service
scripts/rust/crates/dclip/
```

## Why the two halves differ

`dot-term-mux-server` binds every `tls_servers` entry at startup and exits if any
one of them fails, so fixed entries would mean the server refuses to start
whenever an interface is down — which is most of the time, since the cable comes
and goes and `archie-direct` is only up on demand.

| Host | How the binds survive an absent address |
| --- | --- |
| archie | `net.ipv4.ip_nonlocal_bind=1` — binds the real cable/wifi/tailscale anyway |
| macie | binds loopback **ports**; one `socat` per route exposes the address |

The LAN route is loopback on both halves: its address is DHCP, so there is no
literal to bind even with `ip_nonlocal_bind`.

## Certificates

| Check | Reads | Needs |
| --- | --- | --- |
| server verifying its peer | client cert Subject CN | `CN=fredrir` (`$USER`) |
| client verifying the server | server cert SAN | `DNS:<hostname>` |

```
mtls ca                  # macie only, once -- the key was destroyed after signing,
                         # so re-issuing anything means a new CA on both hosts (~10 min)
mtls csr                 # on each host; its key leaves it only sops-encrypted
mtls issue <host> <csr>  # on macie, against the CSR it sent
mtls install             # on each host
mtls doctor              # both hosts, any time
mtls doctor --probe 10.77.77.2:8443 --peer-name archie
lsof -nP -iTCP -sTCP:LISTEN | grep 844          # exactly the intended addresses
```

| Name | Value |
| --- | --- |
| Live | `~/.local/share/dot-term/mtls/{ca,cert,private_key}.pem` |
| Encrypted | `linux/arch/dot-term-mtls/`, `macos/dot-term-mtls/` |
| Restored by | `./setup.sh` / `dotfile sync`, through `op` |
| Age identity | 1Password; `identities` in `config/key.dotfile` |
| CA key | offline; needed only to re-issue |
| Leaves expire | 2036-09-19 |

After a re-issue, replace the encrypted copy on that host:

```
rm macos/dot-term-mtls/*.enc      # linux/arch/dot-term-mtls on archie, with --arch below
for f in ca cert private_key; do
  dotfile secret add ~/.local/share/dot-term/mtls/$f.pem --macos --pkg dot-term-mtls
done
```

## Reinstall

| Step | Command |
| --- | --- |
| fresh install | `./setup.sh`; reads the age identity via `op` |
| mux certificates | restored by the same sync |
| restart the mux on archie | `systemctl --user restart dot-term-mux` |
| check | `dotfile secret doctor`, `dot-term-mtls doctor` |

## Relevant files

```
# Shared
shared/wezterm/domain/hosts.lua        addresses, binds, dials, PEM paths
shared/wezterm/domain/tls.lua          tls_servers and tls_clients
scripts/shell/dot-term-mux-route       static and LAN socat relays
scripts/shell/home-lan-connect         the filtered, cached LAN pair both relays refresh
shared/wezterm/domain/unix.lua         localmux, default_domain, no_serve_automatically
scripts/shell/dot-term-mtls            CA, CSR, issue, install, doctor
shared/wezterm/domain/ssh.lua          ssh_domains
shared/wezterm/domain/ssh-hosts.lua    SSH hosts read from ~/.ssh/config
shared/wezterm/domain/ssh-mux.lua      SSH hosts with a remote DotTerm mux
shared/wezterm/utils/attach-mux.lua    the `ATTACH_MUX` handler
shared/ssh/config                      the `Include` both OpenSSH and DotTerm read
shared/wezterm/utils/hwire-session.lua propagates TLS metadata to tabs and splits
shared/zsh/49-dot-term.zsh             `mux`, `attach_mux`, the `archie`/`macie` aliases
scripts/shell/dot-term-restart         GUI and stale mux restart, `-d` deploy
scripts/rust/crates/mux-route/         which route answers, and the domain to attach over it
scripts/rust/crates/hostkit/           the addresses those two read, and the guard on hosts.lua

# Macie
macos/dot-term-mtls/                   encrypted key, leaf, CA
macos/launchd/com.fredrir.dot-term-mux.plist
macos/launchd/com.fredrir.dot-term-mux-route.{cable,wifi,lan,tailscale}.plist
macos/launchd/com.fredrir.dot-term-mux-dial.lan.plist

# Archie
linux/arch/dot-term-mtls/              encrypted key, leaf, CA
linux/arch/dot-term-mux/dot-term-mux.service
linux/arch/dot-term-mux/dot-term-mux-route-lan.service
linux/arch/dot-term-mux/dot-term-mux-dial-lan.service
linux/arch/dot-term-mux-sysctl/etc/sysctl.d/30-dot-term-mux.conf

# Darkie
linux/arch/dot-term-mux/dot-term-mux.service
```