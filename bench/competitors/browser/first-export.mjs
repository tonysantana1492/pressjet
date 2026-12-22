// Run against two installed packages and the saved HTML/PressJet PDF pairs.
// Serve SDK files directly with an import map, without Vite or HTTP Brotli.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { createServer } from "node:http";
import { resolve } from "node:path";
import { chromium } from "playwright-core";

const [before, after, corpus] = process.argv.slice(2);
const assets = new Map();
for (const [id, dir] of [
  ["before", before],
  ["after", after],
]) {
  for (const file of readdirSync(dir, { recursive: true })) {
    if (!/\.(js|pjz)$/.test(file)) continue;
    assets.set("/" + id + "/" + file, readFileSync(resolve(dir, file)));
  }
}
const server = createServer((req, res) => {
  if (req.url === "/before/" || req.url === "/after/") {
    res.writeHead(200, { "Content-Type": "text/html" });
    return res.end('<script type="importmap">{"imports":{"#reader":"./web.js"}}</script>');
  }
  const bytes = assets.get(req.url);
  if (!bytes) return res.writeHead(404).end();
  res.writeHead(200, {
    "Content-Length": bytes.length,
    "Content-Type": req.url.endsWith(".js") ? "text/javascript" : "application/octet-stream",
  });
  res.end(bytes);
});
const files = readdirSync(corpus)
  .filter((file) => /-(7|38)\.html$/.test(file))
  .sort();
assert.equal(files.length, 20);
await new Promise((done) => server.listen(0, "127.0.0.1", done));
try {
  for (const [index, file] of files.entries()) {
    const input = readFileSync(resolve(corpus, file), "utf8");
    const expected = readFileSync(resolve(corpus, file.replace(/\.html$/, ".pj.pdf")));
    const result = { file };
    for (const id of index % 2 ? ["before", "after"] : ["after", "before"]) {
      const browser = await chromium.launch({
        executablePath: process.env.CHROME || "/usr/bin/google-chrome",
      });
      try {
        const page = await browser.newPage();
        await page.goto("http://127.0.0.1:" + server.address().port + "/" + id + "/");
        const client = await page.context().newCDPSession(page);
        await client.send("Network.enable");
        await client.send("Network.emulateNetworkConditions", {
          offline: false,
          latency: 0,
          downloadThroughput: 6250000,
          uploadThroughput: -1,
        });
        const { pdf, ...metrics } = await page.evaluate(async (html) => {
          const start = performance.now();
          const { getRenderer } = await import("./index.js");
          const printer = await getRenderer();
          const { pdf } = await printer.renderHtml(html);
          const ms = performance.now() - start;
          const entries = performance
            .getEntriesByType("resource")
            .filter((e) => e.name.endsWith(".js") || e.name.endsWith(".pjz"));
          const bytes = entries.reduce((total, e) => total + e.encodedBodySize, 0);
          const extended = entries.some((e) => e.name.endsWith("/extension.wasm.pjz"));
          return { ms, bytes, extended, pdf: Array.from(pdf) };
        }, input);
        assert.ok(Buffer.from(pdf).equals(expected), file);
        result[id] = metrics;
      } finally {
        await browser.close();
      }
    }
    console.log(JSON.stringify(result));
  }
} finally {
  server.close();
}
