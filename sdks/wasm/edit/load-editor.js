import { renderDocument } from "../browser/index.js";
import { compileCompressed } from "../browser/web.js";

export async function load() {
  const url = new URL("./editor.wasm.pjz", import.meta.url);
  const compile = url.protocol === "file:" ? (await import("#reader")).compileCompressed : compileCompressed;
  const [module, { createRenderer }] = await Promise.all([
    compile(url), import("./editor-runtime.js"),
  ]);
  // Repeated watermarks can reuse the rendered sheet across a batch.
  // Only the most recent small built-in-font sheet is eligible.
  let recent;
  return createRenderer(module, {
    async renderStamp(layout, options) {
      const key = !options.fonts && typeof WeakRef === "function" ? JSON.stringify(layout) : null;
      const cached = recent?.deref();
      if (key && key === cached?.key) return { pdf: cached.pdf };
      const result = await renderDocument(layout, options);
      if (key && key.length <= 8192 && result.pdf.length <= 65536) {
        recent = new WeakRef({ key, pdf: result.pdf });
      }
      return result;
    },
  });
}
