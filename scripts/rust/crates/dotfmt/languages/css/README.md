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
| v3 | Conservative native fallback; `@tailwind` is a marker |
| `@apply` | Sorted by default (`tailwind_apply = true`) |
| Dedupe | Known duplicates removed by default (`tailwind_dedupe = true`) |
| Merge | Off by default; opt-in conservative Rust merge |
| Canonicalize | Off by default; opt-in conservative rewrites |
| Preserve | Whitespace and duplicates off by default |
| Limits | `@plugin`/`tailwind.config.js` are not executed; regex names unsupported |

| Setting | Default |
| --- | --- |
| `tailwind` | `auto` |
| `tailwind_order` | `auto` |
| `tailwind_dedupe` | `true` |
| `tailwind_merge` | `false` |
| `tailwind_canonicalize` | `false` |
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
