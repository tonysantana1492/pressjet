// Use fresh guests to count independent first exports. A shared renderer would
// retain the extension after the first miss and hide subsequent cold paths.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gunzipSync } from "node:zlib";

const pkg = resolve(process.argv[2]);
const corpus = resolve(process.argv[3]);
const { createCompactRenderer } = await import(pathToFileURL(resolve(pkg, "runtime.js")));
const read = (name) => gunzipSync(readFileSync(resolve(pkg, name + ".pjz")));
const engine = await WebAssembly.compile(read("engine.wasm"));
const extension = await WebAssembly.compile(read("extension.wasm"));
const files = readdirSync(corpus)
  .filter((f) => f.endsWith(".html"))
  .sort();
assert.equal(files.length, 1000);
const groups = {};
for (const file of files) {
  const family = file.replace(/-\d+\.html$/, "");
  const row = (groups[family] ??= { core: 0, extended: 0 });
  let extended = false;
  const printer = createCompactRenderer(engine, {
    readFont: (name) => read("fonts/" + name),
    readPatterns: read,
    readExtension() {
      assert.ok(!extended);
      extended = true;
      return extension;
    },
  });
  const { pdf } = await printer.renderHtml(readFileSync(resolve(corpus, file), "utf8"));
  const expected = readFileSync(resolve(corpus, file.replace(/\.html$/, ".pj.pdf")));
  assert.ok(expected.equals(pdf), file);
  row[extended ? "extended" : "core"]++;
}
console.log(JSON.stringify(groups, null, 2));
