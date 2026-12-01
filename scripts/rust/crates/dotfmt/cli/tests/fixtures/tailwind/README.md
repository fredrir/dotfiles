# CLI Tailwind fixtures

Copied into temp projects by `tests/tailwind_css.rs`; never formatted in place.
No Node, npm, or network is required at test time.

| File | Purpose | Provenance |
|---|---|---|
| `globals.css` | v4 entry with valid imports plus intentionally missing `@import`, `@plugin`, `@config`, `@reference`. Checks verbose-only warnings and no hard error. | Authored for dotfmt from Tailwind CSS v4 directive docs (MIT, https://tailwindcss.com/docs/functions-and-directives) |
| `v4-imports.css` | Every valid `@import` option combination through editor mode; custom theme/utility/apply. | Authored for dotfmt from Tailwind CSS v4 import docs (MIT) |
| `style.html` | HTML `<style type="text/tailwindcss">`, class attributes and `prettier-ignore`. | Authored for dotfmt from Tailwind editor-setup docs (MIT, https://tailwindcss.com/docs/editor-setup) |
| `prefix-stylesheet.css` | `@import "tailwindcss" prefix(tw)` project entry with custom theme/utilities/variant. | Authored for dotfmt from Tailwind CSS v4 prefix docs (MIT, https://tailwindcss.com/docs/functions-and-directives#import-instead-of-tailwindcss) |
| `prefix-app.css` | Prefixed `@apply`: variants, important/negative, mixed unknown, dedupe. | Authored for dotfmt from Tailwind CSS v4 prefix docs (MIT) |
| `prefix-page.html`, `prefix-app.tsx` | Prefixed HTML/JSX class and className attributes plus a mixed prefixed/unprefixed unknown case. | Authored for dotfmt from Tailwind CSS v4 prefix docs (MIT) |
| `prefix-component.vue`, `prefix-component.svelte`, `prefix-component.astro` | Prefixed Vue `:class`/`v-bind:class`, Svelte/Astro `class:list` expressions. | Authored for dotfmt from Tailwind CSS v4 prefix docs and ARCH.md contexts (MIT) |
