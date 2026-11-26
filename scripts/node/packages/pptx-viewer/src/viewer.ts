/// <reference lib="dom" />
import type { Edit, Picture, Reply, Request, Target } from "./messages";

interface ViewState {
  index: number;
}

declare function acquireVsCodeApi(): {
  postMessage(message: unknown): void;
  getState(): ViewState | undefined;
  setState(state: ViewState): void;
};

const vscode = acquireVsCodeApi();
function element<T extends HTMLElement>(selector: string): T {
  const match = document.querySelector<T>(selector);
  if (!match) throw new Error(`Missing viewer element ${selector}`);
  return match;
}

const nav = element("nav");
const status = element('[role="status"]');
const slide = element("#slide");
const previous = element<HTMLButtonElement>("#previous");
const next = element<HTMLButtonElement>("#next");
const page = element<HTMLInputElement>("#page");
const total = element("#total");
const announcement = element("#announcement");

const panes = element("#panes");
const basePane = element("#base-pane");
const base = element("#base-slide").attachShadow({ mode: "open" });
const workingLabel = element("#working-label");
const edit = element<HTMLButtonElement>("#edit");
const compare = element<HTMLButtonElement>("#compare");
const form = element<HTMLFormElement>("#edit-form");
const input = element<HTMLInputElement>("#paragraph");
const notice = element("#notice");

function notify(message: string) {
  notice.textContent = message;
  notice.hidden = !message;
}

function showStatus(message: string) {
  status.textContent = message;
  status.hidden = false;
  panes.hidden = true;
}

function draw(
  container: HTMLElement | ShadowRoot,
  data: Picture | undefined,
  label: string,
) {
  if (!data) {
    container.replaceChildren("No slide at this position.");
    return;
  }
  // Rust constructs the SVG from drawing primitives and escaped text. Embedded
  // pictures stay image resources, including those that use the SVG format.
  const svg = new DOMParser().parseFromString(
    data.svg,
    "image/svg+xml",
  ).documentElement;
  if (svg.localName !== "svg")
    throw new Error("The slide image could not be displayed.");
  const lines = Array.from(svg.querySelectorAll("text"));
  for (const line of lines) {
    if (!line.childElementCount) continue;
    // Each tspan is one formatted run. Discard XML indentation between runs,
    // keeping every space from the original PowerPoint text inside the spans.
    for (const child of Array.from(line.childNodes)) {
      if (child.nodeType === Node.TEXT_NODE) child.remove();
    }
  }
  svg.setAttribute("width", "100%");
  svg.setAttribute("height", "100%");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", data.description || label);
  container.replaceChildren(svg);
}

async function fetchAsset(url: string | undefined) {
  if (!url) throw new Error("Missing slide renderer asset.");
  const response = await fetch(url);
  if (!response.ok)
    throw new Error(
      `Could not load the slide renderer (HTTP ${response.status}).`,
    );
  return response;
}

async function start() {
  const [source, wasm] = await Promise.all([
    fetchAsset(document.body.dataset.worker).then((r) => r.text()),
    fetchAsset(document.body.dataset.wasm).then((r) => r.arrayBuffer()),
  ]);
  const workerUrl = URL.createObjectURL(
    new Blob([source], { type: "text/javascript" }),
  );
  const worker = new Worker(workerUrl, { type: "module" });
  const saved = vscode.getState();
  let count = 0;
  let index = saved?.index ?? 0;
  let displayed = -1;
  let rendering = false;
  let revision = -1;
  let writable = false;
  let applying = false;
  let saveAfterEdit = false;
  let comparing = false;
  let selected: Target | undefined;
  let draft: Omit<Edit, "after"> | undefined;
  const post = (request: Request) => worker.postMessage(request);

  function cancelEdit() {
    applying = false;
    input.readOnly = false;
    saveAfterEdit = false;
    draft = undefined;
    form.hidden = true;
  }
  function clearTarget() {
    selected = undefined;
    edit.disabled = true;
    cancelEdit();
  }
  slide.addEventListener("pointerup", (event) => {
    const run =
      event.target instanceof Element
        ? event.target.closest("[data-start]")
        : null;
    const box = run?.closest<SVGGElement>("g[data-story][data-shape]");
    const story = box?.dataset.story,
      shape = box?.dataset.shape;
    clearTarget();
    if (writable && run && shape && story && displayed === index) {
      selected = {
        index,
        story,
        shape,
        start: Number(run.getAttribute("data-start")),
      };
      edit.disabled = false;
    }
  });
  edit.onclick = () => {
    if (selected) post({ kind: "paragraph", target: selected });
  };
  element("#cancel").onclick = () => {
    cancelEdit();
    slide.focus();
  };
  form.onkeydown = (event) => {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      saveAfterEdit = true;
      form.requestSubmit();
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      cancelEdit();
      slide.focus();
    }
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    if (!draft || applying) return;
    if (draft.before === input.value) {
      if (saveAfterEdit) vscode.postMessage("save");
      cancelEdit();
      slide.focus();
      return;
    }
    applying = true;
    input.readOnly = true;
    notify("");
    post({ kind: "edit", edit: { ...draft, after: input.value }, revision });
  };
  compare.onclick = () => {
    notify("");
    compare.disabled = true;
    if (comparing) post({ kind: "compare", enabled: false });
    else vscode.postMessage("head");
  };
  function requestSlide(target: number) {
    if (!count) return;
    if (target !== index) clearTarget();
    index = Math.min(count - 1, Math.max(0, target));
    previous.disabled = index === 0;
    next.disabled = index === count - 1;
    page.value = String(index + 1);
    vscode.setState({ index });
    if (!rendering && displayed !== index) {
      rendering = true;
      worker.postMessage({ kind: "slide", index } satisfies Request);
    }
  }

  worker.onmessage = ({ data }: MessageEvent<Reply>) => {
    if ("revision" in data && data.revision !== revision) return;
    switch (data.kind) {
      case "opened":
        clearTarget();
        displayed = -1;
        rendering = false;
        comparing = data.headCount !== undefined;
        compare.disabled = false;
        compare.setAttribute("aria-pressed", String(comparing));
        compare.textContent = comparing
          ? "Close comparison"
          : "Compare with HEAD";
        basePane.hidden = workingLabel.hidden = !comparing;
        count = Math.max(data.count, data.headCount ?? 0);
        nav.hidden = false;
        page.max = String(count);
        total.textContent = `of ${count}`;
        if (!count) {
          previous.disabled = next.disabled = page.disabled = true;
          showStatus("This presentation has no slides.");
          return;
        }
        page.disabled = false;
        requestSlide(index);
        return;
      case "edited":
        vscode.postMessage({ ...data, save: saveAfterEdit });
        return;
      case "paragraph":
        if (
          displayed !== data.target.index ||
          !selected ||
          selected.story !== data.target.story
        )
          return;
        draft = { ...data.target, before: data.text };
        form.hidden = false;
        input.value = data.text;
        input.focus();
        input.select();
        return;
      case "error":
        if (data.operation === "edit") {
          applying = false;
          input.readOnly = false;
          saveAfterEdit = false;
          input.focus();
        }
        if (data.operation === "compare") compare.disabled = false;
        if (data.operation !== "slide" && data.operation !== "open") {
          notify(data.message);
          return;
        }
        rendering = false;
        if (data.index !== undefined && data.index !== index) {
          requestSlide(index);
          return;
        }
        displayed = -1;
        showStatus(data.message);
        return;
      case "rendered":
        rendering = false;
        if (index !== data.index) {
          requestSlide(index);
          return;
        }
        try {
          const label = `Slide ${index + 1}`;
          if (data.comparing) draw(base, data.head, `HEAD · ${label}`);
          draw(slide, data.working, label);
          workingLabel.textContent = !data.head
            ? "Working · Added"
            : !data.working
              ? "Working · Removed"
              : data.head.svg === data.working.svg
                ? "Working · Unchanged"
                : "Working · Changed";
          status.hidden = true;
          panes.hidden = false;
          displayed = index;
          announcement.textContent = `${label} of ${count}`;
          if (document.activeElement === document.body && document.hasFocus())
            slide.focus();
        } catch (error) {
          displayed = -1;
          showStatus(String(error));
        }
    }
  };
  worker.onerror = () => {
    count = 0;
    nav.hidden = true;
    showStatus(
      "The slide renderer stopped. Reopen the presentation to try again.",
    );
  };
  previous.onclick = () => requestSlide(index - 1);
  next.onclick = () => requestSlide(index + 1);
  page.onfocus = () => page.select();
  page.onblur = () => {
    page.value = String(index + 1);
  };
  page.onkeydown = (event) => {
    if (event.key !== "Enter" && event.key !== "Escape") return;
    if (event.key === "Enter") {
      if (!page.reportValidity() || !Number.isInteger(page.valueAsNumber))
        return;
      requestSlide(page.valueAsNumber - 1);
    }
    event.preventDefault();
    event.stopPropagation();
    if (status.hidden) slide.focus();
    else page.blur();
  };
  document.addEventListener("keydown", (event) => {
    if (
      !count ||
      event.defaultPrevented ||
      event.isComposing ||
      !form.hidden ||
      event.target === page
    )
      return;
    if (event.altKey) return;
    const selection = window.getSelection();
    const key = event.key.toLowerCase();
    if (event.ctrlKey || event.metaKey) return;
    if (event.shiftKey && key !== " ") return;
    if (
      selection &&
      !selection.isCollapsed &&
      slide.contains(selection.anchorNode)
    ) {
      if (key === "escape") {
        selection.removeAllRanges();
        event.preventDefault();
      }
      if (
        key.startsWith("arrow") ||
        key === "home" ||
        key === "end" ||
        key === " "
      )
        return;
    }
    switch (key) {
      case "f2":
        edit.click();
        break;
      case "g":
        page.focus();
        page.select();
        break;
      case "arrowup":
      case "arrowleft":
      case "pageup":
      case "p":
        requestSlide(index - 1);
        break;
      case "arrowdown":
      case "arrowright":
      case "pagedown":
      case "n":
        requestSlide(index + 1);
        break;
      case " ":
        if (event.target instanceof HTMLButtonElement) return;
        requestSlide(index + (event.shiftKey ? -1 : 1));
        break;
      case "home":
        requestSlide(0);
        break;
      case "end":
        requestSlide(count - 1);
        break;
      default:
        return;
    }
    event.preventDefault();
  });

  let module: ArrayBuffer | undefined = wasm;
  type HostMessage =
    | { kind: "notice"; message: string }
    | { kind: "head"; bytes?: ArrayBuffer }
    | {
        kind: "document";
        revision: number;
        bytes: ArrayBuffer;
        writable: boolean;
      };
  window.addEventListener("message", ({ data }: MessageEvent<HostMessage>) => {
    if (data.kind === "notice") {
      compare.disabled = false;
      notify(data.message);
    }
    if (data.kind === "head")
      worker.postMessage(
        { kind: "compare", enabled: true, bytes: data.bytes } satisfies Request,
        data.bytes ? [data.bytes] : [],
      );
    if (data.kind === "document") {
      revision = data.revision;
      writable = data.writable;
      clearTarget();
      displayed = -1;
      worker.postMessage(
        {
          kind: "open",
          wasm: module,
          bytes: data.bytes,
          revision,
        } satisfies Request,
        module ? [module, data.bytes] : [data.bytes],
      );
      module = undefined;
    }
  });
  window.addEventListener("pagehide", () => {
    worker.terminate();
    URL.revokeObjectURL(workerUrl);
  });
  vscode.postMessage("ready");
}

void start().catch((error: unknown) => showStatus(String(error)));
