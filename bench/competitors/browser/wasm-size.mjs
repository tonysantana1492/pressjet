// Analyze the actual packaged printer. Sizes exclude HTTP headers and npm metadata.
import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { brotliCompressSync, gunzipSync, gzipSync } from "node:zlib";
import assert from "node:assert/strict";

const file = process.argv[2];
const packed = readFileSync(file);
const wasm = file.endsWith(".pjz") ? gunzipSync(packed) : packed;
assert.ok(WebAssembly.validate(wasm), "Invalid WebAssembly module");
let offset = 8;
function u32() {
  let value = 0;
  for (let shift = 0; shift < 35; shift += 7) {
    const byte = wasm.readUInt8(offset++);
    value += (byte & 127) * 2 ** shift;
    if (byte < 128) return value;
  }
  throw new Error("Invalid section length");
}

const sections = [];
const functions = [];
let imports = 0;
while (offset < wasm.length) {
  const id = wasm.readUInt8(offset++);
  const length = u32();
  const end = offset + length;
  sections.push({id, offset, length});
  if (id === 2) {
    const module = new WebAssembly.Module(wasm);
    imports = WebAssembly.Module.imports(module).filter(i => i.kind === "function").length;
  }
  if (id === 10) {
    const count = u32();
    for (let i = 0; i < count; i++) {
      const bytes = u32();
      functions.push({index: i + imports, offset, bytes});
      offset += bytes;
    }
    assert.equal(offset, end);
  }
  offset = end;
}
assert.equal(offset, wasm.length);
functions.sort((a,b) => b.bytes - a.bytes);
console.log(JSON.stringify({
  sha256:createHash("sha256").update(wasm).digest("hex"),
  fileBytes:packed.length, decodedBytes:wasm.length,
  gzip9:gzipSync(wasm,{level:9}).length,
  brotli11:brotliCompressSync(wasm).length,
  sections, definedFunctions:functions.length, largestFunctions:functions.slice(0,10),
}, null, 2));
