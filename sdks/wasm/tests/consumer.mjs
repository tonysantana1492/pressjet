import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { createRenderer } from "@pressjet/wasm";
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

// The workflow copies these two fixtures next to this file.
const invoice = JSON.parse(readFileSync(new URL("invoice.document.json", import.meta.url), "utf8"));
const golden = JSON.parse(readFileSync(new URL("invoice.inspection.json", import.meta.url), "utf8"));
const plainInvoice = await renderer.renderDocument(invoice);
const inspectedInvoice = await renderer.renderDocument(invoice, { inspect: true });
assert.equal("inspection" in plainInvoice, false);
const { timings, ...untimed } = inspectedInvoice.inspection;
assert.ok(timings.totalMs >= 0 && timings.phases.some(({ name }) => name === "layout"));
assert.deepEqual(untimed, golden);
assert.deepEqual(inspectedInvoice.pdf, plainInvoice.pdf);
assert.deepEqual(inspectedInvoice.diagnostics, plainInvoice.diagnostics);
const firstPage = await renderer.renderDocument(invoice, { inspect: true, pages: { from: 1, to: 1 } });
assert.deepEqual(firstPage.inspection.pages.map(({ number }) => number), [1]);
await assert.rejects(renderer.renderDocument(invoice, { pages: { from: 1, to: 1 } }), TypeError);
await assert.rejects(renderer.renderDocument(invoice, { inspect: true, pages: { from: 2, to: 1 } }), /inspectPages/);
console.log("The inspection of a document matched the native golden report");

const sectioned = "<section>\n  <h1>Invoice 42</h1>\n  <p>Due on receipt</p>\n</section>";
const plainHtml = await renderer.renderHtml(sectioned, { lang: "en" });
const inspectedHtml = await renderer.renderHtml(sectioned, { lang: "en", inspect: true });
assert.equal("inspection" in plainHtml, false);
assert.ok(Object.values(inspectedHtml.inspection.sources).some(({ tag, line }) => tag === "h1" && line === 2));
assert.equal(inspectedHtml.inspection.timings.phases[0].name, "htmlParse");
assert.deepEqual(inspectedHtml.pdf, plainHtml.pdf);
assert.deepEqual(inspectedHtml.diagnostics, plainHtml.diagnostics);
console.log("The inspection of HTML carried its source lines and the same PDF");
