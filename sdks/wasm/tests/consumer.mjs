import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { createRenderer, inspectionPointer } from "@pressjet/wasm";
import { mountPreview } from "@pressjet/wasm/preview";
import React from "react";
import { Document, Link, Page, StyleSheet, Text, View } from "@react-pdf/renderer";
import { renderPdf as renderReactPdf, toDocument } from "@pressjet/wasm/react-pdf";
import { h as preact } from "preact";
import { compile } from "svelte/compiler";
import { createSSRApp, h } from "vue";

const engine = readFileSync(new URL(import.meta.resolve("@pressjet/wasm/engine.wasm")));
const renderer = createRenderer(await WebAssembly.compile(engine));
assert.equal(typeof mountPreview, "function");
const build = new URL("invoice-component.mjs", import.meta.url);
writeFileSync(build, compile(
  "<script>let { number } = $props();</script><p>Invoice {number}</p>",
  { generate: "server" },
).js.code);

const inputs = {
  react: [React.createElement("p", null, "Invoice 42")],
  preact: [preact("p", null, "Invoice 42")],
  vue: [createSSRApp({ render: () => h("p", null, "Invoice 42") })],
  svelte: [(await import(build)).default, { number: 42 }],
};
const text = (pdf) => execFileSync("pdftotext", ["-layout", "-", "-"], { input: pdf }).toString();
const direct = await renderer.renderHtml("<p>Invoice 42</p>");
for (const [name, args] of Object.entries(inputs)) {
  const { renderPdf } = await import("@pressjet/wasm/" + name);
  const result = await renderPdf(renderer, ...args);
  assert.equal(text(result.pdf), text(direct.pdf), name);
  assert.deepEqual(result.diagnostics, direct.diagnostics, name);
  console.log(name, "matched plain HTML");
}
const hReact = React.createElement;
const reactPdfStyles = StyleSheet.create({ label: { fontSize: 16 } });
const Line = ({ label }) => hReact(View, null,
  hReact(Text, { style: [reactPdfStyles.label, { fontWeight: 700 }] }, label));
const reactPdf = hReact(Document, { title: "Dispatch", language: "en" },
  hReact(Page, null,
    hReact(Line, { label: "Dispatch 42" }),
    hReact(Link, { src: "https://example.org" }, "Manual")),
  hReact(Page, { size: "LETTER" }, hReact(Text, null, "Second page")));
const native = await toDocument(reactPdf);
assert.equal(native.children[0].children[0].children[0].properties.style.fontWeight, 700);
const reactPdfResult = await renderReactPdf(renderer, reactPdf);
const pageText = text(reactPdfResult.pdf).trim().split("\f");
assert.equal(pageText.length, 2);
assert.match(pageText[0], /Dispatch 42/);
assert.match(pageText[0], /Manual/);
assert.match(pageText[1], /Second page/);
assert.deepEqual(reactPdfResult.diagnostics, []);
const landscape = await toDocument(hReact(Document, null,
  hReact(Page, { orientation: "landscape" })));
assert.equal(landscape.children[0].properties.size, "A4 landscape");
await assert.rejects(() => toDocument(hReact(Document, null,
  hReact(Page, { size: "A7" }))), /positive page dimensions/);
console.log("react-pdf rendered custom components and two native pages");

const [one, two] = await Promise.all([
  renderer.renderHtml("<p>Project Alpha</p>"),
  renderer.renderHtml("<p>Project Beta</p>"),
]);
assert.match(text(one.pdf), /Project Alpha/);
assert.match(text(two.pdf), /Project Beta/);
assert.doesNotMatch(text(one.pdf), /Project Beta/);
await assert.rejects(renderer.renderDocument({}));
await assert.rejects(renderer.renderHtml("a".repeat(4 * 1024 * 1024)), RangeError);
assert.equal(text((await renderer.renderHtml("<p>Invoice 42</p>")).pdf), text(direct.pdf));
console.log("Concurrent documents, input limit and error recovery passed");

const sdk = new URL("../", import.meta.resolve("@pressjet/wasm"));
const printCss = readFileSync(new URL("examples/print.css", sdk), "utf8");
const withHelpers = await renderer.renderHtml(
  '<p class="pj-keep-next">First</p><p class="pj-keep-together">Kept</p>' +
  '<p class="pj-page-before">Second</p>' +
  '<table><thead class="pj-repeat-head"><tr><th>Header</th></tr></thead>' +
  '<tbody><tr><td>Cell</td></tr></tbody></table>',
  { stylesheets: [printCss] },
);
const withInline = await renderer.renderHtml(
  '<p style="break-after: avoid">First</p><p style="break-inside: avoid">Kept</p>' +
  '<p style="break-before: page">Second</p>' +
  '<table><thead style="display: table-header-group"><tr><th>Header</th></tr></thead>' +
  '<tbody><tr><td>Cell</td></tr></tbody></table>',
);
assert.deepEqual(withHelpers.diagnostics, withInline.diagnostics);
assert.deepEqual(withHelpers.pdf, withInline.pdf);
console.log("Print helpers matched the equivalent inline CSS byte for byte");

// The workflow copies these fixtures next to this file.
const invoice = JSON.parse(readFileSync(new URL("invoice.document.json", import.meta.url), "utf8"));
const golden = JSON.parse(readFileSync(new URL("invoice.inspection.json", import.meta.url), "utf8"));
const plainInvoice = await renderer.renderDocument(invoice);
const inspectedInvoice = await renderer.renderDocument(invoice, { inspect: true });
assert.equal("inspection" in plainInvoice, false);
const { timings, ...untimed } = inspectedInvoice.inspection;
assert.ok(timings.totalMs >= 0 && timings.phases.some(({ name }) => name === "layout"));
assert.deepEqual(untimed, golden);
const invoiceBoxes = inspectedInvoice.inspection.pages.flatMap(({ boxes }) => boxes);
for (const box of invoiceBoxes) {
  const pointed = inspectionPointer(inspectedInvoice.inspection, box.id).split("/").slice(1)
    .reduce((node, key) => node[key], invoice);
  assert.equal(pointed.type, box.kind);
}
assert.deepEqual(inspectedInvoice.pdf, plainInvoice.pdf);
assert.deepEqual(inspectedInvoice.diagnostics, plainInvoice.diagnostics);
const firstPage = await renderer.renderDocument(invoice, { inspect: true, pages: { from: 1, to: 1 } });
assert.deepEqual(firstPage.inspection.pages.map(({ number }) => number), [1]);
await assert.rejects(renderer.renderDocument(invoice, { pages: { from: 1, to: 1 } }), TypeError);
const nullPages = await renderer.renderDocument(invoice, { pages: null });
assert.equal("inspection" in nullPages, false);
const nullPagesInspected = await renderer.renderDocument(invoice, { inspect: true, pages: null });
assert.equal(nullPagesInspected.inspection.pages.length, inspectedInvoice.inspection.pages.length);
assert.equal("inspection" in (await renderer.renderHtml("<p>x</p>", { pages: null })), false);
assert.ok("inspection" in (await renderer.renderHtml("<p>x</p>", { inspect: true, pages: null })));
for (const pages of [{ from: 2, to: 1 }, { from: 0, to: 1 }, { from: 1 }, { from: 1.5, to: 2 }, [1, 2], 3]) {
  await assert.rejects(renderer.renderDocument(invoice, { inspect: true, pages }),
    (error) => error instanceof RangeError && /pages/.test(error.message) && !/inspectPages/.test(error.message));
}
console.log("The inspection of a document matched the native golden report");

const sectioned = "<section>\n  <h1>Invoice 42</h1>\n  <p>Due on receipt</p>\n</section>";
const plainHtml = await renderer.renderHtml(sectioned, { lang: "en" });
const inspectedHtml = await renderer.renderHtml(sectioned, { lang: "en", inspect: true });
assert.equal("inspection" in plainHtml, false);
assert.ok(Object.values(inspectedHtml.inspection.nodes).some(({ tag, line }) => tag === "h1" && line === 2));
// Each box's parent links spell a pointer to a node of the box's kind in the compiled layout.
const heading = Object.entries(inspectedHtml.inspection.nodes).find(([, { tag }]) => tag === "h1");
assert.match(inspectionPointer(inspectedHtml.inspection, Number(heading[0])), /^(\/children\/\d+){3,}$/);
assert.equal(inspectionPointer(inspectedHtml.inspection, 0), "");
assert.throws(() => inspectionPointer(inspectedHtml.inspection, 1e9), RangeError);
// A node below the document without an index has no pointer, rather than the first child's.
assert.throws(() => inspectionPointer({ nodes: { 0: {}, 1: { parent: 0 } } }, 1), RangeError);
assert.equal("sources" in inspectedHtml.inspection, false);
assert.equal(inspectedHtml.inspection.timings.phases[0].name, "htmlParse");
assert.deepEqual(inspectedHtml.pdf, plainHtml.pdf);
assert.deepEqual(inspectedHtml.diagnostics, plainHtml.diagnostics);
console.log("The inspection of HTML carried its source lines and the same PDF");

// `pressjet inspect statement.html --json-report` wrote this golden report: the same HTML inspected
// here gives the same report, with errors first in `inspection.diagnostics`.
const statement = readFileSync(new URL("statement.html", import.meta.url), "utf8");
const statementGolden = JSON.parse(readFileSync(new URL("statement.inspection.json", import.meta.url), "utf8"));
const inspectedStatement = await renderer.renderHtml(statement, { inspect: true });
const { timings: statementTimings, ...untimedStatement } = inspectedStatement.inspection;
assert.ok(statementTimings.phases.some(({ name }) => name === "check"));
assert.deepEqual(untimedStatement, statementGolden);
assert.ok(inspectedStatement.diagnostics.length > 0);
assert.deepEqual(
  inspectedStatement.inspection.diagnostics.map(({ severity }) => severity),
  ["error", "warning", "warning"],
);
assert.deepEqual(
  inspectedStatement.inspection.diagnostics.filter(({ code }) => code === "ignored_css"),
  inspectedStatement.diagnostics,
);
console.log("The inspection of HTML matched the command line's golden report");

const nullHtml = await renderer.renderHtml("<p>Invoice 42</p>", null);
assert.equal("inspection" in nullHtml, false);
assert.deepEqual(nullHtml.pdf, direct.pdf);
const nullDocument = await renderer.renderDocument(invoice, null);
assert.equal("inspection" in nullDocument, false);
assert.deepEqual(nullDocument.pdf, plainInvoice.pdf);
console.log("Renders with null options kept their earlier result");

// The guest writes the report in one piece: the WASI shim copies its whole file on every write.
const rows = Array.from({ length: 3000 }, (_, index) =>
  ({ type: "text", properties: { style: { fontSize: 8 } }, children: [`Row ${index}`] }));
const long = { type: "document", properties: {}, children: [{ type: "page", properties: {}, children: rows }] };
const started = performance.now();
const longReport = await renderer.renderDocument(long, { inspect: true });
const elapsed = performance.now() - started;
const reportBytes = JSON.stringify(longReport.inspection).length;
assert.ok(reportBytes >= 300_000, `report of ${reportBytes} bytes`);
assert.ok(elapsed < 5000, `a report of ${reportBytes} bytes took ${Math.round(elapsed)} ms`);
console.log(`A report of ${reportBytes} bytes took ${Math.round(elapsed)} ms`);

// A reactor without the inspection marker reads flag 2 as HTML: the renderer refuses instead.
const withoutMarker = new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
  0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f,
  0x03, 0x02, 0x01, 0x00,
  0x07, 0x13, 0x01, 0x0f, ...new TextEncoder().encode("pressjet_render"), 0x00, 0x00,
  0x0a, 0x06, 0x01, 0x04, 0x00, 0x20, 0x00, 0x0b,
]);
const older = createRenderer(await WebAssembly.compile(withoutMarker));
await assert.rejects(older.renderHtml("<p>x</p>", { inspect: true }), /cannot inspect a render/);
await assert.rejects(older.renderDocument(invoice, { inspect: true }), /cannot inspect a render/);
console.log("An engine module without the inspection marker refuses to inspect");
