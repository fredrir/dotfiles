# dotfmt-css

CSS, SCSS, Sass and Less formatting via [`malva`](https://github.com/g-plane/malva),
including Tailwind v4 `@theme`/`@utility`/`@custom-variant`, nesting,
`@container`, `@property`, `@starting-style`, `@apply` class sorting and
`prettier-ignore`.

```rust
let output = dotfmt_css::format(
    Path::new("src/app.css"),
    input,
    &dotfmt_css::Config::default(),
    dotfmt_css::Dialect::Auto,
)?;
```

## Dialects

| Dialect | Behavior |
| --- | --- |
| `auto` | Reads the extension and strong Tailwind v4 markers in the source |
| `css` (`pcss`) | Plain CSS |
| `tailwindcss` (`tailwind`) | Tailwind v4 syntax with native theme/content discovery |
| `scss`, `sass`, `less` | Their respective syntaxes |

## Tailwind

| Area | Behavior |
| --- | --- |
| Engine | Native Rust v4 engine; no Node, network or project JavaScript |
| CSS-first | `@theme`, `@utility`, `@custom-variant`, `@apply`, `@reference` |
| v3 | Native v3 order table; `@tailwind` is a marker |
| `@apply` | Sorted by default (`tailwind_apply = true`). Sorting a list that contains conflicting utilities changes which declaration wins (`@apply text-sm text-lg` → `@apply text-lg text-sm`, 1.125rem → 0.875rem; `@apply flex block` → `@apply block flex`), because inside `@apply` no generated-stylesheet order arbitrates. Not new, and upstream sorts the same way: an `@apply` list should not contain conflicting utilities |
| Dedupe | Known duplicates removed by default (`tailwind_dedupe = true`) |
| Merge | Off by default; opt-in property-set merge, needs a design system |
| Canonicalize | Off by default; opt-in rewrites; `tailwind_collapse`/`tailwind_collapse_logical` imply it |
| Preserve | Whitespace and duplicates off by default |
| Limits | `@plugin`/`tailwind.config.js` are not executed; no `extract`-based candidate discovery. Single-token class lists in JS/JSX are not canonicalized: only string literals that contain whitespace reach the sorter, so `<div className="mt-[16px]">` is left alone while HTML `class` and `@apply mt-[16px]` are rewritten |

| Setting | Default |
| --- | --- |
| `tailwind` | `auto` |
| `tailwind_order` | `auto` |
| `tailwind_version` | `auto` |
| `tailwind_dedupe` | `true` |
| `tailwind_merge` | `false` |
| `tailwind_canonicalize` | `false` |
| `tailwind_collapse` | `false` |
| `tailwind_collapse_logical` | `false` |
| `tailwind_apply` | `true` |
| `tailwind_preserve_whitespace` | `false` |
| `tailwind_preserve_duplicates` | `false` |
| `tailwind_stylesheet` | discovered |
| `tailwind_config` | discovered |

Layout defaults match Prettier CSS: 80 columns, two spaces, lowercase hex and
double quotes. Declarations are never reordered unless `declaration_order` is
explicitly enabled. Syntax errors are reported with line/column and leave the
file untouched.

Tests: `cargo test -p dotfmt-css`; benchmarks: `cargo bench -p dotfmt-css`;
fuzzing: `fuzz/README.md`.
