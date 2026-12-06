import * as vscode from "vscode";
import { PURGE_COMMENTS } from "./lib/constants";
import { applyEdits, type TextEdits } from "./lib/editor";
import type { Server } from "./server";

export async function purgeComments(server: Server): Promise<void> {
  const editor = vscode.window.activeTextEditor;
  if (!editor) {
    return;
  }
  const { document } = editor;
  const version = document.version;
  const purged = await server.request<TextEdits>(PURGE_COMMENTS, {
    path: document.uri.fsPath,
    text: document.getText(),
  });
  if (purged.skipped) {
    void vscode.window.showWarningMessage(`doc-purge: ${purged.skipped}`);
    return;
  }
  await applyEdits(editor, version, purged);
}
