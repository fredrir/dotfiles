// Dev-only generator for `src/engine/preset_v3.rs` (the native v3 rank table).
//
// Nothing in `tailwind/src/**` runs a process: this script is an authoring tool.
// It needs official `tailwindcss@3.4.17` (and Node) and is never invoked by
// `cargo test`.
//
//   npm install --no-save tailwindcss@3.4.17
//   DOTFMT_TAILWIND_V3_MODULE=./node_modules \
//     node tests/fixtures/tailwind/generate_preset_v3.mjs \
//     | rustfmt --edition 2024 > src/engine/preset_v3.rs
//
// That command reproduces the committed table byte for byte (1,221 lines /
// 69,667 B); see `README.md`. Tailwind CSS is MIT licensed (Tailwind Labs Inc.).
//
// What it reads from `tailwindcss@3.4.17`, and why:
//
// | Source                        | Becomes                                             |
// | ----------------------------- | --------------------------------------------------- |
// | `candidateRuleMap`            | which key is a static utility and which a functional |
// |                               | root, and the plugin offset that registers it        |
// | `getClassList()`              | the expanded class list, i.e. every known value      |
// | `getClassOrder`/`offsets.sort`| the plugin branch one class actually resolves to     |
// | `offsets.variantOffsets`      | the variant bit index                                |
//
// A plugin offset is `layer_position * 1_000_000 + sort.index`; one
// `matchUtilities`/`addUtilities` call has one offset, so a value is never
// ranked. `tests/v3_parity.rs` re-measures the result against official
// `getClassOrder` for all 11,344 default classes; this script only copies the
// offsets and value sets out of Tailwind.

import { createRequire } from 'node:module'
import { resolve } from 'node:path'

const require = createRequire(import.meta.url)
const moduleRoot = process.env.DOTFMT_TAILWIND_V3_MODULE
const load = (specifier) =>
  require(moduleRoot ? resolve(moduleRoot, specifier) : specifier)

const { createContext } = load('tailwindcss/lib/lib/setupContextUtils')
const { generateRules } = load('tailwindcss/lib/lib/generateRules')
const resolveConfig = load('tailwindcss/resolveConfig')
const tailwindVersion = load('tailwindcss/package.json').version
if (tailwindVersion !== '3.4.17') {
  throw new Error(
    `generate_preset_v3.mjs needs tailwindcss@3.4.17, got ${tailwindVersion}`,
  )
}

const context = createContext(resolveConfig({ content: [], plugins: [] }))

/// `layer_position * 1_000_000 + sort.index`, the plugin offset v3 compares.
const LAYER = { defaults: 0, base: 1, components: 2, utilities: 3 }
const offsetOf = (meta) => LAYER[meta.layer] * 1_000_000 + Number(meta.sort.index)

// 1. Statics and functional roots, from the registered candidate rule map.
const rules = new Map()
for (const [key, entries] of context.candidateRuleMap) {
  if (typeof key !== 'string' || key === '*') continue
  rules.set(
    key,
    entries.map(([meta, rule]) => ({
      rank: offsetOf(meta),
      functional: typeof rule === 'function',
    })),
  )
}
const statics = new Set()
const functional = new Map()
for (const [key, entries] of rules) {
  if (entries.some((entry) => entry.functional)) functional.set(key, entries)
  else statics.add(key)
}

// 2. The plugin branch of every expanded class: generate that class's rules and
//    read the sort index of the first one (one plugin owns a candidate).
const classList = context.getClassList()
const branchIndex = new Map()
for (const name of classList) {
  const generated = generateRules(new Set([name]), context)
  branchIndex.set(
    name,
    generated.length
      ? Number(context.offsets.sort(generated.slice())[0][0].index)
      : null,
  )
}

const staticRanks = {}
// root -> Map(rank -> Set(value)), where the bare value is `''`.
const rootBranches = new Map()
const negativeRoots = new Set()
for (const name of classList) {
  if (statics.has(name)) {
    staticRanks[name] = rules.get(name)[0].rank
    continue
  }
  const negative = name.startsWith('-')
  const body = negative ? name.slice(1) : name
  // The longest registered key that name starts with, at a value boundary.
  let root = null
  for (const candidate of functional.keys()) {
    if (
      body === candidate ||
      body.startsWith(`${candidate}-`) ||
      body.startsWith(`${candidate}/`) ||
      body.startsWith(`${candidate}[`)
    ) {
      if (!root || candidate.length > root.length) root = candidate
    }
  }
  if (!root) throw new Error(`no functional root for ${name}`)
  const rest = body.slice(root.length)
  const value = rest.startsWith('-') ? rest.slice(1) : rest
  if (negative) negativeRoots.add(root)
  const index = branchIndex.get(name)
  const branch = functional
    .get(root)
    .find((entry) => entry.rank % 1_000_000 === index)
  if (!branch) throw new Error(`no plugin branch for ${name} (offset ${index})`)
  if (!rootBranches.has(root)) rootBranches.set(root, new Map())
  const branches = rootBranches.get(root)
  if (!branches.has(branch.rank)) branches.set(branch.rank, new Set())
  branches.get(branch.rank).add(value)
}

// 3. The default palette is the value set of `divide`'s colour branch.
const colours = new Set(rootBranches.get('divide').values().next().value)
const isColour = (value) => colours.has(value)
const isPercentage = (value) => /^[0-9.]+%$/.test(value)

function classify(values) {
  const nonEmpty = [...values].filter((value) => value !== '')
  const bare = values.has('')
  if (nonEmpty.length && nonEmpty.every(isColour)) return { kind: 'colour', bare }
  if (nonEmpty.length && nonEmpty.every(isPercentage)) {
    return { kind: 'percentage', bare }
  }
  return { kind: 'keywords', bare, values: [...values].sort() }
}

const roots = {}
for (const [root, branches] of rootBranches) {
  roots[root] = {
    branches: [...branches]
      .map(([rank, values]) => ({ rank, ...classify(values) }))
      .sort((one, two) => one.rank - two.rank),
    negative: negativeRoots.has(root),
  }
}

// 4. Variant bit index from `offsets.variantOffsets`.
const variants = {}
for (const [name, offset] of context.offsets.variantOffsets) {
  let rest = BigInt(offset)
  let bit = 0
  while (rest > 1n) {
    if (rest % 2n !== 0n) throw new Error(`non-power-of-two variant bit ${name}`)
    rest >>= 1n
    bit += 1
  }
  variants[name] = bit
}

// 5. Emit the Rust table. Formatting is rustfmt's job (see the header).
//    Arbitrary-value tags per (root, rank): the CSS kind the plugin's
//    `matchUtilities` types accept, used to pick a branch for `border-[3px]`.
//    Hand-verified once against official 3.4.17 and stable across versions of
//    this table; every other branch takes any arbitrary value.
const TAG = {
  bg: { 3000309: 'Colour', 3000311: 'Image', 3000322: 'Size', 3000330: 'Position' },
  from: { 3000312: 'Colour', 3000313: 'Percentage' },
  via: { 3000314: 'Colour', 3000315: 'Percentage' },
  to: { 3000316: 'Colour', 3000317: 'Percentage' },
  stroke: { 3000341: 'Colour', 3000342: 'Length' },
  font: { 3000368: 'Family', 3000370: 'Any' },
  text: { 3000369: 'Length', 3000388: 'Colour' },
  decoration: { 3000394: 'Colour', 3000400: 'Length' },
  shadow: { 3000443: 'Shadow', 3000444: 'Colour' },
  outline: { 3000446: 'Any', 3000450: 'Length', 3000452: 'Colour' },
  ring: { 3000453: 'Length', 3000455: 'Colour' },
  'ring-offset': { 3000457: 'Length', 3000458: 'Colour' },
}
for (const root of [
  'border',
  'border-x',
  'border-y',
  'border-s',
  'border-e',
  'border-t',
  'border-r',
  'border-b',
  'border-l',
]) {
  TAG[root] = {
    3000296: 'Length',
    3000297: 'Length',
    3000298: 'Length',
    3000305: 'Colour',
    3000306: 'Colour',
    3000307: 'Colour',
  }
}

// Keyword sets are shared by content: `p`, `m`, `gap` and 33 more use set 0.
const setIndex = new Map()
const keywordSets = []
const setIndexFor = (values) => {
  const key = values.join('\u0000')
  if (setIndex.has(key)) return setIndex.get(key)
  const index = keywordSets.length
  setIndex.set(key, index)
  keywordSets.push(values)
  return index
}

let branches = 0
const rootLines = Object.entries(roots)
  .sort(([one], [two]) => (one < two ? -1 : one > two ? 1 : 0))
  .map(([root, info]) => {
    const rendered = info.branches.map((branch) => {
      branches += 1
      const tag = TAG[root]?.[branch.rank] ?? 'Any'
      const arbitrary = `V3Arbitrary::${tag}`
      if (branch.kind === 'colour') {
        return `V3Branch { rank: ${branch.rank}u32, values: V3Values::Colour, arbitrary: ${arbitrary} }`
      }
      if (branch.kind === 'percentage') {
        return `V3Branch { rank: ${branch.rank}u32, values: V3Values::Percentage, arbitrary: ${arbitrary} }`
      }
      return `V3Branch { rank: ${branch.rank}u32, values: V3Values::Keywords(${setIndexFor(branch.values)}), arbitrary: ${arbitrary} }`
    })
    return `    ${JSON.stringify(root)} => V3Root { branches: &[${rendered.join(', ')}], negative: ${info.negative} },`
  })

const staticLines = []
let buffer = []
for (const [name, rank] of Object.entries(staticRanks).sort(([one], [two]) =>
  one < two ? -1 : one > two ? 1 : 0,
)) {
  buffer.push(`${JSON.stringify(name)} => ${rank}u32,`)
  if (buffer.length === 4) {
    staticLines.push(`    ${buffer.join(' ')}`)
    buffer = []
  }
}
if (buffer.length) staticLines.push(`    ${buffer.join(' ')}`)

const keywordSetLines = []
for (const [index, values] of keywordSets.entries()) {
  const lines = []
  buffer = []
  for (const value of values) {
    buffer.push(`${JSON.stringify(value)},`)
    if (buffer.length === 9) {
      lines.push(`        ${buffer.join(' ')}`)
      buffer = []
    }
  }
  if (buffer.length) lines.push(`        ${buffer.join(' ')}`)
  keywordSetLines.push(`    // ${index}\n    &[\n${lines.join('\n')}\n    ],`)
}

const colourLines = []
buffer = []
for (const colour of [...colours].sort()) {
  buffer.push(`${JSON.stringify(colour)},`)
  if (buffer.length === 10) {
    colourLines.push(`    ${buffer.join(' ')}`)
    buffer = []
  }
}
if (buffer.length) colourLines.push(`    ${buffer.join(' ')}`)

const variantLines = []
buffer = []
for (const [name, bit] of Object.entries(variants).sort(
  ([, one], [, two]) => one - two,
)) {
  buffer.push(`${JSON.stringify(name)} => ${bit}u16,`)
  if (buffer.length === 5) {
    variantLines.push(`    ${buffer.join(' ')}`)
    buffer = []
  }
}
if (buffer.length) variantLines.push(`    ${buffer.join(' ')}`)

const out = `//! Tailwind CSS v3.4.17 default-ordering data (generated, do not hand-edit).
//!
//! Source: official \`tailwindcss@3.4.17\` (\`resolveConfig({})\` -> \`createContext\`
//! -> \`candidateRuleMap\` / \`getClassList\` / \`offsets\`), read with the dev-only
//! script \`tests/fixtures/tailwind/generate_preset_v3.mjs\`. See
//! \`tests/fixtures/tailwind/README.md\` for the measured ordering mechanism.
//!
//! v3 orders a candidate by its generating plugin, then by plain ASCII byte
//! order; values are never ranked. \`rank\` is therefore a plugin position
//! (\`layer_position * 1_000_000 + sort.index\`), shared by every value of one
//! \`matchUtilities\`/\`addUtilities\` call. A functional root appears once per
//! plugin that registers it: \`border\` has a width branch and a colour branch.
//!
//! Tailwind CSS is MIT licensed (Tailwind Labs Inc.).

use phf::{phf_map, phf_set};

use super::v3_order::{V3Arbitrary, V3Branch, V3Root, V3Values};

/// \`layer_position * 1_000_000 + sort.index\`, where layer positions are
/// \`defaults 0\`, \`base 1\`, \`components 2\`, \`utilities 3\`.
pub(super) const V3_UTILITIES_LAYER: u32 = 3_000_000;

/// The built-in v3 plugin rank of each static utility, by exact class name.
pub(super) static V3_STATIC_RANKS: phf::Map<&'static str, u32> = phf_map! {
${staticLines.join('\n')}
};

/// The built-in v3 plugin rank of each functional root.
///
/// A root with several branches is shared by several plugins (\`border\` is both
/// \`borderWidth\` and \`borderColor\`); branches are ordered by rank and the first
/// one whose value set accepts the value decides the rank.
pub(super) static V3_ROOTS: phf::Map<&'static str, V3Root> = phf_map! {
${rootLines.join('\n')}
};

/// Keyword value sets, shared between roots (\`p\`, \`m\`, \`gap\` and 33 more all
/// use set 0).
pub(super) static V3_KEYWORD_SETS: &[&[&str]] = &[
${keywordSetLines.join('\n')}
];

/// The v3 default colour keys (\`--color-*\` equivalents).
pub(super) static V3_COLOURS: phf::Set<&'static str> = phf_set! {
${colourLines.join('\n')}
};

/// The bit position of each built-in v3 variant (\`reservedVariantBits\` order).
pub(super) static V3_VARIANTS: phf::Map<&'static str, u16> = phf_map! {
${variantLines.join('\n')}
};
`

process.stdout.write(out)
process.stderr.write(
  `tailwindcss ${tailwindVersion}: ${Object.keys(staticRanks).length} statics, ` +
    `${Object.keys(roots).length} roots, ${branches} branches, ` +
    `${keywordSets.length} keyword sets (${keywordSets.reduce((total, values) => total + values.length, 0)} values), ` +
    `${colours.size} colours, ${Object.keys(variants).length} variants\n`,
)
