import * as vscode from "vscode";

interface Position {
  line: number;
  character: number;
}

export interface TextEdits {
  edits: { range: { start: Position; end: Position }; newText: string }[];
  skipped?: string;
}

export function activeFile(): vscode.Uri | undefined {
  const input = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
  if (
    input instanceof vscode.TabInputText ||
    input instanceof vscode.TabInputCustom ||
    input instanceof vscode.TabInputNotebook
  ) {
    return input.uri;
  }
  return undefined;
}

export async function applyEdits(
  editor: vscode.TextEditor,
  version: number,
  { edits }: TextEdits,
): Promise<void> {
  if (edits.length === 0 || editor.document.version !== version) {
    return;
  }
  await editor.edit((builder) => {
    for (const { range, newText } of edits) {
      builder.replace(
        new vscode.Range(
          range.start.line,
          range.start.character,
          range.end.line,
          range.end.character,
        ),
        newText,
      );
    }
  });
}
