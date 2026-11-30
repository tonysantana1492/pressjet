import { createRenderer } from "@pressjet/wasm";
const response = await fetch(new URL("./pressjet.wasm", import.meta.url));
const renderer = createRenderer(await WebAssembly.compileStreaming(response));

self.onmessage = async ({ data }) => {
  try {
    const { pdf, diagnostics } = await renderer.renderHtml(data.html);
    self.postMessage({ id: data.id, pdf, diagnostics }, [pdf.buffer]);
  } catch (error) {
    self.postMessage({ id: data.id, error: error.message });
  }
};
