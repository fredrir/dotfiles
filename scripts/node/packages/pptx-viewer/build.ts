import path from "node:path";
import { $ } from "bun";

const root = import.meta.dir;
const dist = path.join(root, "dist");
const wasm = path.join(dist, "wasm");
const TARGET = "wasm32-unknown-unknown";

async function checkBuildPrerequisites(): Promise<void> {
  const missing: string[] = [];
  if (!Bun.which("wasm-pack")) {
    missing.push(
      "wasm-pack; install it with your package manager (e.g. `pacman -S wasm-pack` or `brew install wasm-pack`)",
    );
  }
  if (Bun.which("rustup")) {
    const installed = await $`rustup target list --installed`.quiet().nothrow();
    if (installed.exitCode === 0) {
      const available = new Set(
        installed.stdout.toString().split(/\r?\n/).filter(Boolean),
      );
      if (!available.has(TARGET)) {
        missing.push(
          `Rust target ${TARGET}; run \`rustup target add ${TARGET}\``,
        );
      }
    }
  }
  if (missing.length > 0) {
    throw new Error(`pptx-viewer cannot build:\n- ${missing.join("\n- ")}`);
  }
}

export async function build(): Promise<void> {
  await checkBuildPrerequisites();
  await $`wasm-pack build --target web --release --out-dir ${wasm} --out-name pptx --locked`.cwd(
    path.resolve(root, "../../../rust/crates/pptx"),
  );

  for (const [format, entries] of [
    ["cjs", ["extension.ts"]],
    ["esm", ["viewer.ts", "worker.js"]],
  ] as const) {
    const bundle = await Bun.build({
      entrypoints: entries.map((name) => path.join(root, "src", name)),
      outdir: dist,
      target: "browser",
      format,
      external: ["vscode"],
      minify: true,
    });
    if (!bundle.success)
      throw new AggregateError(bundle.logs, "Viewer bundle failed");
  }
}

if (import.meta.main) {
  await build();
}
