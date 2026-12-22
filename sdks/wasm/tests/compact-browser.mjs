// Run with the same Playwright setup as tests/browser.mjs. Both builds use
// local assets. Compare PDF bytes before reporting any times.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { resolve } from "node:path";
import { brotliCompressSync } from "node:zlib";
import { chromium } from "playwright";

const base = resolve(process.argv[2] ?? "target/wasm-compact");
const full = resolve(process.argv[3] ?? "sdks/wasm/dist");
const routes = new Map();
function asset(name, path, compressed = false) {
  const bytes = readFileSync(path);
  routes.set("/" + name, compressed ? bytes : brotliCompressSync(bytes, { params: { 1: 6 } }));
}
asset("compact.js", resolve(base, "package/index.js"));
asset("compact.wasm", resolve(base, "package/engine.wasm.br"), true);
asset("full.js", resolve(full, "renderer.js"));
asset("full.wasm", resolve(full, "pressjet.wasm"));
const faces = ["LiberationSerif-Regular.ttf", "LiberationSerif-Bold.ttf"];
for (const name of [...faces, "LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf"]) {
  asset(name, resolve(base, "assets/fonts", name));
}
const server = createServer((req, res) => {
  if (req.url === "/") return res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html>");
  const bytes = routes.get(req.url);
  if (!bytes) return res.writeHead(404).end();
  const type = req.url.endsWith(".js") ? "text/javascript" : req.url.endsWith(".wasm") ? "application/wasm" : "font/ttf";
  res.writeHead(200, { "content-type": type, "content-encoding": "br", "content-length": bytes.length }).end(bytes);
});
const documents = [
  "<h1>Invoice 42</h1><p>Payment due today.</p>",
  readFileSync("bench/fidelity/browser/bootstrap4-invoice.html", "utf8"),
  "<table>" + Array.from({ length: 140 }, (_, i) => `<tr><td>Row ${i}</td><td>First column</td></tr>`).join("") + "</table>",
];
const browser = await chromium.launch({ executablePath: process.env.PRESSJET_TEST_BROWSER });
try {
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const page = await browser.newPage();
  await page.goto("http://127.0.0.1:" + server.address().port);
  const { stats, hashes } = await page.evaluate(async ({ documents, faces }) => {
    const renderers = {};
    const stats = {};
    const hashes = {};
    const fetchBytes = name => fetch("/" + name).then(r => r.arrayBuffer());
    for (const id of ["full", "compact"]) {
      const start = performance.now();
      const preload = new Map(id === "compact" ? faces.map(name => [name, fetchBytes(name)]) : []);
      const [sdk, module] = await Promise.all([
        import("/" + id + ".js"), WebAssembly.compileStreaming(fetch("/" + id + ".wasm")),
      ]);
      const renderer = id === "full" ? sdk.createRenderer(module) :
        sdk.createCompactRenderer(module, { readFont: name => preload.get(name) ?? fetchBytes(name) });
      if (id === "compact") await renderer.preload(faces);
      renderers[id] = renderer;
      hashes[id] = [];
      for (const html of documents) {
        const { pdf } = await renderer.renderHtml(html);
        stats[id] ??= { first: performance.now() - start, samples: [] };
        hashes[id].push(Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", pdf))));
      }
    }
    for (let i = 0; i < 41; i++) {
      for (const id of i % 2 ? ["full", "compact"] : ["compact", "full"]) {
        const start = performance.now();
        for (const html of documents) await renderers[id].renderHtml(html);
        if (i >= 6) stats[id].samples.push(performance.now() - start);
      }
    }
    return { stats, hashes };
  }, { documents, faces });
  assert.deepEqual(hashes.full, hashes.compact);
  for (const [name, { first, samples }] of Object.entries(stats)) {
    console.log(browser.version(), name, { first, medianBatch: samples.sort((a, b) => a - b)[17] });
  }
  console.log("First export bytes", ["compact.js", "compact.wasm", ...faces]
    .reduce((total, path) => total + routes.get("/" + path).length, 0));
} finally {
  server.close();
  await browser.close();
}
