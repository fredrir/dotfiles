# dotfmt-tailwind

Native Rust Tailwind CSS engine shared by the TypeScript, CSS and HTML formatters.
It is a port/adaptation of Biome's Tailwind v4 engine and uses the published
`biome_tailwind_parser`/`biome_tailwind_syntax` crates. The built-in v4 preset is
compiled into the crate, alongside a native v3 order table. The default
formatting path runs no Node, downloads nothing and executes no project code.

CSS exposes Tailwind as the `tailwindcss` dialect (alias `tailwind`). The
`--lang tailwindcss` and `--lang tailwind` aliases select CSS with that dialect.
`Dialect::detect` recognizes strong v4 markers in a stylesheet; comments and
strings are ignored.

## Order and fallback

| `tailwind_order` | Behavior |
| --- | --- |
| `auto` | Use the discovered project stylesheet when available; otherwise use the built-in table. Unknown classes keep input order unless the design system is complete. |
| `project` | Require project order: a missing stylesheet/config is a configuration diagnostic, and so is a detected v3 project. `tailwind_version = 3` is the escape hatch: strict discovery still runs, and the native v3 table is accepted as the project order. |
| `rust` | Fixed built-in table only, never switched by detection: v4 under `tailwind_version = auto`, v3 under `tailwind_version = 3`. Keeps the discovered prefix and `important` flag; unknown classes sort first, matching official Tailwind behavior. |

| Design system | `EngineOrigin` | Unknown classes |
| --- | --- | --- |
| Complete project design: a discovered stylesheet with everything readable | `Project` | unknown-first, official Tailwind behaviour |
| Built-in order only | `Builtin` | the list keeps its input order |
| Incomplete design: `@plugin`/`@config` anywhere in the stylesheet graph, an unresolved or unreadable `@import`/`@reference`, a discovered `tailwind.config.*`, or v3 | `ProjectPartial` | the list keeps its input order |

| Why hoisting stops | Value |
| --- | --- |
| Reason | Hoisting a class the project's JavaScript would have defined changes the cascade without proof |
| Escape | `tailwind_order = rust` opts back into official unknown-first ordering for every origin. `tailwind_order = project` stays un-silenced. |

## Version

| `tailwind_version` | Built-in order |
| --- | --- |
| `auto` | v4 under `tailwind_order = rust`; otherwise the detected version from the precedence table |
| `3` | Native v3 order table; also selected by detection, and the escape hatch under `tailwind_order = project`. Honoured even when `tailwind_order = auto` discovers no stylesheet or config |
| `4` | Built-in v4 order table |

| Precedence | Detection source | Example |
| --- | --- | --- |
| 1 | Strong v4 CSS marker | `@import "tailwindcss"`, `@theme`, `@utility`, `@custom-variant`, `@plugin`, `@config`, `@source`, `@reference`, `@variant` |
| 2 | `package.json` or installed `tailwindcss` major | `^3.4.0` |
| 3 | Weak v3 marker or discovered JavaScript config | `@tailwind base`, `tailwind.config.js` |
| 4 | Unknown | Built-in v4 order |
| Former behavior | `package.json` won unconditionally, so `^3` + `@import "tailwindcss"` resolved to v3 | Fixed by precedence rung 1 |

## Tailwind v3

| Item | Value |
| --- | --- |
| Order model | Plugin rank, then ASCII on the whole candidate; values are never ranked |
| Examples | `p-10 p-2` and `block inline-block flex` |
| Audit (official 3.4.17) | 11,344/11,344 default classes exact; 165/165 variants; 235/235 targeted cases |
| Data | `src/engine/preset_v3.rs`, 1,221 lines / ~70 KB |
| Fixture | `tests/fixtures/tailwind/parity_v3_4_17.json`, provenance and ordering mechanism in `tests/fixtures/tailwind/README.md` |
| JavaScript config | Never executed: `theme.extend`, `plugins`, `presets`, `corePlugins`, `prefix` and `separator` are unread, so a v3 `prefix: 'tw-'` project sees **every** prefixed class as unknown and its lists keep input order. `tailwind_version = 3` selects the v3 table but cannot supply these facts |
| Dynamic variant families | `aria-*`, `data-[…]`, `group-*`, `has-*`, `supports-[…]`, `[&…]` order by family, not by v3's content-dependent order |
| `separator: '_'` | Not modelled; v3's default `:` is assumed |
| Project `@utility` classes | Ranked after every built-in utility |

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
| `@plugin`, `@config` | Located and warned about; the design system becomes `ProjectPartial`; JavaScript is never executed |
| `@variant` | Recognized as a Tailwind marker |
| `@tailwind` | v3 marker; selects the native v3 order and prints a project notice once per run |

Project order comes from the entry stylesheet or config discovered by the
native engine: explicit `tailwind_stylesheet`/`tailwind_config`, then CSS
imports, package metadata, conventional paths and a cached gitignore-aware
scan.

## Import resolution

`@import` and `@reference` resolve through `oxc_resolver` with the settings
Tailwind gives its own CSS resolver: `.css` extension, `style` main field and
`style` export condition.

| Specifier | Resolution |
| --- | --- |
| `./theme.css`, `/abs/theme.css` | Relative to the importing stylesheet, or absolute |
| `theme.css` | Relative first, then as a package |
| `pkg`, `@scope/pkg` | `exports["."]` under the `style` or `default` condition, then the `style` field, then `index.css` |
| `pkg/sub.css` | `exports` subpaths and patterns; the file path when the package has no `exports` |
| `https://`, `//cdn`, `data:` | Remote; skipped without a warning |

| Lookup | Value |
| --- | --- |
| Order | `node_modules` upward from the importing stylesheet's real path, then from the package root, then from the workspace root |
| Linked workspace package | Followed to its real path, so its own dependencies resolve from there |
| Uninstalled workspace package | Matched by `name` and resolved through its own manifest; a subpath outside its `exports` stays unresolved |
| Workspace entries | `workspaces` and `pnpm-workspace.yaml` entries of the form `dir/*`, `*` or a literal directory |
| `@plugin`, `@config` | Node `import`, then `require` conditions; only decides the `(missing)` suffix of the warning |

## Class prefix

| Form | Example | Support |
| --- | --- | --- |
| v4 `prefix(tw)` | `tw:p-4`, `tw:hover:flex` | Fully supported: the prefix is the first token segment, before variants |
| v3 `prefix: 'tw-'` | `tw-p-4`, `hover:tw-flex`, `-tw-mt-2`, `!tw-p-4` | The form is supported (variants and the sign/bang stay outside the prefix), but only when the prefix is known to the engine; a `prefix: 'tw-'` in `tailwind.config.js` is never read, so such a project sees every prefixed class as unknown |
| `tailwind_order = rust` | — | Keeps the discovered prefix; it used to be dropped |

| Input (v4 `prefix(tw)`) | Result |
| --- | --- |
| `tw:flex`, `tw:p-4`, `tw:bg-red-500/50` | recognized |
| `tw:hover:flex`, `tw:dark:bg-black`, `tw:[&>svg]:size-4` | recognized |
| `tw:-mt-2`, `tw:!p-4`, `tw:p-4!`, `tw:p-[16px]` | recognized |
| `tw:@container`, `tw:@container/main`, custom `@theme`/`@utility` classes | recognized |
| `flex`, `hover:tw:flex`, `-tw:mt-2`, `!tw:p-4` | unknown, matching Tailwind |

Sorting re-emits the original prefixed token; only the opt-in canonicalize
passes rewrite it. Prefix support applies to `@apply`, class attributes,
dedupe, canonicalization and whitespace preservation. Prefixed classes sort
normally in both forms; a prefixed class the design system does not know is
still unknown. Only `@import "tailwindcss"`, `tailwindcss/index.css` and
`tailwindcss/theme.css` can set the prefix; `prefix(...)` on other
`tailwindcss/*` imports is ignored, matching Tailwind. Invalid v4 prefixes
(anything other than lowercase ASCII letters) are ignored and recorded as
warnings; their classes stay unknown. v3 prefixes accept ASCII alphanumerics
plus `-` and `_`.

## Settings

| Setting | Default | Effect |
| --- | --- | --- |
| `tailwind` | `true` | `true` sorts where the file or project uses Tailwind, or a stylesheet or config is set; `false` never sorts |
| `tailwind_order` | `auto` | Project order, fixed built-in order, or auto |
| `tailwind_version` | `auto` | `auto`, `3` or `4`; selects the built-in order table |
| `tailwind_functions` | `clsx`, `cn`, `cva`, `tv` | Functions whose string arguments hold class lists; literals or `/body/flags` regexes |
| `tailwind_attributes` | `class`, `className`, `:class`, `v-bind:class`, `[ngClass]`, `ngClass`, `class:list` | Attributes whose values hold class lists; literals or `/body/flags` regexes |
| `tailwind_dedupe` | `true` | Remove duplicate known classes |
| `tailwind_merge` | `false` | Drop candidates a later-in-CSS candidate fully overrides |
| `tailwind_canonicalize` | `false` | Opt-in canonical rewrites before sorting |
| `tailwind_collapse` | `false` | Per-side spacing to shorthand; modifier of `tailwind_canonicalize`, implies it |
| `tailwind_collapse_logical` | `false` | Logical inline pair to axis; modifier of `tailwind_canonicalize`, implies it |
| `tailwind_apply` | `true` | Sort `@apply` class lists in CSS |
| `tailwind_preserve_whitespace` | `false` | Keep source whitespace between classes |
| `tailwind_preserve_duplicates` | `false` | Keep duplicates even with dedupe on |
| `tailwind_stylesheet` | discovered | Explicit v4 entry stylesheet |
| `tailwind_config` | discovered | Explicit v3 config; never executed, so v3 theme extensions stay unknown |

| Default `tailwind_functions` | Value |
| --- | --- |
| `twMerge`, `twJoin` | Not defaults. `twMerge` is a last-wins conflict resolver, so sorting inside its arguments changes which utility wins; `twJoin` is a plain concatenator, but its output is order-sensitive when the classes conflict, so sorting inside it changes the winner too. Add either name to `tailwind_functions` explicitly to restore it. |
| `cn` | Kept deliberately: it is usually `twMerge(clsx(...))`. Upstream `prettier-plugin-tailwindcss` ships no defaults at all, so this hazard is the ecosystem norm. |

Sorting is stable for unknown classes. Dedupe only removes known candidates, so
application-specific class names keep their input order. `tailwind_merge` and
`tailwind_canonicalize` are opt-in because they can change output beyond order.

## Regex matchers

| Rule | Value |
| --- | --- |
| Regex entry | Starts with `/` and has a closing `/`: `/body/flags` |
| Default anchoring | No explicit anchor means the whole name must match, so `/class/` does not match `myClassList` |
| Explicit anchor | Honored: `/^data-tw-/` is a prefix match, `/data-tw-$/` a suffix match |
| Flags | Only `i` is supported |
| Invalid pattern | Configuration error naming the setting and the dotfile line |
| Literal names in HTML | Matched case-insensitively; regexes receive the original spelling |
| Commas | Commas inside a pattern survive: `/x{1,3}/` |
| TypeScript | Patterns are expanded against the identifiers present in the file, then handed to the embedded JS formatter, which accepts literal names only |

## Canonicalize

| Pass | Setting | Example |
| --- | --- | --- |
| Legacy `!` to suffix | `tailwind_canonicalize` | `!p-4` → `p-4!` |
| Shortenable arbitrary hex | `tailwind_canonicalize` | `bg-[#ffffff]` → `bg-[#fff]` |
| Arbitrary length to spacing step | `tailwind_canonicalize` | `mt-[16px]` → `mt-4` |
| Per-side to shorthand | `tailwind_collapse` | `mt-2 mr-2 mb-2 ml-2` → `m-2` |
| Logical inline pair to axis | `tailwind_collapse_logical` | `ms-2 me-2` → `mx-2` |

| Fact | Value |
| --- | --- |
| Modifiers | `tailwind_collapse` and `tailwind_collapse_logical` are modifiers of `tailwind_canonicalize` and imply it |
| Length to step disabled | When the project theme overrides `--spacing` to something that is not a plain rem/px scalar, and on the table backend |
| Collapse skipped | When the rewritten list would contain a class the design system does not know, or when the project redefines a collapsible root with `@utility` |
| Logical utilities | `ms-*`/`me-*` are never rewritten to physical left/right utilities, because that breaks RTL |
| Upstream parity | None to match: `prettier-plugin-tailwindcss` performs no canonicalization at all. This is a dotfmt feature. |

## `@apply`

| Fact | Value |
| --- | --- |
| Sort | `tailwind_apply = true` sorts `@apply` lists while formatting CSS |
| Conflicting utilities | Sorting a list that contains conflicting utilities changes which declaration wins, because inside `@apply` there is no generated-stylesheet order to arbitrate: `.a { @apply text-sm text-lg; }` → `@apply text-lg text-sm;` (1.125rem → 0.875rem), `.d { @apply flex block; }` → `@apply block flex;` (flex → block), `.b { @apply bg-red-500 bg-blue-500; }` → `@apply bg-blue-500 bg-red-500;` (blue wins) |
| Not a regression | Sorting `@apply` is not new and upstream `prettier-plugin-tailwindcss` sorts the same way; it is a documented property of sorting the list |
| Advice | An `@apply` list should not contain conflicting utilities |

## Merge

| Rule | Value |
| --- | --- |
| Scope | Same variant stack and same importance |
| Drop | A candidate when a later-in-CSS candidate sets the same properties |
| Keep | Both when property sets differ or cannot be determined |
| `p-4 px-6`, `px-6 p-4` | Both kept; the output is Tailwind's order, so it does not depend on attribute order |
| `text-sm text-lg` | `text-sm` |
| `bg-red-500 bg-blue-500` | `bg-red-500` |
| `tailwind_preserve_whitespace = true` | `tailwind_merge` is skipped: a dropped class cannot keep the source separators in place |
| `tailwind_dedupe = true` | The merge also removes known duplicates; with dedupe off they are kept |
| Requires | A design system; the order-table backend (tests and benches) does not merge |
| Conservative | It does not know a shorthand overrides its longhands, so those pairs are kept |

The two `text-*`/`bg-*` rows are the utilities that win in the generated
stylesheet, not the ones written last.

## Warnings

| Notice | Behavior |
| --- | --- |
| Discovery warnings: missing or ambiguous stylesheets, unresolved imports, unsupported JS `@plugin`/`@config`, skipped v3 JavaScript | Under `auto` they never stop formatting. `--verbose` prints the complete list; the notices below print without it, once per project per run, de-duplicated by message. |
| Incomplete design | `Tailwind design is incomplete for <root>: <cause>, so classes it would define are unknown and class lists containing them keep their input order. Use --verbose for details.` `<cause>` is `JavaScript @plugin/@config is not executed` or `part of its stylesheet graph could not be read or resolved`. Suppressed when a v3 notice already reports the same JavaScript cause. |
| v3, native table | `Tailwind v3 order for <root>: the native v3 order is used, and tailwind.config.js is not read, so theme.extend, plugins, prefix/separator and corePlugins are ignored and prefixed class names may be unknown.` followed by `Set tailwind_version = 4 to force the v4 order.` |
| v3, `tailwind_order = rust` | `Tailwind v3 project <root>: tailwind_order = rust uses the built-in v4 order, and tailwind.config.js is not read, so theme.extend, plugins, prefix/separator and corePlugins are ignored and prefixed class names may be unknown.` followed by `Use tailwind_order = auto to sort with the native v3 order instead.` |
| Fallback | `{error}; using the built-in order` |
| `tailwind_order = project` | A missing project order, or a detected v3 project, is a configuration error: exit 1, and the message offers `tailwind_order = auto` or `tailwind_version = 3`. |

## Limitations

| Limitation | Behavior |
| --- | --- |
| No JavaScript execution | `@plugin`, `tailwind.config.js`, v3 `theme.extend`/`presets` and plugin-provided utilities stay invisible; the design system is `ProjectPartial` |
| v3 dynamic variants | `aria-*`, `data-[…]`, `group-*`, `has-*`, `supports-[…]`, `[&…]` order by family rather than by v3's content-dependent order |
| v3 `separator: '_'` | Not modelled; the default `:` is assumed |
| `@theme` variable order | Preserved as written, never sorted: the order is semantic (`reset_theme`, `initial`, `--text-*--line-height` adjacency) |
| Dynamic class expressions | Untouched. HTML bails on a `{` in the value; CSS `@apply` bails on `#{`, `@{` and `$` |
| Single-token class lists in JS/JSX | Not canonicalized: the embedded JS formatter routes a string literal to the sorter only when it contains whitespace, so `<div className="mt-[16px]">` is left alone while `<div class="mt-[16px]">` (HTML) and `@apply mt-[16px]` are rewritten. A trailing space makes the JSX case work, which is a fast-path artefact, not a supported workaround |
| `@apply` conflicts | Sorting an `@apply` list that contains conflicting utilities changes the winner; see the `@apply` section. An `@apply` list should not contain conflicting utilities |
| Candidate discovery | No `extract`-based scan; only configured attributes/functions and `@apply` are read |

## Preset provenance and audit

| Item | Value |
| --- | --- |
| Preset data | `src/engine/preset.rs`, `src/engine/preset_types.rs` (Biome-ported base plus local Tailwind 4.3.5 parity fixes; regenerate only with the dev audit) |
| v3 preset data | `src/engine/preset_v3.rs`, generated from official 3.4.17; see `tests/fixtures/tailwind/README.md` |
| Engine | `src/engine/**`, a port/adaptation of Biome's Tailwind v4 engine |
| Preset source | Biome `crates/biome_tailwind_logic/src/tailwind_v4/tailwind_preset_v4.rs` (base, and property data prior to the local 4.3.5 parity fixes) |
| Tailwind baseline | 4.3.5 for v4; 3.4.17 for the v3 table. Official 4.3.0, 4.3.3, 4.3.4 and 4.3.5 dumps have identical class names/order, variants, roots and theme keys |
| Upstream generator | Biome `pnpm execute:v4` from `packages/tailwindcss-config-analyzer`; no generator runs in this repo |
| Runtime/build Node | None; the presets are compiled in and the native path starts no processes |
| Licenses | Tailwind CSS preset data MIT (Tailwind Labs Inc.); Biome port/preset MIT OR Apache-2.0; see `../THIRD_PARTY_LICENSES.md` |
| Size | `preset.rs` 295,570 B / 6,288 lines; `preset_v3.rs` 1,221 lines / ~70 KB; `preset_types.rs` 11,731 B; `src/engine/**` 630,771 B |
| Data counts | v4: 23,286 classes, 88 variants, 833 preset static entries incl. `@container-normal`, 245 preset functional roots, 890/315 official static/functional roots incl. negative aliases, 359 properties, 401 property signatures, 288 colors |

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
| Parity fixtures | `tests/fixtures/tailwind/order-oracle-v4.json` (compact); `tests/fixtures/tailwind/parity_v4_3_5.json` (broad: 142 passing cases, 0 known gaps, 12 fixed former gaps); `tests/fixtures/tailwind/prefix-oracle-v4.json` (official `prefix(tw)` cases); `tests/fixtures/tailwind/parity_v3_4_17.json` (v3) |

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
| Re-audit against Tailwind 3.4.17 | Dev-only Node: `createContext` + `getClassList`/`getClassOrder`; fixture provenance is in `tests/fixtures/tailwind/parity_v3_4_17.json` |
| Tests | `cargo test -p dotfmt-tailwind` |
| Benchmarks | `cargo bench -p dotfmt-tailwind` |

Release build on the development machine: preset init 8 µs; sorting all 23,286
built-in classes 41 ms; sorting the 4,672-probe corpus 12 ms; 1,000 small class
lists 5.0 ms. Existing fixtures/comments may name 4.3.3 or 4.3.4; the audited
class, variant, root and theme dumps are identical to 4.3.5.
