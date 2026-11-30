import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { chromium } from "playwright";

const engine = new URL(import.meta.resolve("@pressjet/wasm"));
const sdk = new URL("../", engine);
const worker = await readFile(new URL("examples/worker.mjs", sdk), "utf8");
const routes = new Map([
  ["/", ["text/html", await readFile(new URL("examples/index.html", sdk))]],
  ["/worker.js", ["text/javascript", worker.replace('"@pressjet/wasm"', '"./renderer.js"')]],
  ["/preview.js", ["text/javascript", await readFile(new URL("preview.js", sdk))]],
  ["/renderer.js", ["text/javascript", await readFile(engine)]],
  ["/pressjet.wasm", ["application/wasm", await readFile(new URL(import.meta.resolve("@pressjet/wasm/engine.wasm")))]],
]);
let wasmReady;
const server = createServer(async (request, response) => {
  const route = routes.get(request.url);
  if (!route) return response.writeHead(404).end();
  if (request.url === "/pressjet.wasm") await wasmReady;
  response.writeHead(200, { "content-type": route[0] }).end(route[1]);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
try {
  const channels = process.argv.slice(2);
  for (const channel of channels.length ? channels : ["chromium", "msedge"]) {
    const browser = await chromium.launch({
      channel: channel === "chromium" ? undefined : channel,
      executablePath: process.env.PRESSJET_TEST_BROWSER,
    });
    let releaseWasm;
    wasmReady = new Promise((resolve) => { releaseWasm = resolve; });
    try {
      const page = await browser.newPage({ acceptDownloads: true });
      const errors = [];
      page.on("pageerror", (error) => errors.push(error.message));
      await page.goto("http://127.0.0.1:" + server.address().port);
      const status = page.getByRole("status");
      await page.getByRole("button", { name: "Generate invoice" }).press("Enter");
      await status.filter({ hasText: "Generating" }).waitFor();
      // The first request must complete even when it arrives before the WASM response.
      releaseWasm();
      await page.waitForFunction(() => !["", "Generating"].includes(document.querySelector("output").textContent));
      assert.equal(await status.textContent(), "Invoice ready");
      const download = page.getByRole("link", { name: "Download PDF" });
      assert.equal(await download.getAttribute("href"), await page.getByTitle("PDF preview").getAttribute("src"));
      const exported = page.waitForEvent("download");
      await download.click();
      const document = await (await exported).path();
      assert.match(execFileSync("pdftotext", [document, "-"], { encoding: "utf8" }), /Invoice 42/);
      assert.deepEqual(errors, []);

      const results = await page.evaluate(async () => {
        const { mountPreview } = await import("/preview.js");
        const element = document.createElement("div");
        document.body.append(element);
        const promises = new Map();
        const committed = [];
        const preview = mountPreview(element, (input) => new Promise((resolve, reject) => {
          promises.set(input, { resolve, reject });
        }), { onResult: (result) => committed.push(result.error ? "error" : result.revision) });
        const first = preview.update("first");
        const second = preview.update("second");
        const fakePdf = { pdf: new Uint8Array([37, 80, 68, 70, 45]) };
        promises.get("second").resolve(fakePdf);
        await second;
        const link = element.querySelector("a");
        const displayed = link.href;
        promises.get("first").resolve(fakePdf);
        await first;
        const failing = preview.update("invalid");
        promises.get("invalid").reject(new Error("invalid"));
        await failing;
        const retained = !link.hidden && link.href === displayed && element.querySelector("iframe").src === displayed;
        const next = preview.update("next");
        promises.get("next").resolve(fakePdf);
        await next;
        const revoked = await fetch(displayed).then(() => false, () => true);
        const newest = link.href;
        preview.dispose();
        const disposed = await fetch(newest).then(() => false, () => true);
        return { committed, retained, revoked, disposed, detached: !element.children.length };
      });
      assert.deepEqual(results, {
        committed: [2, "error", 4], retained: true, revoked: true, disposed: true, detached: true,
      });
      console.log(`${channel} ${browser.version()}: worker PDF, keyboard, download and revision checks passed`);
    } finally {
      releaseWasm();
      await browser.close();
    }
  }
} finally {
  await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
}
