import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { expandVisualTemplate, makePage, makeTemplate, parseFile, readTemplate, tableFromText, templateOrigin } from "../../web/template-builder/model.mjs";

import { readRecords } from "../../web/template-builder/records.mjs";

const recordSet = {
  kind: "pressjet-preview-records", version: 1, selected: 1,
  records: [{ name: "Default", json: "{}" }, { name: "Large", json: '{"id":9007199254740999}' }],
};
assert.deepEqual(readRecords(JSON.stringify(recordSet)), { records: recordSet.records, selected: 1 });
assert.throws(() => readRecords(JSON.stringify({ ...recordSet, selected: 2 })), /records file/);
assert.throws(() => readRecords(JSON.stringify({ ...recordSet, records: [null, null] })), /Invalid preview record/);
assert.throws(() => readRecords(JSON.stringify({ ...recordSet, records: Array(2).fill(recordSet.records[0]) })), /unique/);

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

// A conditional can disappear and a repeating block can emit several layout nodes.
const originsTemplate = makeTemplate();
originsTemplate.root[2].splice(2, Infinity,
  ["when", "skip", ["text", {}, "Hidden"]],
  ["each", "rows", ["view", {},
    ["each", "items", ["text", {}, ["field", "name"]]],
    ["field", { kind: "text", name: "note", label: "Note", visibleLabel: true }],
  ]],
);
const originData = { skip: false, rows: [{ items: [{ name: "A" }] }, { items: [{ name: "B" }, { name: "C" }] }] };
const origins = new WeakMap();
const originLayout = expandVisualTemplate(originsTemplate, originData, { origins });
assert.deepEqual(originLayout, expandVisualTemplate(originsTemplate, originData));
assert.deepEqual(templateOrigin(originLayout, origins, "/children/0"), { pageIndex: 0, blockIndex: -1, dataPath: [] });
assert.deepEqual(templateOrigin(originLayout, origins, "/children/0/children/1/children/1/children/0"),
  { pageIndex: 0, blockIndex: 1, dataPath: ["rows", 1, "items", 1] });
assert.deepEqual(templateOrigin(originLayout, origins, "/children/0/children/1/children/2/children/0"),
  { pageIndex: 0, blockIndex: 1, dataPath: ["rows", 1] });
assert.equal(templateOrigin(originLayout, origins, ""), undefined);

// Public examples use the compact v1 envelope. The editor still saves its own format.
const readExample = async (name) => JSON.parse(await readFile(new URL("../../docs/examples/files/" + name, import.meta.url)));
const publicTemplate = await readExample("shipping-labels.template.json");
const publicData = await readExample("shipping-labels.data.json");
const labels = expandVisualTemplate(publicTemplate, publicData);
assert.equal(labels.children.length, 2);
assert.equal(labels.children[0].properties.size, "105mm 148mm");
assert.equal(labels.children[0].children[1].children[0], "BOX 41");
assert.equal(labels.children[1].children[1].children[0], "BOX 42");
assert.throws(() => readTemplate({ ...publicTemplate, version: 2 }), /version 1/);

const runtime = new URL("../../web/assets/runtime/", import.meta.url);
const { createRenderer } = await import(new URL("renderer.js", runtime));
const wasm = await readFile(new URL("pressjet.wasm", runtime));
const renderer = createRenderer(await WebAssembly.compile(wasm));
const { pdf } = await renderer.renderDocument(layout);
assert.deepEqual(await renderer.inspectMergeInput(pdf), { pages: 2, hasForm: true });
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


const { comparePageText } = await import("../../web/template-builder/compare-model.mjs");
const repaginated = comparePageText(
  ["Invoice total 30", "Chair Desk", "Terms"],
  ["Invoice total 30 Lamp", "Chair", "Desk", "Terms"],
);
assert.deepEqual(repaginated.changes, [{ before: "", after: "Lamp", beforePages: [], afterPages: [1] }]);
assert.deepEqual(repaginated.pairs.at(-1), { before: 3, after: 4 });
assert.deepEqual(comparePageText(["Name Ana, email A"], ["Name Bea, email B"]).changes.map(change => change.after), ["Bea,", "B"]);
assert.equal(comparePageText([""], [""]).textAvailable, false);
assert.throws(() => comparePageText(Array(201).fill(""), [""]), /200 pages/);
