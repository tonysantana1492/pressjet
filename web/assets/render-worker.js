import { createRenderer } from "./runtime/renderer.js";
import { expandTemplate } from "./runtime/template.js";

import { invoiceBatchLayout } from "./invoice-batch.js";

const modules = new Map();
function loadModule(filename) {
  if (!modules.has(filename)) {
    modules.set(filename, WebAssembly.compileStreaming(fetch(new URL("./runtime/" + filename, import.meta.url))));
  }
  return modules.get(filename);
}

let renderer;
let inputLimit;
self.onmessage = async ({ data: request }) => {
  try {
    if (request.visualRedaction) {
      const redactRenderer = createRenderer(await loadModule("redaction.wasm"));
      const { source, rectangles } = request.visualRedaction;
      const pdf = await redactRenderer.visualRedaction(source, rectangles);
      self.postMessage({ pdf }, [pdf.buffer]);
      return;
    }
    const module = await loadModule("pressjet.wasm");
    const started = performance.now();
    // HTML can carry embedded assets. Use the SDK's full request budget for it,
    // just as for uploaded layouts and invoice batches.
    const maxInputBytes = typeof request.html === "string" || request.layout || request.invoiceBatch
      ? undefined
      : 2 * 1024 * 1024;
    if (!renderer || inputLimit !== maxInputBytes) {
      renderer = createRenderer(module, { maxInputBytes });
      inputLimit = maxInputBytes;
    }
    if (request.mergeInput) {
      self.postMessage({ input: await renderer.inspectMergeInput(request.mergeInput) });
      return;
    }
    if (request.mergePdfs) {
      const pdf = await renderer.mergePdfs(request.mergePdfs);
      self.postMessage({ pdf }, [pdf.buffer]);
      return;
    }
    if (request.assemblePages) {
      const { pdfs, selection } = request.assemblePages;
      const pdf = await renderer.assemblePages(pdfs, selection);
      self.postMessage({ pdf }, [pdf.buffer]);
      return;
    }
    // Earlier modules can still generate the PDF while the inspection runtime is updated.
    const inspect = request.inspect === true
      && WebAssembly.Module.exports(module).some(({ name }) => name === "pressjet_abi_version");
    const options = inspect ? { inspect } : undefined;
    const { pdf, diagnostics, inspection } = typeof request.html === "string"
      ? await renderer.renderHtml(request.html, options)
      : await renderer.renderDocument(
          request.layout ?? (request.invoiceBatch
            ? invoiceBatchLayout(
                request.invoiceBatch.pages,
                request.invoiceBatch.sample,
                request.invoiceBatch.logo,
                expandTemplate,
              )
            : expandTemplate(request.template, request.data)),
          options,
        );
    const elapsed = performance.now() - started;
    self.postMessage({ pdf, elapsed, diagnostics, ...(inspection && { inspection }) }, [pdf.buffer]);
  } catch (error) {
    self.postMessage({ error: String(error.message || error) });
  }
};
