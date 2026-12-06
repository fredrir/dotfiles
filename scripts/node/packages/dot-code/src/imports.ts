import * as vscode from "vscode";
import { REMOVE_UNUSED_IMPORTS } from "./lib/constants";
import { applyEdits, type TextEdits } from "./lib/editor";
import type { Server } from "./server";

export async function removeUnusedImports(server: Server): Promise<void> {
  const editor = vscode.window.activeTextEditor;
  if (!editor) {
    return;
  }
  const { document } = editor;
  const version = document.version;
  const removed = await server.request<TextEdits>(REMOVE_UNUSED_IMPORTS, {
    path: document.uri.fsPath,
    language: document.languageId,
    text: document.getText(),
  });
  if (removed.skipped) {
    void vscode.window.showWarningMessage(`unused imports: ${removed.skipped}`);
    return;
  }
  await applyEdits(editor, version, removed);
}
