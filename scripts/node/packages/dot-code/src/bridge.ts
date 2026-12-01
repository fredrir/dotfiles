import * as fs from "node:fs";
import * as net from "node:net";
import * as os from "node:os";
import path from "node:path";
import * as vscode from "vscode";
import { collectDiagnostics, settleDiagnostics } from "./diagnostics";

type Request =
  { method: "owner"; path: string } | { method: "diagnostics"; path: string };

interface Located {
  uri: vscode.Uri;
  root: string | null;
  document: vscode.TextDocument | undefined;
}

const SCHEMES = new Set(["file", "vscode-remote"]);

export function startBridge(
  context: vscode.ExtensionContext,
  outputChannel: vscode.LogOutputChannel,
): void {
  const directory = path.join(
    process.env.XDG_RUNTIME_DIR || os.tmpdir(),
    "dot-code",
  );
  const socket = path.join(directory, `${process.pid}.sock`);
  try {
    fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
    const { uid, mode } = fs.statSync(directory);
    if (uid !== process.getuid?.() || (mode & 0o077) !== 0) {
      throw new Error(`${directory} must be private to this user`);
    }
    fs.rmSync(socket, { force: true });
  } catch (error) {
    outputChannel.error(`bridge setup failed: ${message(error)}`);
    return;
  }

  const server = net.createServer((connection) => {
    connection.setEncoding("utf8");
    connection.on("error", () => connection.destroy());
    let buffer = "";
    const onData = (chunk: string): void => {
      buffer += chunk;
      const end = buffer.indexOf("\n");
      if (end === -1) {
        return;
      }
      connection.off("data", onData);
      void answer(buffer.slice(0, end)).then((reply) =>
        connection.end(`${JSON.stringify(reply)}\n`),
      );
    };
    connection.on("data", onData);
  });
  server.on("error", (error) =>
    outputChannel.error(`bridge failed: ${error.message}`),
  );
  server.listen(socket, () => fs.chmodSync(socket, 0o600));
  context.subscriptions.push({
    dispose: () => {
      server.close();
      fs.rmSync(socket, { force: true });
    },
  });
}

async function answer(line: string): Promise<unknown> {
  try {
    const request = parse(line);
    const located = locate(request.path);
    if (request.method === "owner") {
      return { root: located.root, open: located.document !== undefined };
    }
    if (!located.document && located.root === null) {
      throw new Error("not in this window");
    }
    const document =
      located.document ??
      (await vscode.workspace.openTextDocument(located.uri));
    if (!located.document) {
      await settleDiagnostics(document.uri);
    }
    return {
      root: located.root,
      text: document.getText(),
      diagnostics: await collectDiagnostics(document.uri),
    };
  } catch (error) {
    return { error: message(error) };
  }
}

function parse(line: string): Request {
  const request: unknown = JSON.parse(line);
  if (
    typeof request === "object" &&
    request !== null &&
    "method" in request &&
    "path" in request &&
    (request.method === "owner" || request.method === "diagnostics") &&
    typeof request.path === "string"
  ) {
    return { method: request.method, path: request.path };
  }
  throw new Error("invalid request");
}

function locate(target: string): Located {
  const document = vscode.workspace.textDocuments.find(
    ({ uri }) => SCHEMES.has(uri.scheme) && uri.path === target,
  );
  const folder = (vscode.workspace.workspaceFolders ?? [])
    .filter(({ uri }) => SCHEMES.has(uri.scheme) && contains(uri.path, target))
    .sort((a, b) => b.uri.path.length - a.uri.path.length)[0];
  return {
    uri:
      document?.uri ??
      folder?.uri.with({ path: target }) ??
      vscode.Uri.file(target),
    root: folder ? folder.uri.path.replace(/\/+$/, "") : null,
    document,
  };
}

function contains(directory: string, target: string): boolean {
  const prefix = directory.endsWith("/") ? directory : `${directory}/`;
  return target.startsWith(prefix);
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
