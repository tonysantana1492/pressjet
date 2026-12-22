// The build generates a digest for each of the exact built-in font programs.
import { ReactorIO } from "./reactor-io.js";
import assets from "pressjet:font-manifest";
import { createRenderer } from "./renderer.js";

class MissingAsset {
  constructor(name) { this.name = name; }
}

const decoder = new TextDecoder();
const hex = bytes => Array.from(bytes, n => n.toString(16).padStart(2, "0")).join("");

/** A print-only reactor with separately cacheable, byte-identical font assets. */
export function createCompactRenderer(module, { readFont, readPatterns, readExtension, transferAssets = false, maxInputBytes } = {}) {
  if (typeof readFont !== "function") throw new TypeError("Supply readFont(name) for compact rendering");
  if (!WebAssembly.Module.imports(module).some(i => i.module === "pressjet" && i.name === "font")) {
    throw new TypeError("Expected the compact PressJet module");
  }
  const cache = new Map();
  const loading = new Map();
  function load(name) {
    if (!Object.hasOwn(assets, name) || !Array.isArray(assets[name])) throw new Error("Unknown built-in font");
    if (cache.has(name)) return cache.get(name);
    if (!loading.has(name)) {
      const pending = Promise.resolve().then(() => {
        if (!name.endsWith(".wasm")) return readFont(name);
        if (!readPatterns) throw new Error("Automatic hyphenation requires readPatterns()");
        return readPatterns(name);
      }).then(async data => {
        // Verify a private, stable buffer. The browser loader owns fresh
        // fetch results and can relinquish them without a second full copy.
        const bytes = data instanceof ArrayBuffer
          ? new Uint8Array(transferAssets && data.transferToFixedLength
            ? data.transferToFixedLength() : data.slice(0))
          : new Uint8Array(data);
        const [length, digest] = assets[name];
        if (bytes.byteLength !== length ||
            hex(new Uint8Array(await globalThis.crypto.subtle.digest("SHA-256", bytes))) !== digest) {
          throw new Error("Unexpected asset data for " + name);
        }
        if (name.endsWith(".wasm")) {
          const module = await WebAssembly.compile(bytes);
          const wasi = new ReactorIO();
          const instance = await WebAssembly.instantiate(module, { wasi_snapshot_preview1: wasi.wasiImport });
          wasi.initialize(instance);
          cache.set(name, instance.exports);
        } else {
          cache.set(name, bytes);
        }
        return cache.get(name);
      }).finally(() => loading.delete(name));
      loading.set(name, pending);
    }
    return loading.get(name);
  }

  // JSPI suspends the current render until its exact face is ready. Engines
  // without JSPI restart only the first job that needs a previously unseen face.
  const suspend = typeof WebAssembly.Suspending === "function" && typeof WebAssembly.promising === "function";
  const promising = new WeakMap();
  const host = {
    imports(memory) {
      function font(ptr, len, dst, size) {
        const name = decoder.decode(new Uint8Array(memory().buffer, ptr, len));
        function copy(bytes) {
          if (bytes.length !== size) throw new Error("Engine and font versions differ");
          new Uint8Array(memory().buffer, dst, size).set(bytes);
        }
        if (cache.has(name)) return copy(cache.get(name));
        if (!suspend) throw new MissingAsset(name);
        return load(name).then(copy);
      }
      function hyphenate(ptr, len, iso, before, after, dst) {
        function apply(patterns) {
          const offset = patterns.pressjet_word(len);
          const buffer = () => new Uint8Array(patterns.memory.buffer, offset, len);
          buffer().set(new Uint8Array(memory().buffer, ptr, len));
          patterns.pressjet_breaks(iso, before, after);
          new Uint8Array(memory().buffer, dst, len).set(buffer());
        }
        const dictionary = assets.languages?.[iso] ?? (assets.languages ? null : "patterns.wasm");
        if (!dictionary) {
          new Uint8Array(memory().buffer, dst, len).fill(0);
          return;
        }
        if (cache.has(dictionary)) return apply(cache.get(dictionary));
        if (!suspend) throw new MissingAsset(dictionary);
        return load(dictionary).then(apply);
      }
      const js = fn => suspend ? new WebAssembly.Suspending(fn) : fn;
      return { font: js(font), hyphenate: js(hyphenate) };
    },
    render(instance, flags) {
      const fn = instance.exports.pressjet_render;
      if (!suspend) return fn(flags);
      if (!promising.has(fn)) promising.set(fn, WebAssembly.promising(fn));
      return promising.get(fn)(flags);
    },
  };
  // Binaryen leaves placeholder imports for calls to deferred functions.
  // A thrown marker retires the interrupted guest in renderer.invoke().
  // Only retry in a fresh instance, after the extension has patched its
  // function tables. Never reuse a partially executed WASI request.
  const missingCode = new Error("Deferred printer code");
  let extension;
  if (readExtension) {
    const placeholder = { load() { throw missingCode; } };
    host.instantiate = async (primary, imports) => {
      const guest = await WebAssembly.instantiate(primary, { ...imports, placeholder });
      if (extension) await WebAssembly.instantiate(extension, {primary: guest.exports});
      return guest;
    };
  }
  const renderer = createRenderer(module, { maxInputBytes }, host);
  let ready = Promise.resolve();
  const done = () => {};
  function enqueue(job) {
    const task = ready.then(job);
    // Never let the queue tail retain the caller's last PDF or exception.
    ready = task.then(done, done);
    return task;
  }
  function render(method, input, options) {
    return enqueue(async () => {
      if (options?.inspect) throw new Error("Inspection requires the full PressJet renderer");
      for (;;) {
        try {
          return await renderer[method](input, options);
        } catch (error) {
          if (error === missingCode && !extension) {
            extension = await readExtension();
            continue;
          }
          if (!(error instanceof MissingAsset)) throw error;
          await load(error.name);
        }
      }
    });
  }
  return {
    releaseMemory: () => enqueue(host.releaseMemory),
    async preload(names) { await Promise.all(names.map(load)); },
    renderDocument: (layout, options) => render("renderDocument", layout, options),
    renderHtml: (html, options) => render("renderHtml", html, options),
  };
}
