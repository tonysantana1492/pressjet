// Verify byte parity before comparing timings. Alternate which version goes first.
import { readFileSync, readdirSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const [previous, current, directory, previousDirectory = directory] = process.argv.slice(2);
const load = path => import(pathToFileURL(resolve(path, "index.js")));
const before = await load(previous);
const { PressJet } = await load(current);
const files = readdirSync(directory).filter(f => f.endsWith(".html")).sort();
assert.equal(files.length, 1000);
const samples = [[], []];
for (const [i, file] of files.entries()) {
  const html = readFileSync(resolve(directory, file), "utf8");
  if (previousDirectory !== directory) {
    assert.equal(readFileSync(resolve(previousDirectory, file), "utf8"), html, file);
  }
  const expected = [previousDirectory, directory].map(dir =>
    readFileSync(resolve(dir, file.replace(".html", ".pj.pdf"))));
  for (const j of i % 2 ? [0, 1] : [1, 0]) {
    const start = performance.now();
    const pdf = j ? await PressJet.html(html) : (await before.renderHtml(html)).pdf;
    samples[j].push(performance.now() - start);
    assert.deepEqual(Buffer.from(pdf), expected[j], file);
  }
}
for (const [index, times] of samples.entries()) {
  times.sort((a,b) => a-b);
  console.log(index ? "unified" : "previous", {
    pairs: times.length, median: (times[499]+times[500])/2, p95: times[949],
  });
}
