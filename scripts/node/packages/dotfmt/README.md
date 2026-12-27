# dotfmt for VS Code

dotfmt is the one formatter for config, data, markup, CSS and Tailwind. It is **not a linter**: the extension publishes only errors, never lint findings, hints, information or warnings.

Formatting, range formatting, on-type formatting, errors, code actions and commands all run in the bundled [dotfmt](../../../../docs/cli/dotfmt.md) language server over stdio. The extension activates when a supported language or a dotfmt command is used; it does not start at editor launch.

TypeScript, TSX, JavaScript and JSX files are not supported here; use another formatter for them. The [CLI](../../../../docs/cli/dotfmt.md) still formats them. Script blocks inside HTML, Vue, Svelte and Astro files are formatted as part of the file, using the `typescript` and `javascript` blocks of `dotfmt.dotfile`.

## Setup

- **Default formatter:** run **dotfmt: Set as Default Formatter**, or set it per language in `settings.json`. The command writes language-scoped settings for the enabled dotfmt languages. With a workspace open it writes workspace settings; without one it writes user settings.
- **Format on save:** enable `editor.formatOnSave`. `editor.formatOnSaveMode: "modifications"` and Format Selection work through the server's range requests.
- **Format on type:** `;` and `}` trigger formatting of the surrounding block.
- **Format on paste:** pasted text is formatted through the language server and offered as a paste edit; a snippet that does not parse keeps its original text.
- **Binary:** `dotfmt.server.path` replaces the bundled language server. `dotfmt.path` names the CLI used by status and doctor. Workspace values are ignored in untrusted workspaces.
- **Configuration:** the filename and `dotfmt.dotfile` decide the language and dialect, as in Neovim. Untitled buffers use their VS Code language and the engine's default dialect; JSONC and JSONL need a filename extension because an untitled JSON buffer formats as plain JSON. The nearest `dotfmt.dotfile` applies, with the user config directory as the final fallback. With no language block anywhere, the shipped default set is used.
- **Settings:** `dotfmt.dotfile` is the base formatting configuration and every option also has a native setting under `dotfmt.format.*`; VS Code's tab size and indentation settings are ignored. A native value overrides `dotfmt.dotfile`, so the editor can change width or quote style without editing a dotfile.
- **Scope:** the dotfmt settings below are resource-scoped. In a multi-root workspace each folder resolves its own values from the nearest workspace folder.
- **Status:** the dotfmt language status item shows the resolved language, dialect and config, or why a file is skipped (`unmapped`, `excluded`, `disabled`). Its tooltip shows the extension version, server name and version, CLI path and the configuration chain. It turns red on errors.
- **Dotfile language:** `*.dotfile` gets highlighting, `#` comments, bracket matching and indentation.
- **SSH config:** `.ssh/config`, `ssh/config`, their `config.d/*`, `ssh_config` and `sshd_config` open as `ssh_config` with highlighting and a file icon; see [SSH config](#ssh-config).
- **dotfmt.dotfile:** opens as its own `dotfmt` language with completion, hover, validation, quick fixes, outline and folding; see [Editing dotfmt.dotfile](#editing-dotfmtdotfile).

## Editing dotfmt.dotfile

`dotfmt.dotfile` and `dotfmt.*.dotfile` open as the `dotfmt` language. The language server answers for those files by name, so everything except highlighting also works when another language id is forced on them.

| Feature | Behavior |
| --- | --- |
| Highlighting | Grammar generated from `schema.json`: language blocks, the keys each block accepts, enum values, numbers, booleans, lists, file patterns and `#- -#` comments. Unknown blocks, keys and values stay uncolored |
| File icon | Gear in the explorer and tabs when the icon theme has none for the language |
| Completion | Undeclared blocks at the top level, unset keys inside a block, and values after `=`; `included_languages` and `excluded_languages` complete language names |
| Hover | Description, type, default, the value inherited from a parent or global `dotfmt.dotfile` with a link to its line, and any `dotfmt.format.*` editor setting that overrides the file |
| Validation | Every error at once at its exact range, checked by the formatter's own parser and per-language settings; `dotfmt.diagnostics.syntax = false` turns it off |
| Quick fixes | Rename a misspelled block, key or value to the closest valid one; remove a duplicate setting or block; write a list assigned with `=` as a block |
| Outline and folding | Blocks, settings and file patterns in Outline, breadcrumbs and Go to Symbol; blocks, comment runs and block comments fold |

A `files.associations` entry beats the extension's filename match. With `"*.dotfile"` mapped to another language, add the longer patterns so the grammar applies:

```json
{
  "files.associations": {
    "dotfmt.dotfile": "dotfmt",
    "dotfmt.*.dotfile": "dotfmt"
  }
}
```

## SSH config

The `ssh_config` language id is shared with Microsoft's *Remote - SSH: Editing Configuration Files*, which only detects `.ssh/config` and colors every value as a string. Its completion keeps working. VS Code uses one grammar per language and picks that extension's, so `syntaxes/ssh_config.injection.tmLanguage.json` injects the dotfmt grammar into it; without that extension the dotfmt grammar is used directly.

Keywords come from the OpenSSH `ssh_config(5)` and `sshd_config(5)` manuals. An unknown or misspelled keyword stays uncolored. Any file switched to the `ssh_config` mode formats with the `ssh` dialect, whatever its name.

## Native VS Code settings

Every dotfmt option for the supported languages is available in Settings. Run **dotfmt: Configure** (or search `@ext:fredrir.dotfmt dotfmt.format`) to see the generated flat keys:

- `dotfmt.format.global.<option>`: global options such as `width`, `indent`, `final_newline`, `repair` and `quote_style`.
- `dotfmt.format.<language>.<option>`: language options such as `dotfmt.format.css.quote_style` and `dotfmt.format.json.indent`.
- `dotfmt.format.<language>.enabled`, `.include` and `.exclude`.
- `dotfmt.format.included_files` and `dotfmt.format.excluded_files`.
- `dotfmt.formatExtra`: a free-form object using the `dotfmt.dotfile` shape for anything not listed above.

Precedence, lowest to highest: engine defaults → global `dotfmt.dotfile` → ancestor/nearest `dotfmt.dotfile` → `dotfmt.formatExtra` → `dotfmt.format.*`. Inside the native layers `dotfmt.format.*` wins over `dotfmt.formatExtra` for the same key. Generated settings have a `null` VS Code default, so leaving a key unset inherits from `dotfmt.dotfile`; `null` inherits too.

```json
{
  "dotfmt.format.global.width": 100,
  "dotfmt.format.css.quote_style": "single",
  "dotfmt.format.json.indent": 2,
  "dotfmt.format.included_files": ["src/**"],
  "dotfmt.formatExtra": {
    "typescript": { "quote_style": "single" }
  }
}
```

Generated settings are constrained by the editor schema. `dotfmt.formatExtra` is an escape hatch: an invalid value is logged and reported as a configuration diagnostic for that resource until it is corrected.

## Diagnostics: errors only

The editor receives only fatal syntax and configuration errors: the formatter cannot parse the buffer or resolve its configuration. Disable them with `dotfmt.diagnostics.syntax = false`.

There are **no lint diagnostics**, and dotfmt never uses `DiagnosticSeverity.Hint`, Information or Warning.

## Settings

| Setting                         | Type                                  | Default  | Scope               | Purpose                                                                                |
| ------------------------------- | ------------------------------------- | -------- | ------------------- | -------------------------------------------------------------------------------------- |
| `dotfmt.diagnostics.syntax`     | boolean                               | `true`   | resource            | Publish fatal syntax and configuration errors |
| `dotfmt.format.*`               | generated                             | unset    | resource            | Native overlay for every formatting option; unset inherits `dotfmt.dotfile`             |
| `dotfmt.formatExtra`            | object                                | `{}`     | resource            | Free-form overlay for advanced options; lower precedence than `dotfmt.format.*`         |
| `dotfmt.path`                   | string                                | `""`     | machine-overridable | CLI binary used by status and doctor; empty uses the bundled one                       |
| `dotfmt.server.path`            | string                                | `""`     | machine-overridable | Language server binary; empty uses the bundled one                                     |
| `dotfmt.trace.server`           | `"off"` \| `"messages"` \| `"verbose"` | `"off"`  | window              | Route LSP tracing to the **dotfmt trace** output channel; set that channel's log level to Trace |

```json
{
  "dotfmt.diagnostics.syntax": true,
  "[css]": {
    "editor.defaultFormatter": "fredrir.dotfmt",
    "editor.formatOnSave": true
  }
}
```

## Commands

| Command                        | Purpose                                                                                |
| ------------------------------ | -------------------------------------------------------------------------------------- |
| `dotfmt.sortTailwind`          | Sort Tailwind class lists and `@apply` only; never reformat the rest of the file         |
| `dotfmt.restartServer`         | Restart the language server                                                            |
| `dotfmt.showOutput`            | Show the dotfmt output channel                                                         |
| `dotfmt.showStatus`            | Show the active file's resolved language, configuration and server version   |
| `dotfmt.setAsDefaultFormatter` | Set dotfmt as the default formatter for its languages                                  |
| `dotfmt.configure`             | Open Settings filtered to every native `dotfmt.format.*` option                         |
| `dotfmt.openConfig`            | Open or create the nearest `dotfmt.dotfile`; without a local one, open an existing global file before prompting |
| `dotfmt.doctor`                | Print the server report, paths, versions, trust, settings and config chain; copy summary |

**dotfmt: Doctor** calls the server's `dotfmt/doctor` request and reports the server name and version, trust, the syntax setting, the default and per-folder resolved settings, and workspace roots. The extension adds its own version, server and CLI paths, workspace folders, settings and the configuration chain from `dotfmt/explain`. If an older server does not implement the request, doctor falls back to the client-known summary.

## Code actions

The server offers `source.format.dotfmt`, a versioned full-file workspace edit. It also lists `source.fixAll.dotfmt` and `source.organizeImports.dotfmt`, which only format in the languages supported here. Run `source.format.dotfmt` from the lightbulb menu, or on save:

```json
{
  "editor.codeActionsOnSave": {
    "source.format.dotfmt": "explicit"
  }
}
```

## Tailwind

| Item | Behavior |
| --- | --- |
| Engine | Pure Rust; no Node, no network, no project JavaScript or `tailwind.config.js` execution |
| Order | Project stylesheet (`@theme`, `@utility`, `@custom-variant`) when discovered, else built-in v4 order; a v3 project (detected or `tailwind_version = 3`) uses the built-in v3 order table, not v4; `tailwind_order = rust` forces built-in |
| Formatting | Sorts class attributes, configured functions and CSS `@apply` in CSS, HTML, Vue, Svelte and Astro |
| Sort command | `dotfmt.sortTailwind` sends only class-list edits; it does not run the formatter or change layout |
| Language mode | Activates for `onLanguage:tailwindcss`; honors the Tailwind IntelliSense language id without contributing a language or grammar |
| Status | `dotfmt/explain` reports `dialect: tailwindcss` plus `tailwind.stylesheet`, `tailwind.version`, `tailwind.orderSource` (`project`, `builtin`, `fallback`) and `tailwind.designIncomplete` (only when true: the design system is missing what the project's JavaScript would have contributed, so the order is advisory and unknown classes keep input order) |

Tailwind IntelliSense owns the `tailwindcss` language id. To use the mode with `.css` files, keep IntelliSense's language association or add it yourself:

```json
{
  "files.associations": { "*.css": "tailwindcss" },
  "[tailwindcss]": {
    "editor.defaultFormatter": "fredrir.dotfmt",
    "editor.formatOnSave": true
  }
}
```

`dotfmt.format.css.dialect = "tailwindcss"` (or the CLI `-l tailwindcss`) forces the syntax when no filename association is available. Tailwind ordering has no trust gate and never executes project code.

## Coverage

dotfmt's built-in filenames plus languages for CSS, SCSS, Sass, Less, HTML, Vue, Svelte, Astro, the Tailwind CSS language mode and the existing config/data languages. Files mapped only through an `include` rule need a matching `files.associations` entry.

## Build and install

```sh
bun run deploy                          # build linux-x64 + darwin-arm64, package the universal vsix, install locally
bun run deploy -- --host                # build only the current platform, package it with vsce --target
bun run deploy -- --skip-build          # package/install existing bin/ and dist/ artifacts
bun run deploy -- --target linux-x64    # build and package one target with vsce --target
bun run deploy -- --remote archie       # also install on a Remote SSH host with a matching platform
bun run build -- --host                 # build only the current machine
bun run build -- --target linux-x64 --target darwin-arm64
```

`build.ts` builds only `linux-x64` and `darwin-arm64` by default. `win32-x64` remains mapped for an explicit `--target` or `--host` on Windows; it is not part of the default build. `deploy.ts` reads the **remote** host's `~/.vscode-server/cli/servers/lru.json` and prefers the directory whose commit matches `ssh <host> code --version`, so a remote install never uses the local desktop commit. Before uploading, it compares `ssh <host> uname -s -m` with the platforms in the packaged vsix and refuses when no matching server binary ships; use `--target` for one platform or the default universal package, which contains `linux-x64` and `darwin-arm64`. `--skip-build` leaves the existing `bin/` and `dist/` untouched.

`bun run build` and `bun run deploy` regenerate the native settings and `syntaxes/dotfmt.tmLanguage.json` from `schema.json`; `bun generate-grammar.ts --check` fails when the grammar is stale.

Run the client typecheck from `scripts/node`:

```sh
bun x tsc -p packages/dotfmt/tsconfig.json --noEmit
```
