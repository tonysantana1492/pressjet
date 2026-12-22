// Run from a fresh consumer with only the combined npm archive installed.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { PressJet, renderHtml } from "@pressjet/wasm-browser";
import { editPdf } from "@pressjet/wasm-browser/edit";

const html = "<h1>Printable order</h1>";
const bytes = await PressJet.html(html);
assert.deepEqual(bytes, (await renderHtml(html)).pdf);
const fresh = await PressJet.open(bytes);
assert.deepEqual(await fresh.save(), bytes);
await assert.rejects(PressJet.open(null), TypeError);
await assert.rejects(async () => (await PressJet.open(Uint8Array.of(1))).save());

const source = readFileSync(process.argv[2]);
const input = Buffer.from(source);
const pdf = await PressJet.open(input);
input.fill(0);
assert.equal((await pdf.readForm()).person, "Initial");
const values = { person: "José García", consent: true };
const draft = { ...values };
pdf.fillForm(draft).optimize();
draft.person = "Changed";
const output = await pdf.save();
assert.deepEqual(output, await editPdf(source, { values, optimize: true }));
assert.deepEqual(await (await PressJet.open(output)).readForm(), values);
assert.equal((await pdf.readForm()).person, "Initial");
const titled = await pdf.save({metadata:{title:"Approved"}});
assert.equal((await (await PressJet.open(titled)).inspect()).metadata.title, "Approved");
console.log("Single-install HTML, PDF snapshots, form fill and optimization OK");
assert.deepEqual(await PressJet.edit(source, { values, optimize:true }), output);
const shared = await PressJet.open(source);
const first = shared.fillForm({person:"First"}).save();
const second = shared.fillForm({person:"Second"}).save();
assert.equal((await (await PressJet.open(await first)).readForm()).person, "First");
assert.equal((await (await PressJet.open(await second)).readForm()).person, "Second");

// Reopening the same large view may share a snapshot only while every byte
// matches. Exercise an unaligned Node Buffer, a changed interior byte and a tail byte.
const padded = Buffer.alloc(65540, 32);
const view = padded.subarray(1);
view.set(source);
const original = await PressJet.open(view);
const repeated = await PressJet.open(view);
view[32768] = 10;
const changed = await PressJet.open(view);
view[view.length - 1] = 10;
const tail = await PressJet.open(view);
assert.deepEqual(await original.save(), await repeated.save());
assert.notDeepEqual(await changed.save(), await repeated.save());
assert.equal((await changed.save()).at(-1), 32);
assert.equal((await tail.save()).at(-1), 10);
