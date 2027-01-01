// Run from the repository root against the installed tarball in a scratch app.
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gunzipSync } from "node:zlib";
import { createRenderer } from "../renderer.js";

const pkg = resolve(process.argv[2]);
const full = createRenderer(await WebAssembly.compile(readFileSync(process.argv[3])));
const assets = resolve(process.argv[4]);
const { renderHtml } = await import(pathToFileURL(resolve(pkg, "index.js")));
const files = readdirSync(pkg, { recursive: true });
const size = files.reduce((n, name) => {
  const info = statSync(resolve(pkg, name));
  return n + (info.isFile() ? info.size : 0);
}, 0);
const editor = process.argv[5];
const extra = editor ? ["editor.wasm.pjz", "editor-runtime.d.ts",
  "editor-runtime.js", "edit.js", "edit.d.ts"].reduce((n, file) => n + statSync(resolve(pkg, file)).size, 0) : 0;
assert.ok(size - extra < 15_000_000, "Print package exceeds budget: " + (size - extra));
if (editor) {
  assert.ok(extra < 1_250_000, "Editor exceeds budget: " + extra);
  assert.ok(gunzipSync(readFileSync(resolve(pkg, "editor.wasm.pjz"))).equals(readFileSync(editor)));
}
const fonts = readdirSync(resolve(assets, "fonts")).filter(f => f.endsWith(".ttf"));
assert.equal(fonts.length, 22);
assert.ok(fonts.includes("NotoSansArabic-Regular.ttf"));
assert.ok(fonts.includes("DejaVuSansMono.ttf"));
assert.ok(fonts.includes("Transport.ttf"));
const dictionaries = JSON.parse(readFileSync(resolve(assets, "patterns.json")));
const packed = files.includes("engine.wasm.pjz");
const split = files.includes("extension.wasm.pjz");
const modules = split ? resolve(assets, "../split") : assets;
for (const name of split ? ["engine","extension"] : packed ? ["engine"] : []) {
  assert.ok(gunzipSync(readFileSync(resolve(pkg, name+".wasm.pjz"))).equals(readFileSync(resolve(modules, name+".wasm"))));
}
assert.equal(files.filter(f => f.endsWith(".pjz")).length, fonts.length + dictionaries.length + Number(packed) + Number(split) + Number(!!editor));
for (const name of [...dictionaries, ...fonts.map(f => "fonts/" + f)]) {
  const raw = readFileSync(resolve(assets, name));
  assert.ok(gunzipSync(readFileSync(resolve(pkg, name + ".pjz"))).equals(raw), name);
}
let count = 0;
for (const dir of ["browser", "compat"]) {
  const base = resolve("bench/fidelity", dir);
  for (const file of readdirSync(base).filter(f => f.endsWith(".html"))) {
    const html = readFileSync(resolve(base, file), "utf8");
    const options = { onMissingResource: "browser" };
    const actual = await renderHtml(html, options);
    const expected = await full.renderHtml(html, options);
    assert.ok(Buffer.from(expected.pdf).equals(actual.pdf), file);
    count++;
  }
}
assert.ok(count >= 21);
console.log(size, "bytes installed,", fonts.length, "fonts, dictionaries and", count, "PDFs identical");
