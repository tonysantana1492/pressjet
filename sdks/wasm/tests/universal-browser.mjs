// Copy into an empty Vite project inside the combined SDK test app.
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { build, preview, createServer } from "vite";
import { chromium } from "playwright-core";
import { PressJet } from "@pressjet/wasm-browser";

const markup = "<h1>Invoice 42</h1>";
const expected = Array.from(await PressJet.html(markup));
writeFileSync("index.html", '<script type="module" src="./main.jsx"></script>', {flag:"wx"});
writeFileSync("main.jsx", `
import React from "react";
import { PressJet } from "@pressjet/wasm-browser";
window.reactPdf = async () => Array.from(await PressJet.react(${markup}));
window.inWorker = () => new Promise((resolve, reject) => {
  const worker = new Worker(new URL("./worker.js", import.meta.url), { type:"module" });
  worker.onmessage = e => { worker.terminate(); resolve(e.data); };
  worker.onerror = e => { worker.terminate(); reject(new Error(e.message)); };
  worker.postMessage("${markup}");
});
window.hyphenate = lang => PressJet.html('<p lang="'+lang+'" style="hyphens:auto;width:45pt">internationalization</p>').then(pdf => pdf.length);
`, {flag:"wx"});
writeFileSync("worker.js", `
import { PressJet } from "@pressjet/wasm-browser";
onmessage = async e => {
  try {
    const bytes = await PressJet.html(e.data);
    const input = await PressJet.open(bytes);
    const output = await input.optimize().save({ metadata:{ title:"Worker" } });
    const saved = await PressJet.open(output);
    postMessage([Array.from(bytes), (await saved.inspect()).metadata.title]);
  } catch (error) { postMessage(String(error)); }
};
`, {flag:"wx"});
const browser = await chromium.launch({executablePath:process.env.PRESSJET_TEST_BROWSER});
try {
  for (const dev of [false, true]) {
    const config = { base:"/sample/", logLevel:"warn", worker:{format:"es"} };
    if (!dev) await build(config);
    const server = dev ? await createServer(config) : await preview(config);
    try {
      if (dev) await server.listen();
      const page = await browser.newPage();
      const requests = [];
      page.on("request", r => {
        const path = new URL(r.url()).pathname;
        if (path.endsWith(".pjz")) requests.push(path);
      });
      await page.goto(server.resolvedUrls.local[0], {waitUntil:"networkidle"});
      assert.deepEqual(requests, []);
      assert.deepEqual(await page.evaluate(() => window.reactPdf()), expected);
      assert.ok(!requests.some(p => /editor|patterns/.test(p)));
      requests.length = 0;
      for (const lang of ["en", "es", "de", "de"]) {
        assert.ok(await page.evaluate(lang => window.hyphenate(lang), lang));
      }
      const packs = requests.filter(p => p.includes("patterns"));
      assert.equal(packs.length, 2);
      assert.match(packs[0], /patterns-common/);
      assert.match(packs[1], /patterns-other/);
      assert.deepEqual(await page.evaluate(() => window.inWorker()), [expected,"Worker"]);
      await page.close();
      console.log(dev ? "dev" : "production", "React, split dictionaries and Worker OK");
    } finally {
      await server.close();
    }
  }
} finally {
  await browser.close();
}
