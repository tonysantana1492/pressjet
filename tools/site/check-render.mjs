// Exercise the same WASI worker and documents used by the site.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { prepareInvoiceData } from "../../web/assets/invoice-data.js";

const readAsset = async (name) =>
  JSON.parse(
    await readFile(new URL("../../web/assets/" + name, import.meta.url)),
  );

globalThis.self = globalThis;
globalThis.fetch = async (url) =>
  new Response(await readFile(url), {
    headers: { "Content-Type": "application/wasm" },
  });
await import("../../web/assets/render-worker.js");

async function render(input, count) {
  let response;
  globalThis.postMessage = (message) => {
    response = message;
  };
  await self.onmessage({ data: input });
  assert.equal(response.error, undefined);
  const pdf = Buffer.from(response.pdf).toString("latin1");
  assert(pdf.startsWith("%PDF-"));
  assert.match(pdf, new RegExp("/Count\\s+" + count + "\\b"));
  return pdf;
}

const examples = await readAsset("examples.json");
const invoice = examples.find((example) => example.kind === "invoice");
const logo = await readAsset("invoice-batch-mark.json");
for (const pages of [1, 200]) {
  const pdf = await render(
    { invoiceBatch: { pages, sample: invoice, logo } },
    pages,
  );
  assert.match(pdf, /\/Subtype\s*\/Image\b/);
}
invoice.input.lines[0].quantity += 1;
const data = prepareInvoiceData(invoice.input);
assert.equal(data.balance, "$2,638.69");
await render({ template: invoice.template, data }, 1);
const printedHtml = await render({
  html: '<style>@page { size: A5 } .next { break-before: page }</style><h1>Invoice</h1><p class="next">Terms</p>',
}, 2);
assert.match(printedHtml, /\/MediaBox\s*\[0(?:\.0)? 0(?:\.0)? 419\.\d+ 595\.\d+\]/);

// Render the same sample offered by the paged-media Playground.
const pagedMedia = await readFile(new URL("../../web/assets/samples/paged-media.html.txt", import.meta.url), "utf8");
const fieldGuide = await render({ html: pagedMedia }, 3);
assert.match(fieldGuide, /\/MediaBox\s*\[0(?:\.0)? 0(?:\.0)? 360(?:\.0)? 400(?:\.0)?\]/);
assert.match(fieldGuide, /\/MediaBox\s*\[0(?:\.0)? 0(?:\.0)? 480(?:\.0)? 300(?:\.0)?\]/);
const extendedGuide = pagedMedia.replace('<section class="appendix">', `
  <section class="chapter"><h1>Maintenance</h1><p>Inspect the cable.</p></section>
  <section class="appendix">`);
await render({ html: extendedGuide }, 4);

// The homepage accepts HTML files above the old 2 MiB worker limit.
await render({ html: `<!--${" ".repeat(2_550_000)}--><h1>Large HTML file</h1>` }, 1);
let oversized;
globalThis.postMessage = (message) => { oversized = message; };
await self.onmessage({ data: { html: " ".repeat(4 * 1024 * 1024) } });
assert.match(oversized.error, /^Render input exceeds 4194304 bytes$/);
await render({ html: "<p>Next proof</p>" }, 1);

console.log(
  "The browser engine rendered the edited invoice and the invoice batch at 1 and 200 pages.",
);

// The playground asks for inspection on the same request that produces the download.
const inspectionSample = `<style>
@page { size: A5 }
p { unknown-property: 1; }
.next { break-before: page; width: 1500pt; }
</style>
<h1>Invoice</h1>
<p class="next">Terms</p>`;
let inspected;
globalThis.postMessage = (message) => { inspected = message; };
await self.onmessage({ data: { html: inspectionSample, inspect: true } });
assert.equal(inspected.error, undefined);
assert.deepEqual(inspected.inspection.pages.map(({ number }) => number), [1, 2]);
assert.equal(inspected.inspection.diagnostics.filter(({ code }) => code === "ignored_css").length, 1);
assert(inspected.inspection.diagnostics.some(({ code, page }) => code === "outside_page" && page === 2));
assert(Object.values(inspected.inspection.nodes).some(({ line, tag }) => line === 7 && tag === "p"));
const plainPdf = await render({ html: inspectionSample }, 2);
assert.equal(Buffer.from(inspected.pdf).toString("latin1"), plainPdf);

const { createRenderer } = await import("../../web/assets/runtime/renderer.js");
const engine = await WebAssembly.compile(await readFile(new URL("../../web/assets/runtime/pressjet.wasm", import.meta.url)));
const renderer = createRenderer(engine);
const html = await renderer.renderHtml("<style>p { unknown-property: 1 }</style><p>SDK invoice</p>");
assert.match(Buffer.from(html.pdf).toString("latin1"), /^%PDF-/);
assert(html.diagnostics.some(({ code }) => code === "ignored_css"));
await assert.rejects(() => renderer.renderHtml('<img src="missing.png">'), /missing_resource/);

// Interleaved callers must get independent bytes and diagnostics, including when a
// preceding request retires the shared reactor. Keep an earlier result alive and verify it.
const first = await renderer.renderHtml("<p>Crédito € 12,50</p>");
const snapshot = Buffer.from(first.pdf);
const next = "<p>Factura de otro cliente £ 23.45</p>";
const expected = await createRenderer(engine).renderHtml(next);
const [bad, good, repeat] = await Promise.allSettled([
  renderer.renderHtml('<img src="missing.png">'),
  renderer.renderHtml(next),
  renderer.renderHtml("<p>Crédito € 12,50</p>"),
]);
assert.equal(bad.status, "rejected");
assert.match(bad.reason.message, /missing_resource/);
assert.deepEqual(good.value, expected);
assert.deepEqual(repeat.value, first);
assert.deepEqual(Buffer.from(first.pdf), snapshot);
assert.deepEqual(first.diagnostics, []);
const custom = "<p style='font-family:InvoiceBrand'>Importe € 12,50</p>";
const font = await readFile(new URL("../../crates/pressjet-engine/fonts/Archivo_400Regular.ttf", import.meta.url));
await renderer.renderHtml(custom, { fonts: [{ family: "InvoiceBrand", src: font.toString("base64") }] });
await assert.rejects(() => renderer.renderHtml(custom), /font_substituted/);

// A fresh instance per small PDF was the main warm-latency regression.
const instantiate = WebAssembly.instantiate;
let instances = 0;
WebAssembly.instantiate = (...args) => {
  instances++;
  return instantiate(...args);
};
try {
  const shared = createRenderer(engine);
  await Promise.all([shared.renderHtml("<p>One</p>"), shared.renderHtml("<p>Two</p>")]);
  assert.equal(instances, 1);
  await assert.rejects(() => shared.renderHtml('<img src="missing.png">'), /missing_resource/);
  await shared.renderHtml("<p>Recovered</p>");
  assert.equal(instances, 2);
} finally {
  WebAssembly.instantiate = instantiate;
}


// The packet builder uses the same site worker and the native merge implementation.
globalThis.postMessage = (message) => { inspected = message; };
const cover = (await renderer.renderHtml("<p>Packet cover</p>")).pdf;
const attachment = (await renderer.renderHtml(
  '<p>Attachment</p><p style="break-before:page">Attachment continued</p>',
)).pdf;
assert.deepEqual(await renderer.inspectMergeInput(cover), { pages: 1, hasForm: false });
assert.deepEqual(await renderer.inspectMergeInput(attachment), { pages: 2, hasForm: false });
await self.onmessage({ data: { mergeInput: cover } });
assert.deepEqual(inspected.input, { pages: 1, hasForm: false });
await self.onmessage({ data: { mergePdfs: [attachment, cover] } });
const merged = await renderer.mergePdfs([attachment, cover]);
assert.deepEqual(inspected.pdf, merged);
assert.equal((await renderer.inspectMergeInput(merged)).pages, 3);
assert.notDeepEqual(await renderer.mergePdfs([cover, attachment]), merged);

const signed = await readFile(new URL("../../web/blog/samples/signed-invoice.pdf", import.meta.url));
await assert.rejects(() => renderer.inspectMergeInput(signed), /unsigned PDFs/);
await assert.rejects(() => renderer.mergePdfs([cover, signed]), /unsigned PDFs/);
const encrypted = await readFile(new URL("../../spec/fixtures/stamp/empty-password.pdf", import.meta.url));
await assert.rejects(() => renderer.inspectMergeInput(encrypted), /Encrypted PDFs/);
await assert.rejects(() => renderer.mergePdfs([cover, encrypted]), /Encrypted PDFs/);
await assert.rejects(() => renderer.inspectMergeInput(new Uint8Array([0])), /Invalid PDF/);
await assert.rejects(() => renderer.mergePdfs([]), /at least|between 1/);
await assert.rejects(() => renderer.mergePdfs([new Uint8Array(16 * 1024 * 1024 + 1)]), /16 MiB/);
console.log("The packet worker validates source documents and merges them in order.");


const selectedPages = [{document: 2, page: 2, turns: 1}, {document: 1, page: 1}, {document: 2, page: 2}];
const assembled = await renderer.assemblePages([cover, attachment], selectedPages);
assert.equal((await renderer.inspectMergeInput(assembled)).pages, 3);
assert.match(Buffer.from(assembled).toString("latin1"), /\/Rotate\s+90\b/);
await self.onmessage({ data: { assemblePages: {pdfs: [cover, attachment], selection: selectedPages} } });
assert.deepEqual(inspected.pdf, assembled);
await assert.rejects(() => renderer.assemblePages([cover], [{document: 1, page: 2}]), /outside its source/);
await assert.rejects(() => renderer.assemblePages([signed], [{document: 1, page: 1}]), /unsigned PDFs/);

const sensitive = await renderer.renderHtml("<p>Private account number</p>");
const redactionRequest = {
  source: sensitive.pdf,
  rectangles: [{page: 1, x: 0, y: 0, width: .5, height: .3}],
};
const masked = await render({ visualRedaction: redactionRequest }, 1);
assert.match(masked, /\/Subtype\s*\/Image\b/);
assert.doesNotMatch(masked, /\/Font\b/);
globalThis.postMessage = (message) => { inspected = message; };
await self.onmessage({ data: { visualRedaction: { ...redactionRequest, rectangles: [] } } });
assert.match(inspected.error, /redaction rectangle/i);
