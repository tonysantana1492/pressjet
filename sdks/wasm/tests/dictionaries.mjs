// Compare every ISO alias and break flag to the unsplit dictionary reactor.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { WASI } from "node:wasi";

function load(file) {
  const wasi = new WASI({ version: "preview1" });
  const instance = new WebAssembly.Instance(new WebAssembly.Module(readFileSync(file)), wasi.getImportObject());
  wasi.initialize(instance);
  return instance.exports;
}
const all = load(process.argv[2]);
const packs = ["common", "other"].map(name => load(resolve(process.argv[3], "patterns-" + name + ".wasm")));
function breaks(module, iso, word) {
  const input = Buffer.from(word);
  const ptr = module.pressjet_word(input.length);
  new Uint8Array(module.memory.buffer, ptr, input.length).set(input);
  module.pressjet_breaks(iso, 2, 2);
  return new Uint8Array(module.memory.buffer, ptr, input.length).slice();
}
let count = 0;
for (let a = 97; a <= 122; a++) for (let b = 97; b <= 122; b++) {
  const iso = a | (b << 8);
  const matches = packs.filter(p => p.pressjet_supports(iso));
  assert.equal(matches.length, all.pressjet_supports(iso));
  if (!matches.length) continue;
  count++;
  for (const word of ["internationalization", "automáticamente", "Donaudampfschifffahrt", "образование", "καλημέρα", "संस्कृतम्"]) {
    assert.deepEqual(breaks(matches[0], iso, word), breaks(all, iso, word));
  }
}
assert.ok(count >= 50);
console.log(count, "ISO routes match");
