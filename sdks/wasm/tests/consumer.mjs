import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { createRenderer } from "@pressjet/wasm";
import { mountPreview } from "@pressjet/wasm/preview";
import React from "react";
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
