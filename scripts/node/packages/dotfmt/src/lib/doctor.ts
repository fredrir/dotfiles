export interface DoctorServer {
  name: string;
  version?: string;
}

export interface DoctorSettings {
  syntax?: boolean;
  hasFormat?: boolean;
  hasFormatExtra?: boolean;
}

export interface DoctorFolder extends DoctorSettings {
  root: string;
}

export interface DoctorReport {
  server: DoctorServer;
  trusted?: boolean;
  syntax?: boolean;
  default?: DoctorSettings;
  folders?: DoctorFolder[];
  roots: string[];
}

export interface DoctorRequester {
  request<T>(method: string, params: unknown): Promise<T>;
}

export interface DoctorResult {
  report?: DoctorReport;
  error?: string;
}

export async function requestDoctor(
  client: DoctorRequester,
): Promise<DoctorResult> {
  try {
    const report = parseDoctorReport(
      await client.request<unknown>("dotfmt/doctor", {}),
    );
    return report ? { report } : { error: "unexpected response" };
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

export function parseDoctorReport(value: unknown): DoctorReport | undefined {
  const report = object(value);
  const server = object(report?.server);
  if (!report || !server) {
    return undefined;
  }
  return {
    server: {
      name: text(server.name) ?? "dotfmt-lsp",
      version: text(server.version),
    },
    trusted: flag(report.trusted),
    syntax: flag(report.syntax),
    default: settings(report.default),
    folders: objects(report.folders).flatMap((folder) => {
      const root = text(folder.root);
      return root ? [{ root, ...(settings(folder) ?? {}) }] : [];
    }),
    roots: strings(report.roots),
  };
}

export function doctorReportLines(
  report: DoctorReport,
  shortenPath: (value: string) => string = (value) => value,
): string[] {
  return [
    "server report:",
    `  server: ${report.server.name}${
      report.server.version
        ? ` ${report.server.version}`
        : " (version unavailable)"
    }`,
    `  trusted: ${yesNo(report.trusted)}`,
    `  syntax diagnostics: ${onOff(report.syntax)}`,
    ...(report.default
      ? [
          "  default settings:",
          ...settingsLines(report.default).map((line) => `    ${line}`),
        ]
      : []),
    ...(report.folders && report.folders.length > 0
      ? [
          "  folders:",
          ...report.folders.flatMap((folder) => [
            `    ${shortenPath(folder.root)}`,
            ...settingsLines(folder).map((line) => `      ${line}`),
          ]),
        ]
      : []),
    `  roots: ${
      report.roots.length > 0
        ? report.roots.map(shortenPath).join(", ")
        : "none"
    }`,
  ];
}

function object(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

function settings(value: unknown): DoctorSettings | undefined {
  const found = object(value);
  if (!found) {
    return undefined;
  }
  return {
    syntax: flag(found?.syntax),
    hasFormat: flag(found?.hasFormat),
    hasFormatExtra: flag(found?.hasFormatExtra),
  };
}

function settingsLines(value: DoctorSettings): string[] {
  const lines = [`syntax diagnostics: ${onOff(value.syntax)}`];
  if (value.hasFormat !== undefined || value.hasFormatExtra !== undefined) {
    lines.push(
      `native format: ${onOff(value.hasFormat)}`,
      `format extra: ${onOff(value.hasFormatExtra)}`,
    );
  }
  return lines;
}

function objects(value: unknown): Record<string, unknown>[] {
  return Array.isArray(value)
    ? value.flatMap((item) => {
        const found = object(item);
        return found ? [found] : [];
      })
    : [];
}

function strings(value: unknown): string[] {
  return Array.isArray(value)
    ? value.flatMap((item) => (typeof item === "string" ? [item] : []))
    : [];
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value.length > 0 ? value : undefined;
}

function flag(value: unknown): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

function yesNo(value: boolean | undefined): string {
  return value === undefined ? "unknown" : value ? "yes" : "no";
}

function onOff(value: boolean | undefined): string {
  return value === undefined ? "unknown" : value ? "on" : "off";
}
