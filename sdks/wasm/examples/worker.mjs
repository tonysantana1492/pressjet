import { createRenderer } from "@pressjet/wasm";
// Register the message handler while the module is still being fetched and compiled.
const initialized = (async () => {
  try {
    const response = await fetch(new URL("./pressjet.wasm", import.meta.url));
    return { renderer: createRenderer(await WebAssembly.compileStreaming(response)) };
  } catch (error) {
    return { error };
  }
})();

self.onmessage = async ({ data }) => {
  try {
    const { renderer, error } = await initialized;
    if (!renderer) throw error;
    const { pdf, diagnostics } = await renderer.renderHtml(data.html);
    self.postMessage({ id: data.id, pdf, diagnostics }, [pdf.buffer]);
  } catch (error) {
    self.postMessage({ id: data.id, error: error.message });
  }
};
