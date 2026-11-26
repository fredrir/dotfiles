import path from "node:path";
import { $ } from "bun";

const root = import.meta.dir;
const dist = path.join(root, "dist");
const wasm = path.join(dist, "wasm");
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
