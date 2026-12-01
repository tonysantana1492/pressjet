import { createRenderer } from "./runtime/renderer.js";
import { expandTemplate } from "./runtime/template.js";

import { invoiceBatchLayout } from "./invoice-batch.js";

const modulePromise = WebAssembly.compileStreaming(
  fetch(new URL("./runtime/pressjet.wasm", import.meta.url)),
);

let renderer;
let inputLimit;
self.onmessage = async ({ data: request }) => {
  try {
    const module = await modulePromise;
    const started = performance.now();
    const maxInputBytes = (request.layout || request.invoiceBatch ? 4 : 2) * 1024 * 1024;
    if (inputLimit !== maxInputBytes) {
      renderer = createRenderer(module, { maxInputBytes });
      inputLimit = maxInputBytes;
    }
    const { pdf, diagnostics } = typeof request.html === "string"
      ? await renderer.renderHtml(request.html)
      : await renderer.renderDocument(
          request.layout ?? (request.invoiceBatch
            ? invoiceBatchLayout(
                request.invoiceBatch.pages,
                request.invoiceBatch.sample,
                request.invoiceBatch.logo,
                expandTemplate,
              )
            : expandTemplate(request.template, request.data)),
        );
    const elapsed = performance.now() - started;
    self.postMessage({ pdf, elapsed, diagnostics }, [pdf.buffer]);
  } catch (error) {
    self.postMessage({ error: String(error.message || error) });
  }
};
