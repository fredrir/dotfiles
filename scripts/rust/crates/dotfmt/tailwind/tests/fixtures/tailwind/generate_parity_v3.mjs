// Dev-only fixture generator for `parity_v3_4_17.json`.
//
// Nothing in `tailwind/src/**` runs a process: this script is an authoring tool.
// It needs official `tailwindcss@3.4.17` (and Node) and is never invoked by
// `cargo test` unless someone opts in with `DOTFMT_NODE_ORACLE=1`.
//
//   npm install --no-save tailwindcss@3.4.17
//   DOTFMT_TAILWIND_V3_MODULE=./node_modules \
//     node tests/fixtures/tailwind/generate_parity_v3.mjs > \
//     tests/fixtures/tailwind/parity_v3_4_17.json
//
// Tailwind CSS is MIT licensed (Tailwind Labs Inc.).

import { createRequire } from 'node:module'
import { dirname, resolve } from 'node:path'

const require = createRequire(import.meta.url)
const moduleRoot = process.env.DOTFMT_TAILWIND_V3_MODULE
const load = (specifier) =>
  require(moduleRoot ? resolve(moduleRoot, specifier) : specifier)

const { createContext } = load('tailwindcss/lib/lib/setupContextUtils')
const resolveConfig = load('tailwindcss/resolveConfig')
const tailwindVersion = load('tailwindcss/package.json').version

const context = createContext(resolveConfig({ content: [], plugins: [] }))
// Capture the registered variants before any probe registers a dynamic one
// (`min-[400px]`, `[&>*]`, `aria-checked` are recorded on first use).
const variants = [...context.offsets.variantOffsets.keys()]
const classList = context.getClassList()

/** The Prettier-plugin ordering semantics: unknown first, stable, dedupe known, ellipsis last. */
function officialOrder(list) {
  const order = new Map(context.getClassOrder(list))
  const isEllipsis = (name) => name === '...' || name === '…'
  const sorted = list
    .map((name, index) => ({ name, order: order.get(name), index }))
    .sort((a, b) => {
      const aEllipsis = isEllipsis(a.name)
      const bEllipsis = isEllipsis(b.name)
      if (aEllipsis || bEllipsis) return aEllipsis && bEllipsis ? 0 : aEllipsis ? 1 : -1
      if (a.order === b.order) return 0
      if (a.order === null) return -1
      if (b.order === null) return 1
      return a.order < b.order ? -1 : 1
    })
  const seen = new Set()
  const out = []
  for (const { name, order: value } of sorted) {
    if (value === null) {
      out.push(name)
      continue
    }
    if (seen.has(name)) continue
    seen.add(name)
    out.push(name)
  }
  return out
}

const classes = officialOrder(classList)
const cases = []
const add = (name, input) => {
  const expected = officialOrder(input.split(/\s+/).filter(Boolean)).join(' ')
  cases.push({ name, input, expected })
}

// 1. Documented v3-vs-v4 divergences (the v3 expected strings).
add('display-chain', 'hidden grid inline-flex flex inline-block block')
add('position-chain', 'sticky relative absolute fixed static')
add('visibility-chain', 'collapse invisible visible')
add('align-items', 'items-center items-end items-start')
add('text-align', 'text-right text-center text-left')
add('flex-direction', 'flex-col-reverse flex-col flex-row-reverse flex-row')
add('multi-digit-spacing', 'p-2 p-10 p-96 p-0.5 p-px p-1.5')
add('multi-digit-inset', 'inset-2 inset-10 inset-1/2')
add('multi-digit-opacity', 'opacity-50 opacity-5 opacity-100 opacity-10')
add('multi-digit-leading', 'leading-4 leading-3 leading-10')
add('multi-digit-top', 'top-2 top-10 top-auto top-full')
add('multi-digit-gap', 'gap-2 gap-10 gap-0.5 gap-px')
add('negative-then-positive', 'mt-2 -mt-2 -mt-4 m-2 -m-2')

// 2. One shuffled sample per family, so every root is covered by a list case.
const byRoot = new Map()
for (const name of classList) {
  const match = /^-?([a-z]+)/.exec(name)
  const root = match ? match[1] : name
  if (!byRoot.has(root)) byRoot.set(root, [])
  byRoot.get(root).push(name)
}
let familyIndex = 0
for (const [root, members] of [...byRoot].sort(([a], [b]) => (a < b ? -1 : 1))) {
  if (members.length < 2) continue
  // Shuffle deterministically: take a stride coprime with the length.
  const stride = members.length > 2 ? 3 : 1
  const sample = []
  for (let i = 0; i < Math.min(members.length, 6); i++) {
    sample.push(members[(i * stride + 1) % members.length])
  }
  const unique = [...new Set(sample)]
  if (unique.length < 2) continue
  add(`family-${root}-${familyIndex++}`, unique.join(' '))
}

// 3. Same-family pairs that v3 orders the other way round from ASCII across
//    plugin boundaries (`p-*` before `px-*` before `pt-*`, `size` before `h`).
for (const pair of [
  'p-4 px-2 pt-2',
  'm-4 mx-2 mt-2',
  'w-4 h-4 size-4',
  'border-2 border-t-2 border-t-red-500 border-red-500',
  'rounded rounded-t rounded-tl',
  'inset-4 inset-x-2 inset-t-2 top-2',
  'text-sm text-red-500 text-left',
  'bg-white bg-gradient-to-r bg-auto bg-bottom',
  'shadow-lg shadow-red-500',
  'ring-2 ring-red-500 ring-offset-2 ring-offset-red-500',
  'outline outline-2 outline-red-500',
  'stroke-2 stroke-red-500',
  'font-sans font-bold',
  'decoration-2 decoration-red-500',
  'from-red-500 from-25%',
  'flex flex-1',
  'order-first order-1 order-none',
  'blur-0 blur-sm blur-none',
]) {
  add(`shared-root-${pair.replace(/\s+/g, '_')}`, pair)
}

// 4. Cross-family pairs whose official order contradicts ASCII, sampled from
//    the full list: this is what proves the plugin rank dominates the tiebreak.
let crossFamily = 0
for (let i = 0; i + 1 < classes.length && crossFamily < 40; i++) {
  const a = classes[i]
  const b = classes[i + 1]
  if (a > b) {
    add(`cross-family-${crossFamily++}`, `${b} ${a}`)
  }
}

// 5. Arbitrary values still resolve in v3 mode.
for (const input of [
  'w-4 w-[10px] p-2 p-[3px]',
  'bg-[#fff] bg-white',
  'border-[3px] border-[#fff] border-2 border-red-500',
  'text-[14px] text-red-500 text-sm',
  'w-1/2 w-[50%] w-full',
  'inset-[3px] inset-4',
  'grid-cols-[1fr_2fr] grid-cols-3',
  'bg-[url(foo.png)] bg-[#fff] bg-white',
  'content-["hello"] content-none',
  'translate-x-[3px] translate-x-4',
]) {
  add(`arbitrary-${input.replace(/[^a-z0-9]+/gi, '_')}`, input)
}

// 6. v3-only classes.
for (const input of [
  'bg-opacity-50 opacity-50',
  'text-opacity-75 text-red-500',
  'divide-opacity-50 divide-red-500',
  'border-opacity-50 border-red-500',
  'ring-opacity-50 ring-red-500',
  'placeholder-opacity-50 placeholder-red-500',
  'order-first order-last order-none order-1',
  'blur-0 blur-none blur-sm',
  'backdrop-blur-0 backdrop-blur-sm',
]) {
  add(`v3-only-${input.replace(/[^a-z0-9]+/gi, '_')}`, input)
}

// 7. Variants.
for (const input of [
  'md:flex hover:flex flex',
  'lg:p-4 md:p-4 sm:p-4 2xl:p-4',
  'dark:bg-black hover:bg-white bg-red-500',
  'hover:md:flex md:hover:flex',
  'group-hover:flex peer-focus:flex',
  'focus-visible:ring-2 focus:ring-2 ring-2',
  'aria-checked:bg-red-500 data-[state=open]:bg-red-500',
  'min-[400px]:flex sm:flex max-md:flex',
  'first:pt-0 last:pb-0',
  'before:content-none after:content-none',
  '[&>*]:p-2 [&:hover]:p-4',
  'sm:hover:bg-red-500 hover:sm:bg-red-500',
]) {
  add(`variant-${input.replace(/[^a-z0-9]+/gi, '_')}`, input)
}

// 8. Unknowns hoist to the front, matching official v3 (`null` order).
for (const input of [
  'custom p-4 flex',
  'zzz aaa p-4',
  'flex!! p-4',
  'p-1.1 p-4',
  'z-100 z-50',
  '... p-4 m-2',
  '… ... p-4',
]) {
  add(`unknown-${input.replace(/[^a-z0-9]+/gi, '_')}`, input)
}

// 9. Important and modifiers.
for (const input of [
  '!p-4 p-4 m-2',
  '!flex flex',
  'bg-red-500/50 bg-red-500/25 bg-red-500',
  'p-4 p-4 m-2',
  'text-lg/8 text-lg text-sm',
]) {
  add(`modifier-${input.replace(/[^a-z0-9]+/gi, '_')}`, input)
}

const fixture = {
  provenance: {
    generator:
      'tailwindcss createContext(resolveConfig({content:[]})).getClassOrder / getClassList, ' +
      'ordered with prettier-plugin-tailwindcss semantics (unknown first stable, dedupe known, ellipsis last)',
    tailwindcss: tailwindVersion,
    node: process.version,
    module:
      'tailwindcss@3.4.17 installed with `npm install --no-save tailwindcss@3.4.17` ' +
      'and pointed at by DOTFMT_TAILWIND_V3_MODULE',
    script: 'tests/fixtures/tailwind/generate_parity_v3.mjs',
    command:
      'DOTFMT_TAILWIND_V3_MODULE=./node_modules node tests/fixtures/tailwind/generate_parity_v3.mjs > tests/fixtures/tailwind/parity_v3_4_17.json',
    date: new Date().toISOString().slice(0, 10),
    license: 'MIT (Tailwind CSS, Tailwind Labs Inc.)',
  },
  class_count: classes.length,
  classes,
  cases,
  variants,
}

process.stdout.write(JSON.stringify(fixture))
