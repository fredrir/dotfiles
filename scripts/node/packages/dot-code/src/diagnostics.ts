import * as vscode from "vscode";

export interface Diagnostic {
  severity: "error" | "warning";
  range: { start: Position; end: Position };
  message: string;
  source?: string;
  code?: string;
  href?: string;
  hover: string[];
}

interface Position {
  line: number;
  character: number;
}

const SEVERITIES = new Map<vscode.DiagnosticSeverity, Diagnostic["severity"]>([
  [vscode.DiagnosticSeverity.Error, "error"],
  [vscode.DiagnosticSeverity.Warning, "warning"],
]);

const FIRST_CHANGE_MS = 2000;
const QUIET_MS = 750;
const LIMIT_MS = 10_000;

export async function collectDiagnostics(
  uri: vscode.Uri,
): Promise<Diagnostic[]> {
  const hovers = new Map<string, Promise<string[]>>();
  const hoverAt = (position: vscode.Position): Promise<string[]> => {
    const key = `${position.line}:${position.character}`;
    const cached = hovers.get(key) ?? hover(uri, position);
    hovers.set(key, cached);
    return cached;
  };
  return Promise.all(
    vscode.languages.getDiagnostics(uri).flatMap((diagnostic) => {
      const severity = SEVERITIES.get(diagnostic.severity);
      return severity ? [convert(diagnostic, severity, hoverAt)] : [];
    }),
  );
}

export function settleDiagnostics(uri: vscode.Uri): Promise<void> {
  return new Promise((resolve) => {
    let quiet = setTimeout(finish, FIRST_CHANGE_MS);
    const limit = setTimeout(finish, LIMIT_MS);
    const listener = vscode.languages.onDidChangeDiagnostics((event) => {
      if (event.uris.some((changed) => changed.toString() === uri.toString())) {
        clearTimeout(quiet);
        quiet = setTimeout(finish, QUIET_MS);
      }
    });
    function finish(): void {
      clearTimeout(quiet);
      clearTimeout(limit);
      listener.dispose();
      resolve();
    }
  });
}

async function convert(
  diagnostic: vscode.Diagnostic,
  severity: Diagnostic["severity"],
  hoverAt: (position: vscode.Position) => Promise<string[]>,
): Promise<Diagnostic> {
  const { range, code } = diagnostic;
  const value = typeof code === "object" ? code.value : code;
  return {
    severity,
    range: {
      start: { line: range.start.line, character: range.start.character },
      end: { line: range.end.line, character: range.end.character },
    },
    message: diagnostic.message,
    source: diagnostic.source,
    code: value === undefined ? undefined : String(value),
    href: typeof code === "object" ? code.target.toString(true) : undefined,
    hover: await hoverAt(range.start),
  };
}

async function hover(
  uri: vscode.Uri,
  position: vscode.Position,
): Promise<string[]> {
  const hovers = await vscode.commands.executeCommand<vscode.Hover[]>(
    "vscode.executeHoverProvider",
    uri,
    position,
  );
  return hovers.flatMap((result) => result.contents.map(markdown));
}

function markdown(
  content: vscode.MarkdownString | vscode.MarkedString,
): string {
  if (typeof content === "string") {
    return content;
  }
  if ("language" in content) {
    return `\`\`\`${content.language}\n${content.value}\n\`\`\``;
  }
  return content.value;
}
