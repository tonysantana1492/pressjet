// Run in Node with two modular SDK directories. Each case starts with a fresh
// WASM instance. Linear memory only grows, even when Rust reuses freed blocks.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const packages = process.argv.slice(2);
assert.equal(packages.length, 2, "Supply previous and candidate package directories");
const renderers = await Promise.all(packages.map(async dir => {
  const sdk = await import(pathToFileURL(resolve(dir, "index.js")));
  return sdk.getRenderer();
}));
const table = rows => '<table><thead><tr><th>Item</th><th>Amount</th></tr></thead><tbody>' +
  Array.from({length:rows}, (_, i) =>
    `<tr><td>Service ${i}</td><td><strong>${i + 1}</strong></td></tr>`).join("") +
  '</tbody></table>';
const cases = {
  small: table(8),
  table: table(180),
  long: table(420),
  largeInput: '<!--' + "x".repeat(1900000) + '-->' + table(180),
  image: readFileSync("bench/fidelity/fixtures/html/inline-image.html", "utf8"),
  jpeg: '<img width="260" src="data:image/jpeg;base64,' +
    readFileSync("templates/_assets/photo-landscape.jpg").toString("base64") + '">',
};
const results = {};
for (const [name, html] of Object.entries(cases)) {
  const outputs = [];
  const capacity = [];
  for (const renderer of renderers) {
    outputs.push(await renderer.renderHtml(html));
    const bytes = await renderer.releaseMemory();
    assert.ok(bytes > 0, name + " auto-retired, measure before retirement");
    capacity.push(bytes / 2 ** 20);
  }
  assert.deepEqual(outputs[1], outputs[0], name);
  results[name] = {previousMiB:capacity[0], candidateMiB:capacity[1], pdfBytes:outputs[0].pdf.length};
}
console.log(JSON.stringify(results, null, 2));
