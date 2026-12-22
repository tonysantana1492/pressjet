// Stall the JS host. The compressed reactor must already be in flight,
// including on concurrent first calls, and the printer must stay idle.
import { chromium } from "playwright-core";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import assert from "node:assert/strict";

const requests = [];
let resume, stalled, downloading;
const binary = new Promise(done => { downloading = done; });
const blocked = new Promise(done => { stalled = done; });
let startPrinter, holdLoader, resumePrinter;
const engine = new Promise(done => { startPrinter = done; });
const loader = new Promise(done => { holdLoader = done; });
const server = createServer((req,res) => {
  if (req.url === "/") return res.writeHead(200, {"content-type":"text/html"})
    .end('<script type="importmap">{"imports":{"#reader":"/web.js"}}</script>');
  if (!/^\/[\w.-]+\.(js|pjz)$/.test(req.url)) return res.writeHead(404).end();
  requests.push(req.url);
  if (req.url === "/editor.wasm.pjz") downloading();
  const serve = () => res.writeHead(200, {"content-type":req.url.endsWith(".js")
    ? "text/javascript" : "application/octet-stream"}).end(readFileSync(resolve(process.argv[2],req.url.slice(1))));
  if (req.url === "/engine.wasm.pjz") startPrinter();
  if (req.url === "/load.js") {
    resumePrinter = serve;
    holdLoader();
    return;
  }
  if (/^\/(edit|editor-runtime)\.js$/.test(req.url)) {
    resume = serve;
    stalled();
  } else serve();
});
await new Promise(done => server.listen(0,"127.0.0.1",done));
const browser = await chromium.launch({executablePath:process.env.PRESSJET_TEST_BROWSER});
try {
  const page = await browser.newPage();
  await page.goto("http://127.0.0.1:"+server.address().port);
  await page.evaluate(async () => { const sdk = await import("/index.js"); window.api = sdk.PressJet; window.printer = sdk.getRenderer; });
  assert.deepEqual(requests, ["/index.js"]);
  await page.evaluate(data => {
    window.jobs = Promise.all([1,2].map(async () => {
      const pdf = await api.open(new Uint8Array(data));
      return (await pdf.inspect()).pages.length;
    }));
  }, Array.from(readFileSync(process.argv[3])));
  await Promise.race([Promise.all([blocked, binary]), page.waitForTimeout(3000)]);
  assert.ok(resume, "Expected a separate editor host");
  assert.equal(requests.filter(p => p.endsWith(".pjz")).length,1);
  assert.ok(requests.includes("/editor.wasm.pjz"));
  resume();
  assert.deepEqual(await page.evaluate(() => jobs), [2,2]);
  assert.equal(requests.filter(p => p.endsWith(".pjz")).length,1);
  await page.evaluate(() => {
    window.rich = window.printer().then(() => true);
  });
  await Promise.race([Promise.all([engine, loader]), page.waitForTimeout(3000)]);
  assert.ok(resumePrinter);
  assert.equal(requests.filter(p => p === "/engine.wasm.pjz").length, 1);
  resumePrinter();
  assert.ok(await page.evaluate(() => window.rich));
  console.log("Editor and printer downloads overlap their hosts and stay lazy");
} finally {
  await browser.close();
  server.close();
}
