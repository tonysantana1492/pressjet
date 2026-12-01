// Measure first and subsequent PDFs in fresh Chromium-based browser contexts over loopback HTTP.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { dirname, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright-core");
const bench = fileURLToPath(new URL("../", import.meta.url));
const sources = {
  pressjet: resolve(bench, "../sdks/wasm/dist"),
  forme: dirname(require.resolve("@formepdf/html")),
};
if (process.env.BASELINE_SDK_DIR) sources.previous = resolve(process.env.BASELINE_SDK_DIR);
const html = execFileSync("python3", ["-c",
  'from compare import CSS_FOOTER, gotenberg_html; print(gotenberg_html(1).replace("</head>", CSS_FOOTER+"</head>"))',
], { cwd: bench, encoding: "utf8" });

const server = createServer(async (req, res) => {
  const [, engine, ...parts] = new URL(req.url, "http://localhost").pathname.split("/");
  if (!engine) {
    res.writeHead(200, { "Content-Type": "text/html" }).end("<title>Local PDF benchmark</title>");
    return;
  }
  try {
    const root = sources[engine];
    const path = resolve(root, ...parts);
    if (!path.startsWith(root + sep)) throw Error("unknown file");
    const data = await readFile(path);
    res.writeHead(200, { "Content-Type": path.endsWith(".wasm") ? "application/wasm" : "text/javascript",
      "Cache-Control": "no-store" }).end(data);
  } catch {
    res.writeHead(404).end();
  }
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
let browser;
try {
  browser = await chromium.launch({ executablePath: process.argv[2], args: ["--no-sandbox"] });
  const engines = Object.keys(sources);
  for (let trial = 0; trial < 9; trial++) {
    for (let index = 0; index < engines.length; index++) {
      const engine = engines[(index + trial) % engines.length];
      const context = await browser.newContext();
      try {
        const page = await context.newPage();
        await page.goto("http://127.0.0.1:" + server.address().port);
        const { pdf, firstMs, warmMs } = await page.evaluate(async ({ html, engine }) => {
          const start = performance.now();
          let renderer;
          if (engine === "forme") {
            const [api, module] = await Promise.all([import("/forme/worker.js"),
              WebAssembly.compileStreaming(fetch("/forme/pkg-web/forme_pdf_html_bg.wasm"))]);
            await api.init(module);
            renderer = api;
          } else {
            const [api, module] = await Promise.all([import("/" + engine + "/renderer.js"),
              WebAssembly.compileStreaming(fetch("/" + engine + "/pressjet.wasm"))]);
            renderer = api.createRenderer(module);
          }
          const { pdf } = await renderer.renderHtml(html);
          const firstMs = performance.now() - start;
          const warmMs = [];
          for (let i = 0; i < 7; i++) {
            const begin = performance.now();
            await renderer.renderHtml(html);
            warmMs.push(performance.now() - begin);
          }
          return { pdf: Array.from(pdf), firstMs, warmMs };
        }, { html, engine });
        const text = execFileSync("pdftotext", ["-layout", "-", "-"], { input: Buffer.from(pdf) }).toString();
        assert.match(text, /Item 0001:/);
        assert.equal(text.match(/\$100\.00/g)?.length, 2);
        assert.match(text, /Page 1 of 1/);
        console.log(JSON.stringify({ engine, browser: browser.version(), trial: trial + 1, firstMs, warmMs }));
      } finally {
        await context.close();
      }
    }
  }
} finally {
  await browser?.close();
  server.close();
}
