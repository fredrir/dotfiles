import { Deck, initSync } from "../dist/wasm/pptx.js";

/** @type {Deck} */
let deck;
/** @type {Deck | undefined} */
let head;
/** @type {Uint8Array<ArrayBuffer>} */
let source;
let revision = 0;
let comparing = false;
/** @param {import("./messages").Reply} message */
const reply = (message) => self.postMessage(message);

/** @param {Deck | undefined} model @param {number} index */
function picture(model, index) {
  if (!model || index >= model.count) return undefined;
  const preview = model.render(index);
  try {
    return { svg: preview.svg, description: preview.description };
  } finally {
    preview.free();
  }
}

/** @param {MessageEvent<import("./messages").Request>} event */
self.onmessage = ({ data }) => {
  try {
    switch (data.kind) {
      case "open": {
        if (data.wasm) initSync({ module: data.wasm });
        const bytes = new Uint8Array(data.bytes);
        const opened = new Deck(bytes);
        deck?.free();
        deck = opened;
        source = bytes;
        revision = data.revision;
        reply({
          kind: "opened",
          count: deck.count,
          headCount: comparing ? (head?.count ?? 0) : undefined,
          revision,
        });
        break;
      }
      case "compare": {
        const opened = data.bytes
          ? new Deck(new Uint8Array(data.bytes))
          : undefined;
        head?.free();
        head = opened;
        comparing = data.enabled;
        reply({
          kind: "opened",
          count: deck.count,
          headCount: comparing ? (head?.count ?? 0) : undefined,
          revision,
        });
        break;
      }
      case "slide":
        reply({
          kind: "rendered",
          index: data.index,
          working: picture(deck, data.index),
          head: picture(head, data.index),
          comparing,
          revision,
        });
        break;
      case "paragraph": {
        const result = deck.paragraph(data.target.story, data.target.start);
        try {
          reply({
            kind: "paragraph",
            target: { ...data.target, start: result.start },
            text: result.text,
            revision,
          });
        } finally {
          result.free();
        }
        break;
      }
      case "edit": {
        if (data.revision !== revision)
          throw new Error("The slide changed. Select the paragraph again.");
        const e = data.edit;
        // Serialize on an isolated session. A refused edit or failed export
        // must leave the displayed deck and the editor's undo history intact.
        const candidate = new Deck(source);
        try {
          const output = candidate.replace_paragraph(
            e.index,
            e.shape,
            e.story,
            e.start,
            e.before,
            e.after,
          );
          reply({ kind: "edited", bytes: output.slice().buffer, revision });
        } finally {
          candidate.free();
        }
        break;
      }
    }
  } catch (error) {
    reply({
      kind: "error",
      operation: data.kind,
      index: data.kind === "slide" ? data.index : undefined,
      message: String(error),
    });
  }
};
