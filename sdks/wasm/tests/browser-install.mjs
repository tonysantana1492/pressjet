// Run a copy of this script in a disposable project with the packed SDK,
// React, react-dom, Vite and playwright-core installed. No public/ assets.
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { createServer, build, preview } from "vite";
import { chromium } from "playwright-core";
import { renderHtml } from "@pressjet/wasm-browser";

const markup = "<section><h1>Invoice 42</h1><p>Paid</p></section>";
const expected = (await renderHtml(markup)).pdf;
writeFileSync("index.html", '<div id="app"></div><script type="module" src="./main.jsx"></script>', { flag: "wx" });
writeFileSync("main.jsx", `
import React from "react";
import { createRoot } from "react-dom/client";
import { renderPdf } from "@pressjet/wasm-browser/react";
import { renderHtml, getRenderer } from "@pressjet/wasm-browser";
window.release = async () => (await getRenderer()).releaseMemory();
window.invoice = async () => Array.from((await renderPdf(${markup})).pdf);
window.narrow = async () => (await renderHtml('<p lang="en" style="hyphens:auto;width:45pt">internationalization</p>')).pdf.length;
createRoot(document.getElementById("app")).render(<button>Print</button>);
`, { flag: "wx" });
const browser = await chromium.launch({ executablePath: process.env.PRESSJET_TEST_BROWSER });
try {
  for (const dev of [false, true]) {
    const config = { base: "/sample/", logLevel: "warn" };
    if (process.env.PRESSJET_TEST_HTTP === "1") {
      const { pressjetHttp } = await import("@pressjet/wasm-browser/vite");
      config.plugins = [pressjetHttp()];
    }
    if (!dev) await build(config);
    const server = dev ? await createServer(config) : await preview(config);
    if (dev) await server.listen();
    try {
      const page = await browser.newPage();
      const requests = [];
      page.on("request", request => {
        const path = new URL(request.url()).pathname;
        if (/\.(wasm|ttf|pjz)$/.test(path)) requests.push(path);
      });
      await page.goto(server.resolvedUrls.local[0], { waitUntil: "networkidle" });
      assert.deepEqual(requests, []);
      await page.route("**/engine*.{wasm,pjz}", route => route.fulfill({ status: 503 }), { times: 1 });
      await assert.rejects(page.evaluate(() => window.invoice()), /503/);
      requests.length = 0;
      assert.ok(Buffer.from(await page.evaluate(() => window.invoice())).equals(expected));
      assert.equal(requests.length, 3);
      if (!dev && process.env.PRESSJET_TEST_HTTP === "1") assert.match(requests[0], /\.wasm$/);
      assert.equal(requests.filter(p => p.includes(".ttf") && p.endsWith(".pjz")).length, 2);
      assert.match(requests[0], /engine.*\.(wasm|pjz)$/);
      requests.length = 0;
      assert.ok(Buffer.from(await page.evaluate(() => window.invoice())).equals(expected));
      assert.deepEqual(requests, []);
      assert.ok(await page.evaluate(() => window.release()) > 0);
      assert.equal(await page.evaluate(() => window.release()), 0);
      assert.ok(Buffer.from(await page.evaluate(() => window.invoice())).equals(expected));
      assert.deepEqual(requests, []);
      assert.ok(await page.evaluate(() => window.narrow()));
      assert.equal(requests.length, 1);
      assert.match(requests[0], /patterns.*\.pjz$/);
      await page.close();
      console.log(dev ? "dev" : "production", "lazy loading, retry, Node parity and reuse OK");
    } finally {
      await server.close();
    }
  }
} finally {
  await browser.close();
}
