// Run in an empty Vite consumer with the split tarball installed.
// Pass the path to the inline-image fixture and the reference SDK.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gzipSync } from "node:zlib";
import { build, preview } from "vite";
import { chromium } from "playwright-core";

const input = readFileSync(process.argv[2], "utf8");
const reference = await import(pathToFileURL(resolve(process.argv[3], "index.js")));
const expected = (await reference.renderHtml(input)).pdf;
writeFileSync("index.html", '<script type="module" src="./main.js"></script>', { flag: "wx" });
writeFileSync(
  "main.js",
  'import {PressJet} from "@pressjet/wasm-browser"; window.pdf = html => PressJet.html(html).then(bytes => Array.from(bytes));',
  { flag: "wx" },
);
await build({ logLevel: "warn" });
const browser = await chromium.launch({ executablePath: process.env.PRESSJET_TEST_BROWSER });
try {
  const server = await preview({ logLevel: "warn" });
  try {
    for (const fallback of [false, true]) {
      const page = await browser.newPage();
      if (fallback)
        await page.addInitScript(() => {
          WebAssembly.Suspending = undefined;
        });
      let downloads = 0;
      await page.route("**/extension*.pjz", async (route) => {
        downloads++;
        if (downloads === 1) return route.fulfill({ status: 503 });
        if (downloads === 2) return route.fulfill({ body: gzipSync("wrong module") });
        return route.continue();
      });
      await page.goto(server.resolvedUrls.local[0], { waitUntil: "networkidle" });
      const render = (html) => page.evaluate((x) => window.pdf(x), html);
      assert.ok((await render("<p>Hello</p>")).length);
      assert.equal(downloads, 0);
      await assert.rejects(render(input), /503/);
      await assert.rejects(render(input), /Printer extension mismatch/);
      for (const pdf of await Promise.all([render(input), render(input)])) {
        assert.ok(Buffer.from(pdf).equals(expected));
      }
      assert.equal(downloads, 3);
      await page.close();
    }
  } finally {
    await server.close();
  }
} finally {
  await browser.close();
}
console.log("Lazy code, retry, integrity, reuse and non-JSPI fallback OK");
