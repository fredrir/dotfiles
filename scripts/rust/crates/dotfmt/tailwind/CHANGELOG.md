# Changelog

## Unreleased

### Breaking

- `tailwind` is `true` (default, the old `auto`) or `false`. `on`, `off` and `auto` are configuration errors, and sorting can no longer be forced in a project without Tailwind; set `tailwind_stylesheet` or `tailwind_config` instead.
- In `dotfmt.dotfile`, `tailwind_functions` and `tailwind_attributes` are blocks with one entry per line.
- `tailwind_functions` no longer defaults to `twMerge`/`twJoin`. `twMerge` resolves conflicts last-wins, so sorting inside its arguments changes which utility wins; `twJoin` is a plain concatenator, but its output is order-sensitive when the classes conflict, so sorting inside it changes the winner too. List either name explicitly in `tailwind_functions` to restore it. `clsx`, `cn`, `cva` and `tv` remain the defaults.

### Added

- Native Tailwind v3 order: `tailwind_version = auto | 3 | 4`, with a generated 3.4.17 table (`src/engine/preset_v3.rs`) and `tests/fixtures/tailwind/parity_v3_4_17.json`.
- `tailwind_collapse` (per-side spacing to shorthand) and `tailwind_collapse_logical` (logical inline pair to axis); both imply `tailwind_canonicalize`.
- Regex `/body/flags` entries in `tailwind_functions` and `tailwind_attributes`; only the `i` flag is supported and an invalid pattern is a configuration error.
- `tailwind_merge` rebuilt on candidate property sets: a candidate is dropped only when a later-in-CSS candidate sets the same properties.

### Fixed

- `@import`/`@reference` resolve the way Tailwind does, through `oxc_resolver`: `package.json` `exports` (subpaths, patterns, `style`/`default` conditions), the `style` field, and `node_modules` lookup from the importing stylesheet's real path. `@import "@scope/ui/globals.css"` mapped by `exports`, `@import "tw-animate-css"` and `@import "@fontsource-variable/work-sans"` no longer leave the design system incomplete.
- Workspace packages resolve through their own manifest without an install, and `"workspaces": ["*"]` and literal workspace directories are indexed.
- A directory import without a stylesheet entry is reported as `unresolved` instead of `not a file`.
- `@plugin`/`@config` stylesheets and v3 projects no longer hoist unknown classes; the design system is `ProjectPartial` and the list keeps its input order.
- `tailwind_order = rust` keeps the discovered class prefix in both v3 and v4 forms.
- Version precedence: a strong v4 CSS marker now beats a `^3` `package.json` range, so `^3` + `@import "tailwindcss"` resolves to v4.
- `tailwind_order = project` on a v3 project is now a configuration error (exit 1) instead of silently using another order; `tailwind_version = 3` is the escape hatch.
- Canonicalize no longer rewrites arbitrary lengths to spacing steps when the project overrides `--spacing` with a value that is not a plain rem/px scalar.
- `tailwind_merge` no longer deletes `rotate-x-45` over `rotate-45`: the two set different properties.

### Docs

- Stale limitation claims removed: regex functions/attributes, prefix projects preserving input order, and canonicalize being a conservative subset of upstream.
- Documented properties that are not new: sorting an `@apply` list that contains conflicting utilities changes which declaration wins (upstream sorts the same way), and single-token class lists in JS/JSX are not canonicalized because the embedded JS formatter routes only string literals that contain whitespace.
- The v3 JavaScript-config row now lists `prefix` and `separator` as unread, and the `tailwind_merge` section notes that `tailwind_preserve_whitespace` skips the merge.
