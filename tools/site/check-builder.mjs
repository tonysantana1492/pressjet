import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { expandVisualTemplate, makePage, makeTemplate, parseFile, readTemplate, tableFromText } from "../../web/template-builder/model.mjs";

const seed = makeTemplate();
const first = seed.root[2];
first.push(["text", { fixed: true, style: { position: "absolute", top: 10, left: 44, fontSize: 8 } }, "Agreement"]);
first.push(["text", { fixed: true, style: { position: "absolute", bottom: 12, left: 44, fontSize: 8 } }, "Page footer"]);
first.push(["image", { src: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgUAgAAACUAHFmlaBmAAAAAElFTkSuQmCC",
  alt: "Sample blue image", style: { width: 16, height: 16 } }]);
first.push(["text", {}, "Welcome ", ["field", "guest"]]);
first.push(["when", "watermark", ["text", {}, "DRAFT PROOF"]]);
first.push(["each", "rows", ["view", {}, ["text", {}, ["field", "name"]], ["field", {
  kind: "checkbox", label: "Confirmed", name: "confirmed", style: { width: 15, height: 15 },
}]]]);
first.push(tableFromText("Item\tCount\nChair\t2\nDesk\t1"));
first.push(["field", { kind: "signature", label: "Sign here", name: "approval", style: { width: 100, height: 30 } }]);
const second = makePage();
second.push(["text", {}, "Terms"]);
seed.root.push(second);
const data = { guest: "Morgan", watermark: false, rows: [{ name: "Chair" }, { name: "Desk" }] };
const layout = expandVisualTemplate(readTemplate(parseFile(JSON.stringify(seed))), data);
assert.equal(layout.children.length, 2);
const encoded = JSON.stringify(layout);
assert(encoded.includes("Morgan") && !encoded.includes("DRAFT PROOF"));
assert(encoded.includes("confirmed_1") && encoded.includes("confirmed_2"));
assert(JSON.stringify(expandVisualTemplate(seed, { ...data, watermark: true })).includes("DRAFT PROOF"));
assert.throws(() => expandVisualTemplate(seed, { ...data, watermark: "false" }), /boolean/);
assert.throws(() => expandVisualTemplate(seed, { ...data, rows: Array(1001).fill({ name: "A" }) }), /1,000/);
assert.throws(() => expandVisualTemplate(seed, { ...data, rows: Array(10).fill({ name: "a".repeat(600_000) }) }), /4 MiB/);
const legacy = { version: 1, root: ["document", ["page", ["text", ["field", "credit"]]]] };
assert.deepEqual(expandVisualTemplate(legacy, { credit: 24 }).children[0].children[0].children, ["24"]);
assert.throws(() => expandVisualTemplate(legacy, {}), /Missing JSON/);
assert.throws(() => expandVisualTemplate({ version: 1, root: ["document", ["page", ["when", "ok", ["unknown"]]]] }, { ok: false }), /Invalid/);

const runtime = new URL("../../web/assets/runtime/", import.meta.url);
const { createRenderer } = await import(new URL("renderer.js", runtime));
const wasm = await readFile(new URL("pressjet.wasm", runtime));
const renderer = createRenderer(await WebAssembly.compile(wasm));
const { pdf } = await renderer.renderDocument(layout);
const binary = Buffer.from(pdf).toString("latin1");
assert.match(binary, /^%PDF-/);
assert.match(binary, /\/AcroForm\b/);
assert.match(binary, /\/Subtype\s*\/Image\b/);
assert.match(binary, /\/Sig\b/);
assert.match(binary, /\/Count\s+2\b/);

// The site worker follows the same ABI and returns the bytes used for export.
globalThis.self = globalThis;
globalThis.fetch = async (url) => new Response(await readFile(url), { headers: { "Content-Type": "application/wasm" } });
await import("../../web/assets/render-worker.js");
let response;
globalThis.postMessage = (message) => { response = message; };
await self.onmessage({ data: { layout } });
assert.equal(response.error, undefined);
assert.deepEqual(Buffer.from(response.pdf), Buffer.from(pdf));

console.log("Visual templates validate legacy import, conditional and repeated data, forms, limits, and identical WASM preview bytes.");
