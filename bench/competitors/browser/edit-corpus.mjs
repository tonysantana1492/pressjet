// Run after run.mjs. Verify that stamping the last page keeps all prior text,
// including pages from other producers that use different font encodings.
import { createRenderer } from "../../../sdks/wasm/dist/renderer.js";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";

const root = process.argv[2] || "results";
const binary = readFileSync("../../../sdks/wasm/dist/pressjet.wasm");
const renderer = createRenderer(await WebAssembly.compile(binary));
const text = input => execFileSync("pdftotext", ["-layout", "-", "-"], {input})
  .toString().split("\f").slice(0,-1);
const clean = page => page.trim().replace(/\s+/g, " ");
const mark = {
  x:36, y:750, width:195, height:20,
  content:{type:"text",properties:{style:{fontSize:9}},children:["AUDIT-OK"]},
};
let pages = 0;
const files = readdirSync(root).filter(f => f.endsWith(".pdf"));
assert.equal(files.length, 24);
for (const file of files) {
  const pdf = readFileSync(join(root,file));
  const before = text(pdf);
  const revision = await renderer.editPdf(pdf,{ metadata:{title:"Sample"}, incremental:true });
  assert.ok(pdf.equals(revision.subarray(0,pdf.length)),file);
  assert.equal((await renderer.inspectPdf(revision)).metadata.title,"Sample",file);
  assert.deepEqual(text(revision),before,file);
  assert.match(before[0],/1001/,file);
  const updated = await renderer.editPdf(pdf,{replaceText:[{page:1,find:"1001",replace:"1002"}]});
  assert.deepEqual(text(updated),before.map((p,i)=>i===0?p.replace("1001","1002"):p),file);
  const edited = await renderer.editPdf(pdf,{ marks:[{...mark,pages:[before.length]}] });
  const after = text(edited);
  assert.equal(after.length,before.length,file);
  for (const [i,page] of after.entries()) {
    assert.equal(page.split("AUDIT-OK").length-1, i===after.length-1 ? 1 : 0, file);
    assert.equal(clean(page.replace("AUDIT-OK","")), clean(before[i]), file);
  }
  pages += after.length;
}
console.log(files.length,"PDFs,",pages,"pages, all text preserved and marks on requested pages");
