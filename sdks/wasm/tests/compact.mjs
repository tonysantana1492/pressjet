import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { resolve, join } from "node:path";
import { pathToFileURL } from "node:url";
import { brotliDecompressSync } from "node:zlib";
import { createRenderer } from "../renderer.js";

const directory = resolve(process.argv[2] || "target/wasm-compact");
const { createCompactRenderer } = await import(pathToFileURL(join(directory, "package/index.js")));
const packed = readFileSync(join(directory, "package/engine.wasm.br"));
const binary = brotliDecompressSync(packed);
assert.ok(binary.equals(readFileSync(join(directory, "assets/engine.wasm"))));
const compact = await WebAssembly.compile(binary);
if (process.argv.includes("--fallback")) {
  Object.defineProperty(WebAssembly, "Suspending", { value: undefined });
}
const full = await WebAssembly.compile(readFileSync(process.argv[3] || "target/wasm32-wasip1/release/pressjet_wasm.wasm"));
const reference = createRenderer(full);
const seen = new Set();
const read = name => readFileSync(join(directory, "assets/fonts", name));
let loads = 0;
const renderer = createCompactRenderer(compact, {
  readPatterns(name) {
    loads++;
    return readFileSync(join(directory, "assets", name));
  },
  async readFont(name) {
    assert.ok(!seen.has(name), "already loaded " + name);
    seen.add(name);
    return read(name);
  },
});
assert.equal(seen.size, 0);
const cases = ["browser", "compat"].flatMap(dir => {
  const base = resolve("bench/fidelity", dir);
  return readdirSync(base).filter(f => f.endsWith(".html")).map(f => [f, readFileSync(join(base, f), "utf8")]);
});
assert.ok(cases.length >= 21);
for (const [name, html] of cases) {
  const options = { onMissingResource: "browser" };
  const actual = await renderer.renderHtml(html, options);
  const expected = await reference.renderHtml(html, options);
  assert.ok(Buffer.from(expected.pdf).equals(actual.pdf), "PDF changed for " + name);
  // Equally ranked declarations can arrive in either hash iteration order.
  // Compare the full multiset and preserve the diagnostic severity sequence.
  const records = list => list.map(d => JSON.stringify(d)).sort();
  assert.deepEqual(actual.diagnostics.map(d => d.severity), expected.diagnostics.map(d => d.severity), name);
  assert.deepEqual(records(actual.diagnostics), records(expected.diagnostics), name);
}
assert.equal(loads, 0, "ordinary documents should not fetch the dictionaries");
const narrow = '<p lang="en" style="width:45pt;hyphens:auto">internationalization representation</p>';
for (let i = 0; i < 2; i++) {
  const expected = await reference.renderHtml(narrow);
  const actual = await renderer.renderHtml(narrow);
  assert.ok(Buffer.from(expected.pdf).equals(actual.pdf));
}
assert.equal(loads, 1);
const labels = ["first", "second", "third"];
const batch = await Promise.all(labels.map(s => renderer.renderHtml("<b>" + s + "</b>")));
for (const [i, s] of labels.entries()) {
  const expected = await reference.renderHtml("<b>" + s + "</b>");
  assert.ok(Buffer.from(expected.pdf).equals(batch[i].pdf));
}
const layout = JSON.parse(readFileSync("spec/fixtures/invoice.document.json", "utf8"));
const native = await renderer.renderDocument(layout);
assert.ok(Buffer.from((await reference.renderDocument(layout)).pdf).equals(native.pdf));
await assert.rejects(renderer.renderHtml("x", { inspect: true }), /full PressJet/);
await assert.rejects(renderer.preload(["../other"]), /Unknown/);
const name = seen.values().next().value;
let broken = true;
const recovering = createCompactRenderer(compact, {
  readFont(file) {
    const bytes = read(file);
    if (broken) bytes[0] ^= 1;
    return bytes;
  },
});
await assert.rejects(recovering.renderHtml("<p>Example</p>"), /Unexpected asset/);
broken = false;
await recovering.preload([name, name]);
await recovering.renderHtml("<p>Example</p>");
console.log(cases.length, "identical HTML PDFs and diagnostics, native render, queue, cache and recovery OK");
for (const transferAssets of [false, true]) {
  const data = Uint8Array.from(read(name)).buffer;
  const length = data.byteLength;
  const reader = createCompactRenderer(compact, {readFont: () => data, transferAssets});
  await reader.preload([name]);
  assert.equal(data.byteLength, transferAssets && data.transferToFixedLength ? 0 : length);
  await reader.preload([name]);
}
