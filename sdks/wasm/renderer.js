import { File, OpenFile, WASI } from "@bjorn3/browser_wasi_shim";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const maxBytes = 4 * 1024 * 1024;
const maxPacketBytes = 16 * 1024 * 1024;
const maxDocuments = 200;
// WASM linear memory cannot shrink. Retire a large guest instead of retaining its peak.
const maxIdleBytes = 32 * 1024 * 1024;

/** The JSON Pointer in the layout of node `id` of an inspection report; see index.d.ts. */
export function inspectionPointer(inspection, id) {
  const indices = [];
  let at = id;
  // A report's nesting is far shallower; the bound stops a report whose parents loop.
  for (let level = 0; level < 1000; level += 1) {
    const node = inspection.nodes[String(at)];
    if (node === undefined) break;
    if (node.pointer === undefined && node.parent !== undefined) {
      if (node.index === undefined) throw new RangeError(`The inspection does not list the index of node ${at}`);
      indices.push(node.index);
      at = node.parent;
      continue;
    }
    return (node.pointer ?? "") + indices.reverse().map((index) => `/children/${index}`).join("");
  }
  throw new RangeError(`The inspection does not list node ${id} and its parents`);
}

/** Pass an imported WebAssembly.Module on edge runtimes that restrict dynamic compilation. */
export function createRenderer(module, { maxInputBytes = maxBytes } = {}) {
  if (!Number.isInteger(maxInputBytes) || maxInputBytes < 1 || maxInputBytes > maxBytes) {
    throw new RangeError("maxInputBytes must be between 1 and 4194304");
  }
  if (!(module instanceof WebAssembly.Module)) throw new TypeError("Expected a compiled WebAssembly.Module");
  const exports = WebAssembly.Module.exports(module).map(({ name }) => name);
  const canRender = exports.includes("pressjet_render");
  const reusable = canRender || exports.includes("pressjet_visual_redaction");
  // Reactors built before the inspect flag lack this export and read any non-zero flags as HTML.
  const inspectable = canRender && exports.includes("pressjet_abi_version");
  let current;

  async function instantiate() {
    const wasi = new WASI([], [], []);
    const instance = await WebAssembly.instantiate(module, { wasi_snapshot_preview1: wasi.wasiImport });
    if (reusable) wasi.initialize(instance);
    return { wasi, instance };
  }

  async function invoke(mode, input, run) {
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
      const status = run(wasi, instance);
      const detail = decoder.decode(errors.data).trim();
      if (status !== 0) {
        const fallback = mode === "html" || mode === "generate" ? "Pressjet render failed" : "Pressjet operation failed";
        throw new Error(detail || fallback);
      }
      return { bytes: output.data, detail };
    } catch (error) {
      if (current === pending) current = undefined;
      throw error;
    } finally {
      wasi.fds = [];
      if (current === pending && instance.exports.memory.buffer.byteLength > maxIdleBytes) current = undefined;
    }
  }
  async function render(mode, request, inspect = false) {
    if (reusable && !canRender) throw new Error("This engine module cannot render documents");
    if (inspect && !inspectable) throw new Error("This engine module cannot inspect a render");
    const input = encoder.encode(JSON.stringify(request));
    if (input.length > maxInputBytes) throw new RangeError(`Render input exceeds ${maxInputBytes} bytes`);
    // Flags: bit 0 an HTML request, bit 1 inspect the render.
    const flags = (mode === "html" ? 1 : 0) | (inspect ? 2 : 0);
    const { bytes: pdf, detail } = await invoke(mode, input, (wasi, instance) =>
      reusable ? instance.exports.pressjet_render(flags) : wasi.start(instance));
    if (!inspect) return { pdf, diagnostics: detail ? JSON.parse(detail) : [] };
    const report = detail ? JSON.parse(detail) : null;
    const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
    if (!isObject(report) || !isObject(report.inspection) || !Array.isArray(report.diagnostics)) {
      throw new Error("The engine module returned no inspection report");
    }
    return { pdf, diagnostics: report.diagnostics, inspection: report.inspection };
  }

  function requireMergeExport(name) {
    if (!reusable || !exports.includes(name)) throw new Error("This engine module cannot assemble PDFs");
  }

  function pdfBytes(pdf) {
    if (!(pdf instanceof Uint8Array) || !pdf.byteLength) throw new TypeError("Expected nonempty PDF bytes");
    if (pdf.byteLength > maxPacketBytes) throw new RangeError("PDF input exceeds 16 MiB");
    return pdf.byteLength;
  }

  // The guest removes `inspectPages` from the request before it compiles or renders it.
  function inspection({ inspect = false, pages } = {}) {
    // `null` means no range, as `undefined` does.
    if (pages === null) pages = undefined;
    if (pages !== undefined && !inspect) throw new TypeError("pages needs inspect: true");
    if (pages === undefined) return { inspect: Boolean(inspect), fields: {} };
    const { from, to } = typeof pages === "object" ? pages : {};
    if (!Number.isSafeInteger(from) || !Number.isSafeInteger(to) || from < 1 || from > to) {
      throw new RangeError("pages must be { from, to } with whole numbers 1 <= from <= to");
    }
    return { inspect: Boolean(inspect), fields: { inspectPages: { from, to } } };
  }
  function packetBytes(pdfs, prefix = 0) {
    if (!Array.isArray(pdfs) || !pdfs.length || pdfs.length > maxDocuments) {
      throw new RangeError("Expected between 1 and 200 PDF documents");
    }
    const total = pdfs.reduce((sum, pdf) => sum + pdfBytes(pdf), 0);
    if (total > maxPacketBytes) throw new RangeError("PDF input exceeds 16 MiB");
    const packet = new Uint8Array(prefix + total + 4 * pdfs.length);
    const header = new DataView(packet.buffer);
    let offset = prefix;
    for (const pdf of pdfs) {
      header.setUint32(offset, pdf.byteLength, true);
      packet.set(pdf, offset + 4);
      offset += 4 + pdf.byteLength;
    }
    return packet;
  }

  return {
    async inspectMergeInput(pdf) {
      const name = "pressjet_merge_preflight";
      requireMergeExport(name);
      pdfBytes(pdf);
      const { bytes } = await invoke("merge-preflight", pdf, (_, instance) => instance.exports[name]());
      return JSON.parse(decoder.decode(bytes));
    },
    async mergePdfs(pdfs) {
      const name = "pressjet_merge";
      requireMergeExport(name);
      const { bytes } = await invoke("merge", packetBytes(pdfs), (_, instance) => instance.exports[name]());
      return bytes;
    },
    async assemblePages(pdfs, selection) {
      const name = "pressjet_assemble_pages";
      requireMergeExport(name);
      if (!Array.isArray(selection) || !selection.length || selection.length > maxDocuments) {
        throw new RangeError("Select between 1 and 200 pages.");
      }
      const packet = packetBytes(pdfs, 4 + selection.length * 12);
      const header = new DataView(packet.buffer);
      header.setUint32(0, selection.length, true);
      for (const [index, page] of selection.entries()) {
        const { document, page: number, turns = 0 } = page;
        if (!Number.isInteger(document) || document < 1 || document > pdfs.length
          || !Number.isInteger(number) || number < 1 || number > maxDocuments
          || !Number.isInteger(turns) || turns < 0 || turns > 3) {
          throw new RangeError("Invalid document, page or rotation.");
        }
        const offset = 4 + index * 12;
        header.setUint32(offset, document, true);
        header.setUint32(offset + 4, number, true);
        header.setUint32(offset + 8, turns, true);
      }
      const { bytes } = await invoke("assemble", packet, (_, instance) => instance.exports[name]());
      return bytes;
    },
    async visualRedaction(pdf, rectangles = null) {
      const name = "pressjet_visual_redaction";
      if (!reusable || !exports.includes(name)) throw new Error("This engine module cannot redact PDFs");
      pdfBytes(pdf);
      const selection = encoder.encode(JSON.stringify(rectangles));
      if (selection.length > 64 * 1024) throw new RangeError("Redaction selections exceed 64 KiB");
      const bytes = new Uint8Array(4 + selection.length + pdf.length);
      new DataView(bytes.buffer).setUint32(0, selection.length, true);
      bytes.set(selection, 4);
      bytes.set(pdf, 4 + selection.length);
      const { bytes: result } = await invoke("visual-redaction", bytes, (_, instance) => instance.exports[name]());
      return result;
    },
    async renderDocument(layout, options) {
      const { inspect, fields } = inspection(options ?? {});
      return render("generate", { ...fields, version: 1, layout }, inspect);
    },
    async renderHtml(html, options) {
      // `compile` refuses keys it does not know, so the inspection options stay out of the request.
      const { inspect: wanted, pages, ...htmlOptions } = options ?? {};
      const { inspect, fields } = inspection({ inspect: wanted, pages });
      return render("html", { ...htmlOptions, ...fields, version: 1, html }, inspect);
    },
  };
}
