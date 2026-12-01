# dotfmt-tailwind

Native Rust Tailwind CSS engine shared by the TypeScript, CSS and HTML formatters.
It is a port/adaptation of Biome's Tailwind v4 engine and uses the published
`biome_tailwind_parser`/`biome_tailwind_syntax` crates. The built-in v4 preset is
compiled into the crate. The default formatting path runs no Node, downloads
nothing and executes no project code.

CSS exposes Tailwind as the `tailwindcss` dialect (alias `tailwind`). The
`--lang tailwindcss` and `--lang tailwind` aliases select CSS with that dialect.
`Dialect::detect` recognizes strong v4 markers in a stylesheet; comments and
strings are ignored.

## Order and fallback

| `tailwind_order` | Behavior |
| --- | --- |
| `auto` | Use the discovered project stylesheet when available; otherwise use the built-in v4 order. With the built-in order only and unknown classes present, keep the list in input order instead of hoisting unknown classes. |
| `project` | Require project order; a missing stylesheet/config is a configuration diagnostic. |
| `rust` | Built-in v4 order only; unknown classes sort first, matching official Tailwind behavior. |

## Supported directives

| Directive | Support |
| --- | --- |
| `@import "tailwindcss"` | v4 entry marker and project-discovery anchor |
| `@theme` | Theme variables, option keywords and prefix |
| `@utility` | Static, functional and negative custom utilities |
| `@custom-variant` | Shorthand and block forms |
| `@apply` | Class-list sorting; on by default |
| `@reference` | Referenced stylesheet for theme context |
| `@source` | Source scanning hint; parsed for discovery, not executed |
| `@plugin`, `@config` | Located and warned about; JavaScript is never executed |
| `@variant` | Recognized as a Tailwind marker |
| `@tailwind` | v3 marker; built-in v4 order with a warning |

Project order comes from the v4 stylesheet discovered by the native engine:
explicit `tailwind_stylesheet`/`tailwind_config`, then CSS imports, package
metadata, conventional paths and a cached gitignore-aware scan. Missing
stylesheets, imports and plugins are warnings, not fatal formatting errors in
`auto` mode.

## Class prefix

Projects that set a Tailwind v4 class prefix with
`@import "tailwindcss" prefix(tw);` or `@theme prefix(tw) { ... }` are
supported. The prefix is the first token segment, before variants:

| Input | Result |
| --- | --- |
| `tw:flex`, `tw:p-4`, `tw:bg-red-500/50` | recognized |
| `tw:hover:flex`, `tw:dark:bg-black`, `tw:[&>svg]:size-4` | recognized |
| `tw:-mt-2`, `tw:!p-4`, `tw:p-4!`, `tw:p-[16px]` | recognized |
| `tw:@container`, `tw:@container/main`, custom `@theme`/`@utility` classes | recognized |
| `flex`, `hover:tw:flex`, `-tw:mt-2`, `!tw:p-4` | unknown, matching Tailwind |

The original prefixed token is re-emitted unchanged after sorting. Prefix
support applies to `@apply`, class attributes, dedupe, canonicalization and
whitespace preservation. Without a project design (built-in-only order), the
conservative fallback is unchanged. Only `@import "tailwindcss"`,
`tailwindcss/index.css` and `tailwindcss/theme.css` can set the prefix;
`prefix(...)` on other `tailwindcss/*` imports is ignored, matching Tailwind.
Invalid prefixes (anything other than lowercase ASCII letters) are ignored and
recorded as warnings; their classes stay unknown.

## Settings

| Setting | Default | Effect |
| --- | --- | --- |
| `tailwind` | `auto` | `off`, `on` or `auto` sorting |
| `tailwind_order` | `auto` | Project order, built-in Rust order, or auto |
| `tailwind_functions` | `clsx`, `cn`, `cva`, `twMerge`, `twJoin`, `tv` | Functions whose string arguments hold class lists |
| `tailwind_attributes` | `class`, `className` in HTML | Attributes whose values hold class lists |
| `tailwind_dedupe` | `true` | Remove duplicate known classes |
| `tailwind_merge` | `false` | Conservative same-variant/same-family Rust merge |
| `tailwind_canonicalize` | `false` | Opt-in canonical rewrites before sorting |
| `tailwind_apply` | `true` | Sort `@apply` class lists in CSS |
| `tailwind_preserve_whitespace` | `false` | Keep source whitespace between classes |
| `tailwind_preserve_duplicates` | `false` | Keep duplicates even with dedupe on |
| `tailwind_stylesheet` | discovered | Explicit v4 entry stylesheet |
| `tailwind_config` | discovered | Explicit v3 config; never executed, so v3 theme extensions stay unknown |

Sorting is stable for unknown classes. Dedupe only removes known candidates, so
application-specific class names keep their input order. `tailwind_merge` and
`tailwind_canonicalize` are opt-in because they can change output beyond order.

## Canonicalize

`tailwind_canonicalize = true` runs a conservative native subset before sorting.
Unsupported, custom, ambiguous or off-scale forms are left byte-for-byte
unchanged.

| Rewrite | Example |
| --- | --- |
| Legacy important | `!p-4` → `p-4!` |
| Shortenable arbitrary hex color | `bg-[#ffffff]` → `bg-[#fff]` |
| Arbitrary spacing on known spacing roots | `mt-[16px]` → `mt-4`, `p-[0.25rem]` → `p-1` |

## Warnings

Missing or ambiguous stylesheets, unresolved imports, unsupported JS
`@plugin`/`@config` and skipped v3 JavaScript are warnings. Under `auto` they
never stop formatting. `--verbose` prints them; `tailwind_order = project` turns
a missing project order into a configuration diagnostic.

## Limitations

- No JavaScript `@plugin` or `tailwind.config.js` execution. Theme extensions and
  classes produced only by JavaScript are unknown; v3 files use the built-in v4
  order with a warning.
- `tailwind_functions` and `tailwind_attributes` match literal names, not regex
  patterns.
- Dynamic class expressions that cannot be resolved statically are left alone.
- Unknown/custom classes keep their input order when project order is
  unavailable; use `tailwind_order = project` to require project context.
- There is no Node bridge in the default path and no network access.

## Preset provenance and audit

| Item | Value |
| --- | --- |
| Preset data | `src/engine/preset.rs`, `src/engine/preset_types.rs` (Biome-ported base plus local Tailwind 4.3.5 parity fixes; regenerate only with the dev audit) |
| Engine | `src/engine/**`, a port/adaptation of Biome's Tailwind v4 engine |
| Preset source | Biome `crates/biome_tailwind_logic/src/tailwind_v4/tailwind_preset_v4.rs` (base, and property data prior to the local 4.3.5 parity fixes) |
| Tailwind baseline | 4.3.5; official 4.3.0, 4.3.3, 4.3.4 and 4.3.5 dumps have identical class names/order, variants, roots and theme keys |
| Upstream generator | Biome `pnpm execute:v4` from `packages/tailwindcss-config-analyzer`; no generator runs in this repo |
| Runtime/build Node | none; the preset is compiled in and the native path starts no processes |
| Licenses | Tailwind CSS preset data MIT (Tailwind Labs Inc.); Biome port/preset MIT OR Apache-2.0; see `../THIRD_PARTY_LICENSES.md` |
| Size | `preset.rs` 295,570 B / 6,288 lines; `preset_types.rs` 11,731 B; `src/engine/**` 505,259 B |
| Data counts | 23,286 classes, 88 variants, 833 preset static entries incl. `@container-normal`, 245 preset functional roots, 890/315 official static/functional roots incl. negative aliases, 359 properties, 401 property signatures, 288 colors |

| Audit result (official 4.3.5) | Value |
| --- | --- |
| Built-in class order | 23,286 / 23,286 exact; 0 unknown, 0 rank mismatches, 0 adjacent inversions |
| Missing built-in class | none (`@container-normal` is now covered by signature 396) |
| Variants | 88 / 88 names; no variant-order mismatch in the 88-variant probe set |
| Roots | Equal after normalizing negative aliases |
| Theme keys | Equal per namespace; `DEFAULT` and paired `--text-*--line-height` keys use the default-theme pairing logic, not separate set entries |
| Property order | 359 / 359 exact, same names and indices as Tailwind 4.3.5 `property-order.ts` |
| Broad root/value probes | 4,672 / 4,672 exact; 0 unknown, 0 mismatches, 0 inversions |
| Variant value ordering | 15 targeted min/max/container/nth/compound/stacked-variant cases exact |
| Parity fixtures | `tests/fixtures/tailwind/order-oracle-v4.json` (compact); `tests/fixtures/tailwind/parity_v4_3_5.json` (broad: 142 passing cases, 0 known gaps, 12 fixed former gaps); `tests/fixtures/tailwind/prefix-oracle-v4.json` (official `prefix(tw)` cases) |

Former gaps (fixed; now part of the passing corpus):

| Input | Official = native |
| --- | --- |
| `@container @container-normal` | `@container @container-normal` |
| `max-w-screen max-w-min` | `max-w-min max-w-screen` |
| `bg-[1px] bg-auto` | `bg-auto bg-[1px]` |
| `bg-size-[1px] bg-contain` | `bg-contain bg-size-[1px]` |
| `bg-position-[url(foo.png)] bg-bottom` | `bg-bottom bg-position-[url(foo.png)]` |
| `mask-[1px] mask-auto` | `mask-auto mask-[1px]` |
| `text-sm text-[14px]` | `text-sm text-[14px]` |
| `leading-px font-[#ff0000]` | `font-[#ff0000] leading-px` |
| `font-[50%] font-[linear-gradient(red,blue)]` | `font-[linear-gradient(red,blue)] font-[50%]` |
| `text-[1px] text-[50%] text-sm` | `text-sm text-[1px] text-[50%]` |

| Check | Command / source |
| --- | --- |
| Preset regeneration | Not in this repo; run the upstream Biome generator from `packages/tailwindcss-config-analyzer` |
| Re-audit against Tailwind 4.3.5 | Dev-only Node: `__unstable__loadDesignSystem` + `getClassList`/`getClassOrder`/`getVariants`/`utilities.keys`; fixture provenance is in `tests/fixtures/tailwind/parity_v4_3_5.json` |
| Tests | `cargo test -p dotfmt-tailwind` |
| Benchmarks | `cargo bench -p dotfmt-tailwind` |

Release build on the development machine: preset init 8 µs; sorting all 23,286
built-in classes 41 ms; sorting the 4,672-probe corpus 12 ms; 1,000 small class
lists 5.0 ms. Existing fixtures/comments may name 4.3.3 or 4.3.4; the audited
class, variant, root and theme dumps are identical to 4.3.5.
