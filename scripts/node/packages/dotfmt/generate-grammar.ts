import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

const PACKAGE_ROOT = import.meta.dir;
const SCHEMA_PATH = path.join(PACKAGE_ROOT, "schema.json");
const GRAMMAR_PATH = path.join(PACKAGE_ROOT, "syntaxes/dotfmt.tmLanguage.json");
const LANGUAGE_PATH = path.resolve(
  PACKAGE_ROOT,
  "../../../rust/crates/dotfmt/core/src/language.rs",
);

// a preset name after `=`, or a block of groups
const PRESET_LISTS = ["import_groups"];
const FILE_BLOCKS = ["included_files", "excluded_files", "include", "exclude"];
const COMMENT_START = "(?<![^\\s{}])#";
const VALUE_END = "(?=\\s+#|\\s*(?:\\}|$))";
const NAME_START = "(?<![\\w-])";

// themes color JSON keys to contrast with values; the .json segment reuses that
const KEY_SCOPE = "support.type.property-name.json.dotfmt";
// section color where the theme has one, type color elsewhere
const LANGUAGE_SCOPE = "entity.name.type.dotfmt entity.name.section.dotfmt";
const FILES_SCOPE = "keyword.control.files.dotfmt";
const ENUM_SCOPE = "constant.language.enum.dotfmt";

interface Option {
  type: "boolean" | "integer" | "string" | "array";
  enum?: (string | boolean)[];
}

type Options = Record<string, Option>;

interface Schema {
  global: Options;
  common: Options;
  languages: Record<string, Options>;
}

interface Rule {
  name?: string;
  match?: string;
  begin?: string;
  end?: string;
  include?: string;
  captures?: Record<string, Capture>;
  beginCaptures?: Record<string, Capture>;
  endCaptures?: Record<string, Capture>;
  patterns?: Rule[];
}

interface Capture {
  name?: string;
  patterns?: Rule[];
}

function fail(message: string): never {
  throw new Error(message);
}

function escape(text: string): string {
  return text.replace(/[^A-Za-z0-9_]/g, "\\$&");
}

function alternation(words: readonly string[], dashes: boolean): string {
  const sorted = [...new Set(words)].sort(
    (left, right) => right.length - left.length || left.localeCompare(right),
  );
  if (sorted.length === 0) {
    fail("grammar: empty alternation");
  }
  return sorted
    .map((word) => (dashes ? escape(word).replace(/_/g, "[_-]") : escape(word)))
    .join("|");
}

function languageAliases(): Map<string, string[]> {
  const source = readFileSync(LANGUAGE_PATH, "utf8");
  const body = (marker: string): string => {
    const start = source.indexOf(marker);
    if (start < 0) {
      fail(`grammar: cannot find ${JSON.stringify(marker)} in language.rs`);
    }
    const end = source.indexOf("\n    }\n", start);
    return source.slice(start, end < 0 ? source.length : end);
  };
  const names = new Map<string, string>();
  for (const [, variant, name] of body("pub fn name(").matchAll(
    /Self::(\w+) => "([^"]+)"/g,
  )) {
    names.set(variant!, name!);
  }
  const aliases = new Map<string, string[]>();
  for (const [, variant, list] of body("pub fn aliases(").matchAll(
    /Self::(\w+) => &\[([^\]]*)\]/g,
  )) {
    const name = names.get(variant!);
    if (!name) {
      fail(`grammar: language.rs has aliases for unnamed ${variant}`);
    }
    aliases.set(
      name,
      [...list!.matchAll(/"([^"]+)"/g)].map(([, alias]) => alias!),
    );
  }
  if (aliases.size === 0 || aliases.size !== names.size) {
    fail("grammar: language.rs names and aliases do not line up");
  }
  return aliases;
}

const braces = {
  begin: { name: "punctuation.section.block.begin.dotfmt" },
  end: { name: "punctuation.section.block.end.dotfmt" },
};

function setting(
  keys: string,
  key: Capture | undefined,
  patterns: Rule[],
): Rule {
  return {
    begin: `${NAME_START}(${keys})\\s*(=)[ \\t]*`,
    beginCaptures: {
      ...(key ? { "1": key } : {}),
      "2": { name: "keyword.operator.assignment.dotfmt" },
    },
    end: "(?=(?<=\\s)#|\\})|$",
    patterns,
  };
}

function list(keys: string, items: Rule[]): Rule {
  return {
    begin: `${NAME_START}(${keys})\\s*(\\{)`,
    beginCaptures: { "1": { name: KEY_SCOPE }, "2": braces.begin },
    end: "\\}",
    endCaptures: { "0": braces.end },
    patterns: [{ include: "#comment" }, ...items],
  };
}

function settings(options: Options, items: Rule[]): Rule[] {
  const known = { name: KEY_SCOPE };
  const groups = new Map<string, string[]>();
  for (const [key, option] of Object.entries(options)) {
    if (option.type === "string" && option.enum?.length) {
      const values = alternation(option.enum.map(String), false);
      groups.set(values, [...(groups.get(values) ?? []), key]);
    }
  }
  const rules: Rule[] = [];
  for (const [values, keys] of groups) {
    rules.push(
      setting(alternation(keys, true), known, [
        {
          match: `\\G(?:${values})${VALUE_END}`,
          name: ENUM_SCOPE,
        },
        { include: "#value" },
      ]),
    );
  }
  const isList = (key: string): boolean =>
    options[key]?.type === "array" || PRESET_LISTS.includes(key);
  const lists = Object.keys(options).filter(isList);
  if (lists.length > 0) {
    rules.push(list(alternation(lists, true), items));
  }
  const scalars = Object.keys(options).filter(
    (key) => options[key]?.type !== "array",
  );
  rules.push(
    setting(alternation(scalars, true), known, [{ include: "#value" }]),
    { include: "#unknown-setting" },
  );
  return rules;
}

function block(
  begin: string,
  name: Capture | undefined,
  scope: string,
  patterns: Rule[],
): Rule {
  return {
    name: scope,
    begin,
    beginCaptures: { ...(name ? { "1": name } : {}), "2": braces.begin },
    end: "\\}",
    endCaptures: { "0": braces.end },
    patterns: [
      { include: "#comment" },
      { include: "#files" },
      ...patterns,
      { include: "#unknown-block" },
    ],
  };
}

function grammar(schema: Schema, aliases: Map<string, string[]>): object {
  const language = { name: LANGUAGE_SCOPE };
  const repository: Record<string, Rule> = {
    comment: {
      patterns: [
        {
          name: "comment.block.number-sign.dotfmt",
          begin: `${COMMENT_START}-`,
          beginCaptures: {
            "0": { name: "punctuation.definition.comment.begin.dotfmt" },
          },
          end: "-#",
          endCaptures: {
            "0": { name: "punctuation.definition.comment.end.dotfmt" },
          },
        },
        {
          match: `(${COMMENT_START}).*$`,
          name: "comment.line.number-sign.dotfmt",
          captures: { "1": { name: "punctuation.definition.comment.dotfmt" } },
        },
      ],
    },
    files: {
      name: "meta.block.files.dotfmt",
      begin: `${NAME_START}(${alternation(FILE_BLOCKS, true)})\\s*(\\{)`,
      beginCaptures: {
        "1": { name: FILES_SCOPE },
        "2": braces.begin,
      },
      end: "\\}",
      endCaptures: { "0": braces.end },
      patterns: [
        { include: "#comment" },
        {
          match:
            "(!)?((?:[^\\s#{}!]|\\{[^{}\\n]*\\})(?:[^{}\\n]|\\{[^{}\\n]*\\})*?)(?=\\s+#|\\s*(?:\\}|$))",
          captures: {
            "1": { name: "keyword.control.negation.dotfmt" },
            "2": {
              name: "string.unquoted.pattern.dotfmt",
              patterns: [
                {
                  match: "\\*\\*?|\\?",
                  name: "constant.character.wildcard.dotfmt",
                },
              ],
            },
          },
        },
      ],
    },
    value: {
      patterns: [
        {
          name: "string.quoted.double.dotfmt",
          begin: '\\G"',
          end: '"|$',
          patterns: [
            { match: "\\\\.", name: "constant.character.escape.dotfmt" },
          ],
        },
        {
          name: "string.quoted.single.dotfmt",
          begin: "\\G'",
          end: "'|$",
          patterns: [
            { match: "\\\\.", name: "constant.character.escape.dotfmt" },
          ],
        },
        {
          name: "string.quoted.other.dotfmt",
          begin: "\\G`",
          end: "`|$",
          patterns: [
            { match: "\\\\.", name: "constant.character.escape.dotfmt" },
          ],
        },
        {
          match: `\\G(?:true|false)${VALUE_END}`,
          name: "constant.language.boolean.dotfmt",
        },
        {
          match: `\\G-?\\d+${VALUE_END}`,
          name: "constant.numeric.integer.dotfmt",
        },
        {
          match: `\\G[^\\s#}](?:[^#}\\n]|(?<=\\S)#)*?${VALUE_END}`,
          name: "string.unquoted.value.dotfmt",
        },
      ],
    },
    languages: {
      patterns: [
        {
          match: `${NAME_START}(?:${alternation([...aliases.values()].flat(), false)})(?![\\w-])`,
          ...language,
        },
      ],
    },
    item: {
      match: `[^\\s#{}](?:[^#{}\\n]|(?<=\\S)#|\\{[^{}\\n]*\\})*?${VALUE_END}`,
      name: "string.unquoted.item.dotfmt",
    },
    "unknown-setting": setting("[^\\s={}#]+", undefined, [
      { include: "#value" },
    ]),
    "unknown-block": {
      name: "meta.block.unknown.dotfmt",
      begin: "(?:([^\\s{}=#][^{}=#\\n]*?)\\s*)?(\\{)",
      beginCaptures: { "2": braces.begin },
      end: "\\}",
      endCaptures: { "0": braces.end },
      patterns: [
        { include: "#comment" },
        { include: "#unknown-setting" },
        { include: "#unknown-block" },
      ],
    },
    global: block(
      "()(\\{)",
      undefined,
      "meta.block.global.dotfmt",
      settings(schema.global, [{ include: "#languages" }]),
    ),
  };
  const common = Object.fromEntries(
    Object.entries(schema.common).filter(
      ([key]) => key !== "include" && key !== "exclude",
    ),
  );
  const names = Object.keys(schema.languages).sort();
  for (const name of names) {
    const blocks = aliases.get(name);
    if (!blocks) {
      fail(`grammar: schema.json language ${name} is not in language.rs`);
    }
    repository[`language-${name}`] = block(
      `${NAME_START}(${alternation(blocks, false)})\\s*(\\{)`,
      language,
      `meta.block.language.${name}.dotfmt`,
      settings({ ...common, ...schema.languages[name] }, [
        { include: "#item" },
      ]),
    );
  }
  for (const name of aliases.keys()) {
    if (!(name in schema.languages)) {
      fail(`grammar: language.rs language ${name} is not in schema.json`);
    }
  }
  return {
    $schema:
      "https://raw.githubusercontent.com/martinring/tmlanguage/master/tmlanguage.json",
    name: "dotfmt",
    scopeName: "source.dotfmt",
    patterns: [
      { include: "#comment" },
      { include: "#files" },
      ...names.map((name) => ({ include: `#language-${name}` })),
      {
        name: "meta.block.unknown.dotfmt",
        begin: "([^\\s{}=#][^{}=#\\n]*?)\\s*(\\{)",
        beginCaptures: { "2": braces.begin },
        end: "\\}",
        endCaptures: { "0": braces.end },
        patterns: [
          { include: "#comment" },
          { include: "#unknown-setting" },
          { include: "#unknown-block" },
        ],
      },
      { include: "#global" },
    ],
    repository,
  };
}

function main(): void {
  const args = process.argv.slice(2);
  for (const arg of args) {
    if (arg !== "--check") {
      fail(`unknown argument: ${arg}`);
    }
  }
  const schema = JSON.parse(readFileSync(SCHEMA_PATH, "utf8")) as Schema;
  const next = `${JSON.stringify(grammar(schema, languageAliases()), null, 2)}\n`;
  let current = "";
  try {
    current = readFileSync(GRAMMAR_PATH, "utf8");
  } catch {
    current = "";
  }
  const name = path.relative(PACKAGE_ROOT, GRAMMAR_PATH);
  if (next === current) {
    console.log(`${name}: up to date`);
    return;
  }
  if (args.includes("--check")) {
    console.error(`${name} is stale`);
    console.error("run: bun generate-grammar.ts");
    process.exitCode = 1;
    return;
  }
  writeFileSync(GRAMMAR_PATH, next);
  console.log(`${name}: written`);
}

main();
