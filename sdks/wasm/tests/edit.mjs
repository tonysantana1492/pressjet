import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRenderer } from "../renderer.js";

const module = await WebAssembly.compile(readFileSync(process.argv[2]));
const renderer = createRenderer(module);
const text = input => execFileSync("pdftotext", ["-layout", "-", "-"], {input}).toString();
const node = (type, properties, ...children) => ({ type, properties, children });
const field = (name,kind) => node("field",{name,label:name,kind,style:{width:kind==="text"?180:18,height:22}});
const layout = node("document",{},
  node("page",{style:{padding:36}},node("text",{},"Original"),field("person","text"),field("consent","checkbox")),
  node("page",{},node("text",{},"Second")));
const {pdf} = await renderer.renderDocument(layout);
const copy = pdf.slice();
const values = {person:"José García",consent:true};
const marks = [{pages:[2],x:60,y:120,width:140,height:32,content:node("text",{},"Reviewed")}];
const filled = await renderer.editPdf(pdf,{values});
assert.deepEqual(await renderer.readForm(filled),values);
assert.deepEqual(await renderer.readForm(await renderer.editPdf(filled,{values:{consent:false}})),{...values,consent:false});
const flattened = await renderer.editPdf(filled,{flatten:true});
assert.match(text(flattened),/José García/);
assert.deepEqual(await renderer.readForm(flattened),{});
const marked = await renderer.editPdf(filled,{marks:[{...marks[0],pages:"all"}]});
assert.deepEqual(await renderer.readForm(marked),values);
assert.equal(text(marked).match(/Reviewed/g)?.length,2);
const result = await renderer.editPdf(pdf,{values,flatten:true,marks});
assert.deepEqual(await renderer.readForm(result),{});
const [first,second] = text(result).split("\f");
assert.match(first,/Original/);
assert.match(first,/José García/);
assert.doesNotMatch(first,/Reviewed/);
assert.match(second,/Second/);
assert.match(second,/Reviewed/);
assert.deepEqual(pdf,copy);
await assert.rejects(renderer.editPdf(pdf,{values:{unknown:true}}),/Unknown form field/);
await assert.rejects(renderer.editPdf(pdf,{values,marks:[{...marks[0],pages:[3]}]}));
await assert.rejects(renderer.editPdf(pdf,{flatten:"false"}));
await assert.rejects(renderer.editPdf(pdf,{values:{consent:"yes"}}));
await assert.rejects(renderer.editPdf(pdf,{marks:[]}));
await assert.rejects(renderer.editPdf(pdf,{marks:[{...marks[0],pages:[0]}]}));
await assert.rejects(renderer.editPdf(pdf,{typo:true}));
await assert.rejects(renderer.editPdf(pdf,{}));
await assert.rejects(renderer.editPdf(new Uint8Array(1),{marks}));
await assert.rejects(renderer.readForm(new Uint8Array(16*1024*1024+1)),/16 MiB/);
await assert.rejects(createRenderer(module,{maxInputBytes:8}).editPdf(pdf,{marks}),RangeError);
assert.deepEqual(await renderer.readForm(filled),values);
assert.deepEqual(pdf,copy);
console.log("Editing, field values, flattening, page selection, limits and error recovery OK");

const data = Buffer.from([0, 128, 255]);
const revision = await renderer.editPdf(pdf,{
  incremental:true, metadata:{title:"Revisión"},
  annotations:[{type:"note",page:2,rect:[10,10,30,30],text:"Check"}],
  attachments:[{name:"sample.bin",data}],
  replaceText:[{page:1,find:"Original",replace:"Origin"}],
});
assert.deepEqual(revision.subarray(0,pdf.length),pdf);
assert.match(text(revision),/Origin\b/);
assert.doesNotMatch(text(revision),/Original/);
const info = await renderer.inspectPdf(revision);
assert.equal(info.metadata.title,"Revisión");
assert.equal(info.pages[1].annotations.at(-1).text,"Check");
assert.deepEqual(info.attachments,["sample.bin"]);
assert.deepEqual(await renderer.extractAttachment(revision,"sample.bin"),new Uint8Array(data));
await assert.rejects(renderer.editPdf(pdf,{replaceText:[{page:1,find:"missing",replace:"x"}]}));
assert.deepEqual(pdf,copy);
console.log("Replacement, attachment bytes, note and incremental metadata OK");

const label = {page:2,x:36,y:647,size:12,text:"Reviewed (café)"};
const labeled = await renderer.editPdf(pdf,{drawText:[label]});
const labelPages = text(labeled).split("\f");
assert.doesNotMatch(labelPages[0],/Reviewed/);
assert.match(labelPages[1],/Reviewed \(café\)/);
assert.deepEqual(await renderer.readForm(labeled),await renderer.readForm(pdf));
for(const invalid of [{page:0},{text:"東京"},{size:-1},{text:"a\nb"}]){
  await assert.rejects(renderer.editPdf(pdf,{drawText:[{...label,...invalid}]}));
}
const layered = await renderer.editPdf(labeled, {incremental:true,drawText:[
  {...label,page:1,text:"First"},
  {...label,y:600,text:"Middle"},
  {...label,y:570,text:"Last"},
]});
assert.deepEqual(layered.subarray(0,labeled.length),labeled);
const [p1,p2] = text(layered).split("\f");
assert.match(p1,/First/);
assert.match(p2,/Reviewed \(café\)[\s\S]*Middle[\s\S]*Last/);
assert.deepEqual(pdf,copy);
console.log("Standard text stamps, multiple pages and incremental revisions OK");

const outline=[{title:"Start",page:1,children:[{title:"Next",page:2,children:[]}]}];
const xmp='<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/>';
const annotated=await renderer.editPdf(pdf,{bookmarks:outline,xmp,optimize:true,
  annotations:[{page:2,type:"highlight",rect:[30,30,70,46]}]});
const details=await renderer.inspectPdf(annotated);
assert.deepEqual(details.bookmarks,outline);
assert.equal(details.xmp,xmp);
assert.equal(details.pages[1].annotations.at(-1).type,"Highlight");
const optimized=await renderer.editPdf(annotated,{optimize:true});
assert.ok(optimized.length<=annotated.length);
assert.equal(text(optimized),text(annotated));
await assert.rejects(renderer.editPdf(pdf,{bookmarks:[{title:"Oops",page:3}]}));
await assert.rejects(renderer.editPdf(pdf,{optimize:true,incremental:true}));
console.log("Bookmarks, XMP, markup and lossless optimization OK");
