import { expect, test } from "bun:test";

import { parseLocations } from "./locations";

test("tsc one-line errors", () => {
  expect(
    parseLocations(
      "editor/src/rename.ts(39,5): error TS2345: Argument of type 'string'.\nFound 1 error in 1 file\n\n  1  editor/src/rename.ts:39\n",
    ),
  ).toEqual([
    { path: "editor/src/rename.ts", line: 38, character: 4, severity: "error" },
  ]);
});

test("pretty errors with a location on a later line, skipping notes", () => {
  const output = [
    '5 | export { Dialog } from "./src/lib/dialog";',
    "error: TS2459: Module declares 'Dialog' locally.",
    "    at workspace/index.ts:5:10",
    "",
    "9 | abstract class Dialog {",
    "note: 'Dialog' is declared here.",
    "   at workspace/src/lib/dialog.ts:9:16",
    "",
    "warning: unused",
    "  --> src/main.rs:3:1",
  ].join("\n");
  expect(parseLocations(output)).toEqual([
    { path: "workspace/index.ts", line: 4, character: 9, severity: "error" },
    { path: "src/main.rs", line: 2, character: 0, severity: "warning" },
  ]);
});

test("oxlint default, unix and boxed formats", () => {
  const output = [
    "app/a.ts:13:5: warning eslint(no-unused-vars): Parameter is an error. help: Remove it.",
    "app/b.ts:14:3: Unsafe assignment of an error typed value. [Error/typescript(no-unsafe-assignment)]",
    "app/c.ts:7:10: Unused warning text. [Warning/eslint(no-unused-vars)]",
    "  \u001b[33m⚠\u001b[0m eslint(no-unused-vars): Unused",
    "   ╭─[app/d.ts:1:2]",
    "  × typescript(no-unsafe-call): Unsafe",
    "   ╭─[app/e.ts:3:4]",
    "  help: Narrow it first.",
    "",
    "  ! eslint(no-unused-vars): Unused",
    "   ,-[app/f.ts:7:10]",
    "  help: Consider removing this import.",
    "",
    "  x typescript(no-unsafe-call): Unsafe",
    "   ,-[app/g.ts:1:1]",
  ].join("\n");
  expect(
    parseLocations(output).map(({ path, severity }) => [path, severity]),
  ).toEqual([
    ["app/a.ts", "warning"],
    ["app/b.ts", "error"],
    ["app/c.ts", "warning"],
    ["app/d.ts", "warning"],
    ["app/e.ts", "error"],
    ["app/f.ts", "warning"],
    ["app/g.ts", "error"],
  ]);
});

test("tagged errors, skipping related locations", () => {
  const output = [
    '<error file="workspace/index.ts" line="5" column="10" code="TS2459">',
    '<related file="workspace/src/lib/dialog.ts" line="9" column="16">\'Dialog\' is declared here.</related>',
    "</error>",
  ].join("\n");
  expect(parseLocations(output)).toEqual([
    { path: "workspace/index.ts", line: 4, character: 9, severity: "error" },
  ]);
});
