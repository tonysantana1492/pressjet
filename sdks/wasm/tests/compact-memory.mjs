// Run from the repository root with the installed modular SDK.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gunzipSync } from "node:zlib";
const pkg = resolve(process.argv[2]);
const { createCompactRenderer } = await import(pathToFileURL(resolve(pkg, "runtime.js")));
const read = (name) => gunzipSync(readFileSync(resolve(pkg, name + ".pjz")));
const core = await WebAssembly.compile(read("engine.wasm"));
const seen = new Set();
let extensions = 0;
const renderer = createCompactRenderer(core, {
  readFont(name) {
    assert.ok(!seen.has(name));
    seen.add(name);
    return read("fonts/" + name);
  },
  readExtension() {
    extensions++;
    return WebAssembly.compile(read("extension.wasm"));
  },
});
const input = readFileSync("bench/fidelity/fixtures/html/inline-image.html", "utf8");
const start = renderer.renderHtml(input);
const release = renderer.releaseMemory();
const next = renderer.renderHtml(input);
const [first, bytes, second] = await Promise.all([start, release, next]);
assert.ok(bytes > 0);
assert.deepEqual(first, second);
assert.equal(extensions, 1);
assert.ok((await renderer.releaseMemory()) > 0);
assert.equal(await renderer.releaseMemory(), 0);
assert.deepEqual(first, await renderer.renderHtml(input));
console.log("Released", bytes, "linear bytes, retained fonts and linked code, queued outputs identical");

// A discarded comment changes the request size, never the resulting table.
// A guest retaining both JSON copies through layout used over 16 MiB here.
const table = "<table><thead><tr><th>Item</th><th>Amount</th></tr></thead><tbody>" +
  Array.from({length:180}, (_, i) =>
    `<tr><td>Service ${i}</td><td><strong>${i + 1}</strong></td></tr>`).join("") +
  "</tbody></table>";
await renderer.releaseMemory();
const plain = await renderer.renderHtml(table);
await renderer.releaseMemory();
const padded = await renderer.renderHtml("<!--" + "x".repeat(1900000) + "-->" + table);
const peak = await renderer.releaseMemory();
assert.deepEqual(padded, plain);
assert.ok(peak > 0 && peak <= 14 * 2 ** 20, `Large request used ${peak} linear bytes`);
