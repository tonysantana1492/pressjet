import { File, OpenFile, WASI } from "@bjorn3/browser_wasi_shim";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const maxBytes = 4 * 1024 * 1024;
// WASM linear memory cannot shrink. Retire a large guest instead of retaining its peak.
const maxIdleBytes = 32 * 1024 * 1024;

/** Pass an imported WebAssembly.Module on edge runtimes that restrict dynamic compilation. */
export function createRenderer(module, { maxInputBytes = maxBytes } = {}) {
  if (!Number.isInteger(maxInputBytes) || maxInputBytes < 1 || maxInputBytes > maxBytes) {
    throw new RangeError("maxInputBytes must be between 1 and 4194304");
  }
  if (!(module instanceof WebAssembly.Module)) throw new TypeError("Expected a compiled WebAssembly.Module");
  const reusable = WebAssembly.Module.exports(module).some(({ name }) => name === "pressjet_render");
  let current;

  async function instantiate() {
    const wasi = new WASI([], [], []);
    const instance = await WebAssembly.instantiate(module, { wasi_snapshot_preview1: wasi.wasiImport });
    if (reusable) wasi.initialize(instance);
    return { wasi, instance };
  }

  async function render(mode, request) {
    const input = encoder.encode(JSON.stringify(request));
    if (input.length > maxInputBytes) throw new RangeError(`Render input exceeds ${maxInputBytes} bytes`);
    const output = new File([]);
    const errors = new File([]);
    const files = [new OpenFile(new File(input)), new OpenFile(output), new OpenFile(errors)];
    // Retain compatibility with earlier single-use command modules.
    let pending;
    let guest;
    do {
      pending = reusable ? (current ??= instantiate()) : instantiate();
      try {
        guest = await pending;
      } catch (error) {
        if (current === pending) current = undefined;
        throw error;
      }
      // Another queued call could have retired this instance after a trap or large job.
    } while (reusable && current !== pending);

    const { wasi, instance } = guest;
    wasi.fds = files;
    wasi.args = ["pressjet", mode];
    try {
      // Synchronous until all request descriptors are detached, including on exceptions.
      const status = reusable ? instance.exports.pressjet_render(Number(mode === "html")) : wasi.start(instance);
      const detail = decoder.decode(errors.data).trim();
      if (status !== 0) throw new Error(detail || "Pressjet render failed");
      return { pdf: output.data, diagnostics: detail ? JSON.parse(detail) : [] };
    } catch (error) {
      if (current === pending) current = undefined;
      throw error;
    } finally {
      wasi.fds = [];
      if (current === pending && instance.exports.memory.buffer.byteLength > maxIdleBytes) current = undefined;
    }
  }
  return {
    renderDocument(layout) {
      return render("generate", { version: 1, layout });
    },
    renderHtml(html, options = {}) {
      return render("html", { ...options, version: 1, html });
    },
  };
}
