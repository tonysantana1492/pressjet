import { getRenderer } from "../browser/index.js";
export * from "../browser/index.js";

// Share methods across documents. Only the source and pending edits are
// per-document. Reading or saving never changes the original snapshot.
import * as editorHost from "./edit.js";
export * from "./edit.js";

// Node can check the entire buffer natively. A JS comparison loop in
// browsers costs more memory than the copy for typical inputs. Keep both
// sides weak and never use a fingerprint as evidence of byte equality.
const compare = globalThis.process?.versions?.node && globalThis.Buffer?.compare;
const snapshots = compare && typeof WeakRef === "function" ? new WeakMap() : null;
function snapshot(bytes) {
  if (!snapshots || bytes.length < 32768) return new Uint8Array(bytes);
  const previous = snapshots.get(bytes)?.deref();
  if (previous && compare(previous, bytes) === 0) return previous;
  const copy = new Uint8Array(bytes);
  snapshots.set(bytes, new WeakRef(copy));
  return copy;
}

class OpenPdf {
  #source;
  #edits;
  constructor(bytes) {
    this.#source = snapshot(bytes);
  }
  inspect() {
    return editorHost.inspectPdf(this.#source);
  }
  readForm() {
    return editorHost.readForm(this.#source);
  }
  fillForm(values, { flatten = false } = {}) {
    if (!values || typeof values !== "object" || Array.isArray(values)) {
      throw new TypeError("Expected form values");
    }
    // Form values are scalar or arrays of strings. Only arrays need copying.
    const copy = { ...values };
    for (const key of Object.keys(copy)) {
      const value = copy[key];
      if (Array.isArray(value)) copy[key] = value.slice();
      else if (value !== null && typeof value === "object") copy[key] = structuredClone(value);
    }
    const edits = this.#edits ??= {};
    edits.values = edits.values ? { ...edits.values, ...copy } : copy;
    edits.flatten = flatten;
    return this;
  }
  optimize() {
    (this.#edits ??= {}).optimize = true;
    return this;
  }
  async save(options) {
    if (!this.#edits && (!options || !Object.keys(options).length)) {
      await editorHost.inspectPdf(this.#source);
      return this.#source.slice();
    }
    const request = this.#edits ? { ...this.#edits, ...options } : options;
    return editorHost.editPdf(this.#source, request);
  }
}

export const PressJet = Object.freeze({
  async html(html, options) {
    return (await (await getRenderer()).renderHtml(html, options)).pdf;
  },
  async document(layout) {
    return (await (await getRenderer()).renderDocument(layout)).pdf;
  },
  async react(element, options) {
    const [{ renderPdf }] = await Promise.all([import("./react.js"), getRenderer()]);
    return (await renderPdf(element, options)).pdf;
  },
  async open(pdf) {
    if (!(pdf instanceof Uint8Array) || !pdf.length) throw new TypeError("Expected PDF bytes");
    return new OpenPdf(pdf);
  },
  async edit(pdf, options) {
    return editorHost.editPdf(pdf, options);
  },
});
