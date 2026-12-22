// Compare complete files, including every page and the interactive fields.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
import {pathToFileURL} from "node:url";

const load = async dir => (await import(pathToFileURL(resolve(dir, "index.js")))).PressJet;
const before = await load(process.argv[2]);
const after = await load(process.argv[3]);
const short = readFileSync("results/edit/source.pdf");
const long = readFileSync("results/final/chrome-long.pdf");
const stamp = {drawText:[{page:2,x:36,y:647,size:12,text:"Reviewed"}]};
const mark = text => ({marks:[{pages:[2],x:36,y:130,width:140,height:24,
  content:{type:"text",properties:{style:{fontSize:12}},children:[text]}}]});
const values = {person:"José García",consent:true};
const cases = [[short, stamp], [long, stamp], [short, {values}], [short, mark("Reviewed")],
  ...Array.from({length:31}, (_,i) => [short, mark("Reviewed "+i)])];
async function run(api, bytes, edits) {
  const pdf = await api.open(bytes);
  return edits.values ? pdf.fillForm(edits.values).save() : pdf.save(edits);
}
for (const [i,[bytes, edits]] of cases.entries()) {
  const reference = await run(before, bytes, edits);
  assert.deepEqual(await run(after, bytes, edits), reference, "snapshot " + i);
  assert.deepEqual(await after.edit(bytes, edits), reference, "one-shot " + i);
}
console.log(cases.length, "byte-identical editor outputs through both API paths");
