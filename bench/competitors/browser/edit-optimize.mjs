// Compare full rewrites with and without resource sharing.
import { PDFDocument } from "pdf-lib";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const {editPdf, readForm}=await import(pathToFileURL(resolve(process.argv[2],"edit.js")));
const raster=input=>execFileSync("pdftoppm",["-r","144","-"],{input,maxBuffer:32<<20});
const png=execFileSync("python3",["-c",`from PIL import Image
import sys
Image.linear_gradient("L").convert("RGB").save(sys.stdout.buffer,"PNG")`]);
const doc=await PDFDocument.create();
const page=doc.addPage([612,792]);
for(let i=0;i<6;i++){
  const image=await doc.embedPng(png);
  page.drawImage(image,{x:32+90*i,y:330,width:80,height:80});
}
const copies=await doc.save({useObjectStreams:false});
const optimized=await editPdf(copies,{optimize:true});
assert.ok(optimized.length<copies.length);
assert.ok(raster(copies).equals(raster(optimized)));
const count=pdf=>execFileSync("pdfimages",["-list","-"],{input:pdf}).toString().trim().split("\n").slice(2).map(r=>r.trim().split(/\s+/)[10]);
assert.equal(new Set(count(optimized)).size,1);
assert.equal(new Set(count(copies)).size,6);
console.log("Repeated images",copies.length,optimized.length);
const src=readFileSync("results/edit/source.pdf");
const values={person:"José García",consent:true};
const label={page:2,x:36,y:647,size:12,text:"Reviewed"};
for(const [name,options] of Object.entries({
  fill:{values},
  combined:{values,flatten:true,marks:[{pages:[2],x:36,y:130,width:140,height:24,
    content:{type:"text",properties:{style:{fontSize:12}},children:["Reviewed"]}}]},
  standard:{values,flatten:true,drawText:[label]}
})){
  const original=await editPdf(src,options);
  const smaller=await editPdf(src,{...options,optimize:true});
  assert.ok(raster(original).equals(raster(smaller)),name);
  assert.deepEqual(await readForm(smaller),await readForm(original));
  console.log(name,original.length,smaller.length);
}
