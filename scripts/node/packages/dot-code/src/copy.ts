import * as vscode from "vscode";
import { collectDiagnostics, type Diagnostic } from "./diagnostics";
import { FILE_MARKDOWN } from "./lib/constants";
import { activeFile } from "./lib/editor";
import type { Server } from "./server";

export async function copyFileAsMarkdown(
  server: Server,
  withErrors = false,
): Promise<void> {
  const document = vscode.window.activeTextEditor?.document;
  if (!document) {
    return;
  }
  const diagnostics: Diagnostic[] = withErrors
    ? await collectDiagnostics(document.uri)
    : [];
  const markdown = await server.request<string>(FILE_MARKDOWN, {
    path: document.uri.fsPath,
    root: vscode.workspace.getWorkspaceFolder(document.uri)?.uri.fsPath,
    text: document.getText(),
    diagnostics,
  });
  await vscode.env.clipboard.writeText(markdown);
  const copied = `Copied file ${vscode.workspace.asRelativePath(document.uri)}`;
  void vscode.window.showInformationMessage(
    withErrors ? `${copied} with ${problems(diagnostics)}` : copied,
  );
}

export async function copyRelativeFilePath(): Promise<void> {
  const before = await vscode.env.clipboard.readText();
  await vscode.commands.executeCommand("copyRelativeFilePath");
  const copied = (await vscode.env.clipboard.readText()).trim();
  if (!copied || (copied === before.trim() && !activeFile())) {
    return;
  }
  const paths = copied.split(/\r?\n/);
  void vscode.window.showInformationMessage(
    paths.length > 1 ? `Copied ${paths.length} paths` : `Copied path ${copied}`,
  );
}

function problems(diagnostics: Diagnostic[]): string {
  const counts = (["error", "warning"] as const)
    .map((severity) => ({
      severity,
      count: diagnostics.filter((d) => d.severity === severity).length,
    }))
    .filter(({ count }) => count > 0)
    .map(
      ({ severity, count }) => `${count} ${severity}${count > 1 ? "s" : ""}`,
    );
  return counts.length > 0 ? counts.join(", ") : "no errors or warnings";
}
