import * as vscode from "vscode";

import { Presentation, readHead } from "./document";

export function activate(context: vscode.ExtensionContext): void {
  const dist = vscode.Uri.joinPath(context.extensionUri, "dist");
  const media = vscode.Uri.joinPath(context.extensionUri, "media");
  const edits = new vscode.EventEmitter<
    vscode.CustomDocumentEditEvent<Presentation>
  >();
  context.subscriptions.push(edits);
  const provider: vscode.CustomEditorProvider<Presentation> = {
    onDidChangeCustomDocument: edits.event,
    saveCustomDocument: (doc, token) => doc.write(doc.uri, token),
    saveCustomDocumentAs: (doc, destination, token) =>
      doc.write(destination, token),
    async revertCustomDocument(doc, token) {
      const revision = doc.revision;
      const bytes = await vscode.workspace.fs.readFile(doc.uri);
      if (token.isCancellationRequested || revision !== doc.revision)
        throw new vscode.CancellationError();
      doc.revert(new Uint8Array(bytes).buffer);
    },
    async backupCustomDocument(doc, { destination }, token) {
      await vscode.workspace.fs.createDirectory(
        vscode.Uri.joinPath(destination, ".."),
      );
      await doc.write(destination, token);
      return {
        id: destination.toString(),
        delete: () => {
          void vscode.workspace.fs
            .delete(destination)
            .then(undefined, (error: unknown) => {
              if (!(
                error instanceof vscode.FileSystemError &&
                error.code === "FileNotFound"
              ))
                console.warn("PowerPoint backup cleanup failed", error);
            });
        },
      };
    },
    async openCustomDocument(uri, openContext, token) {
      const source = openContext.backupId
        ? vscode.Uri.parse(openContext.backupId)
        : uri;
      // Reading and transferring the package both require contiguous buffers.
      if ((await vscode.workspace.fs.stat(source)).size > 128 * 1024 * 1024) {
        throw new Error(
          "PowerPoint Viewer supports presentations up to 128 MiB.",
        );
      }
      const bytes = await vscode.workspace.fs.readFile(source);
      if (token.isCancellationRequested) throw new vscode.CancellationError();
      const saved = openContext.backupId
        ? new Uint8Array(await vscode.workspace.fs.readFile(uri)).buffer
        : undefined;
      return new Presentation(uri, new Uint8Array(bytes).buffer, saved);
    },

    resolveCustomEditor(document, panel) {
      panel.iconPath = vscode.Uri.joinPath(media, "powerpoint.svg");
      const { webview } = panel;
      webview.options = {
        enableScripts: true,
        localResourceRoots: [dist, media],
      };
      const writable =
        vscode.workspace.fs.isWritableFileSystem(document.uri.scheme) !== false;
      const refresh = () => {
        void webview.postMessage({
          kind: "document",
          bytes: document.bytes,
          revision: document.revision,
          writable,
        });
      };
      const subscription = document.onChange(refresh);
      const listener = webview.onDidReceiveMessage(async (message: unknown) => {
        if (message === "save") {
          await vscode.workspace.save(document.uri);
          return;
        }
        if (message === "ready") {
          refresh();
          return;
        }
        if (message === "head") {
          try {
            const bytes = await readHead(document.uri);
            await webview.postMessage({ kind: "head", bytes });
          } catch (error) {
            await webview.postMessage({
              kind: "notice",
              message: `Cannot compare with HEAD. ${String(error)}`,
            });
          }
          return;
        }
        if (
          !message ||
          typeof message !== "object" ||
          !("kind" in message) ||
          message.kind !== "edited" ||
          !("bytes" in message) ||
          !(message.bytes instanceof ArrayBuffer) ||
          !("revision" in message)
        )
          return;
        if (!writable || message.revision !== document.revision) {
          refresh();
          void vscode.window.showWarningMessage(
            "This presentation changed. Select the paragraph again.",
          );
          return;
        }
        const before = document.bytes;
        const after = message.bytes;
        document.replace(after);
        edits.fire({
          document,
          label: "Edit slide text",
          undo: () => document.replace(before),
          redo: () => document.replace(after),
        });
        if ("save" in message && message.save === true)
          await vscode.workspace.save(document.uri);
      });
      panel.onDidDispose(() => {
        listener.dispose();
        subscription.dispose();
      });
      const asset = (dir: vscode.Uri, file: string) =>
        webview.asWebviewUri(vscode.Uri.joinPath(dir, file)).toString();
      const nonce = crypto.randomUUID();
      webview.html = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'nonce-${nonce}' 'wasm-unsafe-eval'; worker-src blob:; connect-src ${webview.cspSource}; img-src data:; style-src ${webview.cspSource}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="stylesheet" href="${asset(media, "viewer.css")}">
<title>PowerPoint Viewer</title>
</head>
<body data-worker="${asset(dist, "worker.js")}" data-wasm="${asset(dist, "wasm/pptx_bg.wasm")}">
<nav aria-label="Slides" hidden>
<button id="previous" aria-label="Previous slide" title="Previous slide (Left arrow)">&#8249;</button>
<label for="page">Slide</label>
<input id="page" type="number" min="1" step="1" required aria-describedby="total" aria-label="Go to slide" aria-keyshortcuts="G" title="Go to slide (G, then Enter)">
<span id="total"></span>
<button id="next" aria-label="Next slide" title="Next slide (Right arrow)">&#8250;</button>
<button class="action" id="edit" disabled title="Select slide text, then edit its paragraph (F2)">Edit text</button>
<button class="action" id="compare" aria-pressed="false">Compare with HEAD</button>
<span id="announcement" aria-live="polite" class="visually-hidden"></span>
</nav>
<main>
<p role="status">Opening presentation…</p>
<div id="panes" hidden>
<section id="base-pane" hidden><h2>HEAD</h2><div id="base-slide" class="surface"></div></section>
<section><h2 id="working-label" hidden>Working</h2><div id="slide" class="surface" tabindex="0"></div></section>
</div>
<form id="edit-form" hidden><label for="paragraph">Edit paragraph</label><input id="paragraph" autocomplete="off"><button class="action" type="submit">Apply</button><button class="action" type="button" id="cancel">Cancel</button></form>
<p id="notice" role="alert" hidden></p>
</main>
<script nonce="${nonce}" type="module" src="${asset(dist, "viewer.js")}"></script>
</body>
</html>`;
    },
  };
  context.subscriptions.push(
    vscode.window.registerCustomEditorProvider(
      "pptxViewer.presentation",
      provider,
      { supportsMultipleEditorsPerDocument: true },
    ),
  );
}
