# PowerPoint Viewer

Open a `.pptx` file in Explorer or choose **Reopen Editor With… → PowerPoint Viewer**. The bundled Rust renderer opens the presentation locally.

| Action | Keys |
| --- | --- |
| Previous / next slide | ← / →, ↑ / ↓, Page Up / Page Down, P / N, or Shift+Space / Space |
| Go to a slide | G, type a slide number, then Enter |
| First / last slide | Home / End |
| Select slide text | Drag across text or double-click a word. Use the standard copy shortcut. |
| Edit a paragraph | Click its text, press F2 or choose **Edit text**, then Enter to apply or Escape to cancel. |
| Save / undo / redo | Use the standard VS Code commands. |
| Compare with Git | Open the repository in VS Code and choose **Compare with HEAD**. Both panes follow the same slide number and include additions and removals at the end of the deck. |

Slides are static previews. Font substitution and advanced effects can change their appearance. The viewer supports files up to 128 MiB.

## Build

From `scripts/node`, with Bun, Rust, and `wasm-pack` on PATH:

```sh
bun install --frozen-lockfile
bun run --cwd packages/pptx-viewer package
```

Install `packages/pptx-viewer/pptx-viewer.vsix` with **Extensions: Install from VSIX…**.
