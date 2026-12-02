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
