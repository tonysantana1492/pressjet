// Run in a fresh Vite project with the combined SDK and playwright-core.
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { build, preview } from "vite";
import { chromium } from "playwright-core";

writeFileSync("index.html", '<script type="module" src="./main.js"></script>', { flag: "wx" });
writeFileSync(
  "main.js",
  `
import { getRenderer } from "@pressjet/wasm-browser";
window.testBatch = async () => {
  const printer = await getRenderer();
  const row = "<tr><td>Package</td><td>Invoice line</td><td>123.45</td></tr>";
  const page = "<section><h2>Summary</h2><table>" + row.repeat(25) + "</table></section>";
  const html = "<style>section+section{break-before:page}table{width:100%}</style>" + page.repeat(12);
  const first = await printer.renderHtml(html);
  const count = performance.getEntriesByType("resource").length;
  const capacity = await printer.releaseMemory();
  const idle = await printer.releaseMemory();
  const second = await printer.renderHtml(html);
  const same = first.pdf.length === second.pdf.length && first.pdf.every((b,i) => b === second.pdf[i]);
  return {same, capacity, idle, extra:performance.getEntriesByType("resource").length - count};
};`,
  { flag: "wx" },
);
await build({ logLevel: "warn" });
const browser = await chromium.launch({ executablePath: process.env.PRESSJET_TEST_BROWSER });
try {
  const server = await preview({ logLevel: "warn" });
  try {
    const page = await browser.newPage();
    await page.goto(server.resolvedUrls.local[0], { waitUntil: "networkidle" });
    const result = await page.evaluate(() => window.testBatch());
    assert.ok(result.same && result.capacity > 0);
    assert.equal(result.idle, 0);
    assert.equal(result.extra, 0);
    console.log(
      "Guest capacity in bytes before release",
      result.capacity,
      "identical PDF without extra requests",
    );
  } finally {
    await server.close();
  }
} finally {
  await browser.close();
}
