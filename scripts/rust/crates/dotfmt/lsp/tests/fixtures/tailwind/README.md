# LSP Tailwind fixtures

Used by `tests/tailwind_css.rs`; copied into a temp workspace. No Node, npm, or
network access is required.

| File | Purpose | Provenance |
|---|---|---|
| `globals.css` | v4 entry with `@import` options, custom theme/utility/variant, `@apply`, and one missing import. Exercises `tailwindcss` language id, formatText, explain/status, and `dotfmt.sortTailwind`. | Authored for dotfmt from Tailwind CSS v4 editor-setup and directive docs (MIT, https://tailwindcss.com/docs/editor-setup) |
