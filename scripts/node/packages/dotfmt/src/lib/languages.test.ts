import { describe, expect, test } from "bun:test";

import manifest from "../../package.json";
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

describe("SSH config language", () => {
  const ssh = manifest.contributes.languages.find(
    (language) => language.id === "ssh_config",
  );
  const patterns = [
    ...(ssh?.filenames ?? []).map((name) => `**/${name}`),
    ...(ssh?.filenamePatterns ?? []),
  ].map((pattern) => new Bun.Glob(pattern));
  const detected = (file: string) =>
    patterns.some((pattern) => pattern.match(file));

  test("is detected for every file dotfmt formats as SSH", () => {
    for (const file of [
      "/etc/ssh/ssh_config",
      "/etc/ssh/sshd_config",
      "/home/u/.ssh/config",
      "/home/u/.ssh/config.d/50-servers",
      "/home/u/dotfiles/shared/ssh/config",
      "/home/u/dotfiles/macos/ssh/config.d/95-defaults.macos",
    ]) {
      expect(detected(file)).toBe(true);
    }
  });

  test("leaves other config files and keys alone", () => {
    for (const file of [
      "/home/u/.config/git/config",
      "/home/u/project/config",
      "/home/u/project/config.d/50-servers",
      "/home/u/.ssh/id_ed25519",
      "/home/u/.ssh/known_hosts",
      "/home/u/.ssh/config.d/nested/50-servers",
    ]) {
      expect(detected(file)).toBe(false);
    }
  });

  test("is selected and enabled with the ini formatter", () => {
    for (const scheme of ["file", "untitled"]) {
      expect(SELECTOR).toContainEqual({ scheme, language: "ssh_config" });
    }
    expect(enabledFormatterLanguages(["ini"], ["ini", "ssh_config"])).toEqual([
      "ini",
      "ssh_config",
    ]);
  });
});

describe("extension manifest", () => {
  test("activates for every formatter language", () => {
    for (const language of LANGUAGES) {
      expect(manifest.activationEvents).toContain(`onLanguage:${language}`);
    }
  });
});
