import * as cp from "node:child_process";
import * as fs from "node:fs";
import path from "node:path";
import * as vscode from "vscode";
import { SECTION } from "./lib/constants";
import { parseLocations } from "./lib/locations";

interface Problem {
  uri: vscode.Uri;
  key: string;
  start: vscode.Position;
  severity: vscode.DiagnosticSeverity;
}

const STATUS_MS = 5000;
const COMMAND_MS = 120_000;
const OUTPUT_BYTES = 64 * 1024 * 1024;

let status: vscode.Disposable | undefined;
let checking = false;

export async function nextProblem(
  outputChannel: vscode.LogOutputChannel,
): Promise<void> {
  if (checking) {
    return;
  }
  const editor = vscode.window.activeTextEditor;
  const current = editor?.document.uri.toString();
  let checked: Problem[];
  checking = true;
  try {
    checked = await check(editor?.document.uri, outputChannel);
  } finally {
    checking = false;
  }
  const files = group([...collect(current), ...checked]);
  const target =
    (current !== undefined && files.find(({ key }) => key > current)) ||
    files[0];
  if (!target) {
    show("$(check) No problems");
    return;
  }

  const selection = new vscode.Range(target.start, target.start);
  if (editor && target.key === current) {
    editor.selection = new vscode.Selection(target.start, target.start);
    editor.revealRange(
      selection,
      vscode.TextEditorRevealType.InCenterIfOutsideViewport,
    );
  } else {
    await vscode.window.showTextDocument(target.uri, { selection });
  }

  const icon =
    target.severity === vscode.DiagnosticSeverity.Error ? "error" : "warning";
  show(`$(${icon}) File ${files.indexOf(target) + 1} of ${files.length}`);
}

function collect(current: string | undefined): Problem[] {
  return vscode.languages.getDiagnostics().flatMap(([uri, diagnostics]) => {
    const key = uri.toString();
    if (key !== current && !vscode.workspace.getWorkspaceFolder(uri)) {
      return [];
    }
    return diagnostics
      .filter(({ severity }) => severity <= vscode.DiagnosticSeverity.Warning)
      .map(({ range, severity }) => ({
        uri,
        key,
        start: range.start,
        severity,
      }));
  });
}

async function check(
  active: vscode.Uri | undefined,
  outputChannel: vscode.LogOutputChannel,
): Promise<Problem[]> {
  const folder =
    (active && vscode.workspace.getWorkspaceFolder(active)) ??
    vscode.workspace.workspaceFolders?.[0];
  if (!folder) {
    return [];
  }
  const config = vscode.workspace.getConfiguration(
    `${SECTION}.problems`,
    folder,
  );
  const commands = config.get<string[]>("commands", []);
  if (commands.length === 0) {
    return [];
  }
  const cwd = path.resolve(folder.uri.fsPath, config.get("cwd", ""));
  if (!fs.existsSync(cwd)) {
    outputChannel.error(`problems: ${cwd} does not exist`);
    void vscode.window.showWarningMessage(
      `problems: ${SECTION}.problems.cwd points to ${cwd}, which does not exist`,
    );
    return [];
  }
  const outputs = await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Window, title: "Checking problems" },
    () =>
      Promise.all(commands.map((command) => run(command, cwd, outputChannel))),
  );

  const exists = new Map<string, boolean>();
  return outputs.flatMap(parseLocations).flatMap((location) => {
    const file = path.resolve(cwd, location.path);
    const found = exists.get(file) ?? fs.existsSync(file);
    exists.set(file, found);
    if (!found) {
      return [];
    }
    const uri = folder.uri.with({ path: file });
    return [
      {
        uri,
        key: uri.toString(),
        start: new vscode.Position(location.line, location.character),
        severity:
          location.severity === "error"
            ? vscode.DiagnosticSeverity.Error
            : vscode.DiagnosticSeverity.Warning,
      },
    ];
  });
}

function run(
  command: string,
  cwd: string,
  outputChannel: vscode.LogOutputChannel,
): Promise<string> {
  return new Promise((resolve) => {
    cp.exec(
      command,
      {
        cwd,
        timeout: COMMAND_MS,
        maxBuffer: OUTPUT_BYTES,
        env: { ...process.env, NO_COLOR: "1", FORCE_COLOR: "0" },
      },
      (error, stdout, stderr) => {
        const code = error?.code;
        if (error && (typeof code !== "number" || code > 125)) {
          const reason = stderr.trim() || error.message;
          outputChannel.error(`problems: ${command}: ${reason}`);
          void vscode.window.showWarningMessage(
            `problems: \`${command}\` failed, see the Dot Code output`,
          );
        }
        resolve(`${stdout}\n${stderr}`);
      },
    );
  });
}

/** One entry per file, sorted by key: its first problem and its worst severity. */
function group(problems: Problem[]): Problem[] {
  const files = new Map<string, Problem>();
  for (const problem of problems) {
    const file = files.get(problem.key);
    if (!file) {
      files.set(problem.key, { ...problem });
      continue;
    }
    if (problem.start.isBefore(file.start)) {
      file.start = problem.start;
    }
    if (problem.severity < file.severity) {
      file.severity = problem.severity;
    }
  }
  // Map keys are unique, so no two entries compare equal.
  return [...files.values()].sort((a, b) => (a.key < b.key ? -1 : 1));
}

function show(message: string): void {
  status?.dispose();
  status = vscode.window.setStatusBarMessage(message, STATUS_MS);
}
