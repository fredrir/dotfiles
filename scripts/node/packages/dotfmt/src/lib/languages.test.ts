import { describe, expect, test } from "bun:test";

import {
  LANGUAGES,
  SELECTOR,
  enabledFormatterLanguages,
} from "./languages";

describe("Tailwind CSS language mode", () => {
  test("is part of the extension language list", () => {
    expect(LANGUAGES).toContain("tailwindcss");
  });

  test("is selected for files and untitled buffers", () => {
    for (const scheme of ["file", "untitled"]) {
      expect(SELECTOR).toContainEqual({ scheme, language: "tailwindcss" });
    }
  });

  test("keeps the *.css file selector", () => {
    const patterns = SELECTOR.filter(
      (filter) => filter.scheme === "file" && filter.pattern,
    ).map((filter) => filter.pattern);
    expect(
      patterns.some(
        (pattern) => typeof pattern === "string" && pattern.includes("css"),
      ),
    ).toBe(true);
  });

  test("is enabled with the CSS formatter when the language is installed", () => {
    expect(enabledFormatterLanguages(["css"], ["css", "tailwindcss"])).toContain(
      "tailwindcss",
    );
    expect(enabledFormatterLanguages(["css"], ["css"])).not.toContain(
      "tailwindcss",
    );
  });
});

describe("TypeScript and JavaScript", () => {
  const ids = [
    "javascript",
    "javascriptreact",
    "typescript",
    "typescriptreact",
  ];

  test("are not selected by language", () => {
    for (const language of ids) {
      expect(LANGUAGES).not.toContain(language);
      expect(SELECTOR.some((filter) => filter.language === language)).toBe(
        false,
      );
    }
  });

  test("are not selected by filename", () => {
    const patterns = SELECTOR.flatMap((filter) =>
      typeof filter.pattern === "string" ? [new Bun.Glob(filter.pattern)] : [],
    );
    const selected = (file: string) =>
      patterns.some((pattern) => pattern.match(file));
    expect(selected("src/app.css")).toBe(true);
    for (const extension of [
      "ts",
      "tsx",
      "mts",
      "cts",
      "js",
      "jsx",
      "mjs",
      "cjs",
    ]) {
      expect(selected(`src/app.${extension}`)).toBe(false);
    }
  });

  test("never get dotfmt as their default formatter", () => {
    expect(
      enabledFormatterLanguages(
        ["css", "javascript", "typescript"],
        ["css", ...ids],
      ),
    ).toEqual(["css"]);
  });
});

describe("VS Code user data files", () => {
  test("are selected by language", () => {
    for (const language of ["json", "jsonc", "instructions", "prompt"]) {
      expect(SELECTOR).toContainEqual({ scheme: "vscode-userdata", language });
    }
  });
});

describe("dotfmt config language", () => {
  test("is selected for files and untitled buffers", () => {
    for (const scheme of ["file", "untitled"]) {
      expect(SELECTOR).toContainEqual({ scheme, language: "dotfmt" });
    }
  });

  test("is enabled with the conf formatter", () => {
    expect(enabledFormatterLanguages(["conf"], ["dotfile", "dotfmt"])).toEqual([
      "dotfile",
      "dotfmt",
    ]);
  });
});
