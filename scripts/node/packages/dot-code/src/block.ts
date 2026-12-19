import * as vscode from "vscode";
import { SELECT_BLOCK } from "./lib/constants";
import type { Server } from "./server";

interface Position {
  line: number;
  character: number;
}

interface Blocks {
  ranges: ({ start: Position; end: Position } | null)[];
}

export async function selectBlock(server: Server): Promise<void> {
  const editor = vscode.window.activeTextEditor;
  if (!editor) {
    return;
  }
  const { document, selections } = editor;
  const version = document.version;
  const { ranges } = await server.request<Blocks>(SELECT_BLOCK, {
    path: document.uri.fsPath,
    language: document.languageId,
    text: document.getText(),
    selections: selections.map(({ start, end }) => ({
      start: { line: start.line, character: start.character },
      end: { line: end.line, character: end.character },
    })),
  });
  const moved =
    document.version !== version ||
    editor.selections.length !== selections.length ||
    selections.some(
      (selection, index) =>
        editor.selections[index]?.isEqual(selection) !== true,
    );
  if (moved || ranges.length !== selections.length) {
    return;
  }
  editor.selections = selections.map((selection, index) => {
    const range = ranges[index];
    return range
      ? new vscode.Selection(
          range.start.line,
          range.start.character,
          range.end.line,
          range.end.character,
        )
      : selection;
  });
}
