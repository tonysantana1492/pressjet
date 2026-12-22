import { createCompactRenderer } from "./runtime.js";
import { urls, extensionHash } from "./urls.js";
import { read } from "#reader";

export function load(module) {
  return createCompactRenderer(module, {
    transferAssets: true,
    readExtension: extensionHash ? async () => {
      const bytes = await read(urls["extension.wasm"]());
      const hash = await globalThis.crypto.subtle.digest("SHA-256", bytes);
      const hex = Array.from(new Uint8Array(hash), n => n.toString(16).padStart(2, "0")).join("");
      if (hex !== extensionHash) throw new Error("Printer extension mismatch");
      return WebAssembly.compile(bytes);
    } : undefined,
    readFont: name => read(urls[name]()),
    readPatterns: name => read(urls[name]()),
  });
}
