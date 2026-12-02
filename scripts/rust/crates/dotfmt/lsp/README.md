# dotfmt-lsp

A stdio language server for the dotfmt VS Code extension and any LSP client.

- `textDocument/formatting`, `rangeFormatting`, LSP 3.18 `rangesFormatting`,
  `onTypeFormatting`, push/pull diagnostics, code actions, execute commands and
  `willSaveWaitUntil`. Range edits use a stable original-to-formatted mapping;
  blank/EOF selections cannot expand to the whole file.
- Quiet by design: syntax errors and `tsc` failures are diagnostics, not
  popups; document versions are checked before edits are returned.
- Code action kinds: `quickfix`, `source.fixAll.dotfmt`,
  `source.organizeImports.dotfmt`, `source.format.dotfmt`. The unsuffixed
  `source.*` kinds are deliberately not claimed so VS Code's TypeScript
  extension keeps its own actions.
- Project-wide type diagnostics run `tsc --noEmit --pretty false --project`
  on a worker with a timeout and a dependency-aware fingerprint. References,
  path aliases and linked workspace packages are expanded. `dotfmt.typeAware`
  disables them; untrusted workspaces skip them.
- `dotfmt.fixes.onSave` is applied through `willSaveWaitUntil`, before the file
  is written. Safe fixes also run on Format Document untrusted; unsafe/export
  categories require trust.
- Tailwind: the `tailwindcss` (alias `tailwind`) editor language id maps to CSS
  with a forced `tailwindcss` dialect and `stdin.css`. Explain/status read the
  document and report the auto-detected dialect plus native
  `stylesheet`, `version` and `orderSource` (`project`, `builtin`, `fallback`).
  Discovery reuses the pure-Rust `dotfmt-tailwind` project API; file watchers
  invalidate its native caches. No Node process is involved.
- Tailwind v3: a v3 project sorts with the built-in v3 order table, not the v4
  one, and reports `orderSource: fallback` because its `tailwind.config.js` is
  never executed.
- Tailwind incomplete design: the status payload adds `designIncomplete: true`
  only when the design system is missing what the project's JavaScript would
  have contributed (`@plugin`/`@config`, a discovered `tailwind.config.*`, an
  unresolved import). Treat the order as advisory and expect class lists
  containing unknown classes to keep their input order.
- `dotfmt.sortTailwind` is sort-only: it rewrites class attributes, configured
  function arguments and CSS `@apply` spans and returns minimal edits, without
  formatting the rest of the document.
- `dotfmt.dotfile` editing: completion, hover, document symbols, folding
  ranges, live validation and quick fixes for `dotfmt.dotfile` and
  `dotfmt.*.dotfile`, matched by filename or the `dotfmt` language id. The
  providers register dynamically for those documents; a client without dynamic
  registration gets them statically and receives `null` for other files.
  Validation reports every error at once and agrees with the formatter: a
  buffer the config parser accepts shows only per-language setting errors.
- Commands: `dotfmt.fixAll`, `dotfmt.organizeImports`, `dotfmt.sortTailwind`,
  `dotfmt.explain`, `dotfmt/reloadConfig`; custom requests `dotfmt/explain`,
  `dotfmt/formatText` (paste, dialect-aware) and `dotfmt/languages` (enabled
  languages for the folder).

```sh
dotfmt-lsp            # stdio; VS Code extension starts it for you
cargo test -p dotfmt-lsp
```
