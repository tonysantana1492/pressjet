// Compare the installed modular SDK with its single-module reference.
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";

const load = (dir) => import(pathToFileURL(resolve(dir, "index.js")));
const [base, split] = await Promise.all(process.argv.slice(2, 4).map(load));
const pkg = resolve(process.argv[3]);
const module = (name) => new WebAssembly.Module(gunzipSync(readFileSync(resolve(pkg, name + ".wasm.pjz"))));
const core = module("engine");
assert.ok(WebAssembly.Module.imports(core).some((i) => i.module === "placeholder"));
assert.ok(WebAssembly.Module.imports(module("extension")).every((i) => i.module === "primary"));
const html = "<h1>Résumé</h1><p>Printing a document.</p>";
const inline = readFileSync("bench/fidelity/fixtures/html/inline-image.html", "utf8");
const mixed = [html, inline, "<p dir=rtl>مرحبا بالعالم</p>", "<p>漢字</p>", html];
const render = async (sdk) => Promise.allSettled(mixed.map((input) => sdk.renderHtml(input)));
const original = await render(base);
const actual = await render(split);
for (const [i, result] of original.entries()) {
  assert.equal(actual[i].status, result.status);
  if (result.status === "fulfilled") assert.deepEqual(actual[i].value, result.value);
  else assert.equal(actual[i].reason.message, result.reason.message);
}
assert.equal(actual[0].status, "fulfilled");
assert.equal(actual[1].status, "fulfilled");
const layout = JSON.parse(readFileSync("spec/fixtures/invoice.document.json", "utf8"));
assert.deepEqual(await split.renderDocument(layout), await base.renderDocument(layout));
console.log("Split printer matches HTML, images, fallback, queued calls and native layout");
