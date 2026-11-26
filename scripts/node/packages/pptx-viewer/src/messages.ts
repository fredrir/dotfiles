export interface Target {
  index: number;
  shape: string;
  story: string;
  start: number;
}
export interface Edit extends Target {
  before: string;
  after: string;
}
export interface Picture {
  svg: string;
  description: string;
}
export type Request =
  | { kind: "open"; wasm?: ArrayBuffer; bytes: ArrayBuffer; revision: number }
  | { kind: "compare"; enabled: boolean; bytes?: ArrayBuffer }
  | { kind: "paragraph"; target: Target }
  | { kind: "edit"; edit: Edit; revision: number }
  | { kind: "slide"; index: number };

export type Reply =
  | { kind: "opened"; count: number; headCount?: number; revision: number }
  | {
      kind: "rendered";
      index: number;
      working?: Picture;
      head?: Picture;
      comparing: boolean;
      revision: number;
    }
  | { kind: "paragraph"; target: Target; text: string; revision: number }
  | { kind: "edited"; bytes: ArrayBuffer; revision: number }
  | {
      kind: "error";
      operation: Request["kind"];
      index?: number;
      message: string;
    };
