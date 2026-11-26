import * as vscode from "vscode";

export class Presentation implements vscode.CustomDocument {
  private readonly changes = new vscode.EventEmitter<void>();
  readonly onChange = this.changes.event;
  revision = 0;
  private pendingWrite = Promise.resolve();

  constructor(
    readonly uri: vscode.Uri,
    public bytes: ArrayBuffer,
    private saved: ArrayBuffer = bytes,
  ) {}

  replace(bytes: ArrayBuffer) {
    this.bytes = bytes;
    this.revision++;
    this.changes.fire();
  }

  revert(bytes: ArrayBuffer) {
    this.saved = bytes;
    this.replace(bytes);
  }

  write(uri: vscode.Uri, token: vscode.CancellationToken) {
    const bytes = new Uint8Array(this.bytes);
    const write = this.pendingWrite.then(async () => {
      if (token.isCancellationRequested) throw new vscode.CancellationError();
      const isOriginal = uri.toString() === this.uri.toString();
      if (isOriginal) {
        const disk = await vscode.workspace.fs.readFile(uri);
        const saved = new Uint8Array(this.saved);
        if (
          disk.length !== saved.length ||
          disk.some((value, i) => value !== saved[i])
        )
          throw new Error(
            "The presentation changed on disk. Revert to load it, or use Save As to keep your edits.",
          );
      }
      if (token.isCancellationRequested) throw new vscode.CancellationError();
      await vscode.workspace.fs.writeFile(uri, bytes);
      if (isOriginal) this.saved = bytes.buffer;
    });
    this.pendingWrite = write.catch(() => {});
    return write;
  }

  dispose() {
    this.changes.dispose();
  }
}

interface GitExtension {
  getAPI(version: 1): {
    getRepository(uri: vscode.Uri): unknown;
    toGitUri(uri: vscode.Uri, ref: string): vscode.Uri;
  };
}

export async function readHead(uri: vscode.Uri) {
  const extension = vscode.extensions.getExtension<GitExtension>("vscode.git");
  if (!extension)
    throw new Error("Enable VS Code’s Git extension to compare presentations.");
  const git = (await extension.activate()).getAPI(1);
  if (!git.getRepository(uri))
    throw new Error("This presentation is outside an open Git repository.");
  try {
    const bytes = await vscode.workspace.fs.readFile(git.toGitUri(uri, "HEAD"));
    return bytes.length ? new Uint8Array(bytes).buffer : undefined;
  } catch (error) {
    if (
      error instanceof vscode.FileSystemError &&
      error.code === "FileNotFound"
    )
      return undefined;
    throw error;
  }
}
