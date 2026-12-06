export type Severity = "error" | "warning";

export interface Location {
  path: string;
  line: number;
  character: number;
  severity: Severity;
}

const ANSI = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*[A-Za-z]`, "g");
const PATH = "[^\\s:()[\\]<>'\"`,]+";
const LOCATION = new RegExp(
  `(${PATH}):(\\d+):(\\d+)|(${PATH})\\((\\d+),(\\d+)\\)`,
);
const TAG = /^\s*<(\w+)\s+file="([^"]+)"\s+line="(\d+)"\s+column="(\d+)"/;
const LABEL = /^\W*(error|warning|warn|note|help|info|hint|related)\b/i;
const BRACKET = /\[(error|warning)\b/i;
const FOLLOWING = /^[:\s-]*(error|warning|warn|note)\b/i;

export function parseLocations(output: string): Location[] {
  const locations: Location[] = [];
  let label: string | undefined;
  for (const line of output.replace(ANSI, "").split(/\r?\n/)) {
    const tag = TAG.exec(line);
    if (tag) {
      push(locations, tag[2], tag[3], tag[4], tag[1]);
      continue;
    }
    label = line.trim() === "" ? undefined : (marker(line) ?? label);
    const match = LOCATION.exec(line);
    if (!match) {
      continue;
    }
    const rest = line.slice(match.index + match[0].length);
    push(
      locations,
      match[1] ?? match[4],
      match[2] ?? match[5],
      match[3] ?? match[6],
      BRACKET.exec(rest)?.[1] ?? FOLLOWING.exec(rest)?.[1] ?? label ?? "error",
    );
  }
  return locations;
}

function marker(line: string): string | undefined {
  const text = line.trimStart();
  if (text.startsWith("⚠") || text.startsWith("! ")) {
    return "warning";
  }
  if (/^[×✖x] /.test(text)) {
    return "error";
  }
  return LABEL.exec(line)?.[1];
}

function push(
  locations: Location[],
  path: string | undefined,
  line: string | undefined,
  column: string | undefined,
  label: string | undefined,
): void {
  const severity = SEVERITIES[label?.toLowerCase() ?? ""];
  if (!severity || !path) {
    return;
  }
  locations.push({
    path,
    line: Math.max(Number(line) - 1, 0),
    character: Math.max(Number(column) - 1, 0),
    severity,
  });
}

const SEVERITIES: Record<string, Severity | undefined> = {
  error: "error",
  warning: "warning",
  warn: "warning",
};
