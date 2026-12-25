import * as vscode from "vscode";
import { SECTION } from "./languages";

export interface Settings {
  syntaxDiagnostics: boolean;
}

export function readSettings(
  scope?: vscode.ConfigurationScope | null,
): Settings {
  const config = vscode.workspace.getConfiguration(SECTION, scope);
  return {
    syntaxDiagnostics: config.get("diagnostics.syntax", true),
  };
}
