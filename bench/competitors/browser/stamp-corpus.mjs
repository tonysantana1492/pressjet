// Compare standard-font stamps with pdf-lib on the six producers' documents.
import {PDFDocument} from "pdf-lib";
import {execFileSync} from "node:child_process";
import {readFileSync,readdirSync} from "node:fs";
import {resolve} from "node:path";
import {pathToFileURL} from "node:url";
import assert from "node:assert/strict";

const {editPdf}=await import(pathToFileURL(resolve(process.argv[2],"edit.js")));
const previous=process.env.PREVIOUS_EDITOR
  ? await import(pathToFileURL(resolve(process.env.PREVIOUS_EDITOR,"edit.js")))
  : null;
const root=process.argv[3]||"results/final";
const files=readdirSync(root).filter(f=>f.endsWith(".pdf"));
assert.equal(files.length,24);
const pixels=input=>execFileSync("pdftoppm",["-singlefile","-r","144","-"],{input,maxBuffer:24<<20});
const words=input=>execFileSync("pdftotext",["-layout","-","-"],{input});
let smaller=0,total=0,reference=0;
for(const file of files){
  const pdf=readFileSync(resolve(root,file));
  const pos={x:36,y:24,size:12};
  const doc=await PDFDocument.load(pdf,{updateMetadata:false});
  doc.getPage(0).drawText("Reviewed",pos);
  const baseline=await doc.save({updateFieldAppearances:false});
  const edited=await editPdf(pdf,{drawText:[{page:1,...pos,text:"Reviewed"}]});
  assert.ok(words(edited).equals(words(baseline)),file+" text");
  assert.ok(pixels(edited).equals(pixels(baseline)),file+" raster");
  if(previous){
    const options={marks:[{pages:[1],x:24,y:36,width:220,height:30,
      content:{type:"text",properties:{style:{fontSize:14}},children:["Revisión • 123"]}}]};
    const before=await previous.editPdf(pdf,options);
    const after=await editPdf(pdf,options);
    assert.ok(words(after).equals(words(before)),file+" embedded text");
    assert.ok(pixels(after).equals(pixels(before)),file+" embedded raster");
    console.log("Embedded",file,before.length,after.length);
  }
  if(edited.length<baseline.length)smaller++;
  total+=edited.length;
  reference+=baseline.length;
  console.log(file,edited.length,baseline.length);
}
console.log({smaller,total,reference});

// Verify the alternative embedded-font benchmark using the same font bytes.
const {default:fontkit}=await import("@pdf-lib/fontkit");
const {gunzipSync}=await import("node:zlib");
const face=gunzipSync(readFileSync(resolve(process.argv[2],"fonts/LiberationSans-Regular.ttf.pjz")));
const src=readFileSync("results/edit/source.pdf");
const doc=await PDFDocument.load(src,{updateMetadata:false});
doc.registerFontkit(fontkit);
const font=await doc.embedFont(face,{subset:true});
doc.getPage(1).drawText("Reviewed",{x:79.65332,y:645.8,size:12,font});
const ref=await doc.save({updateFieldAppearances:false});
const stamped=await editPdf(src,{marks:[{pages:[2],x:36,y:130,width:140,height:24,
  content:{type:"text",properties:{style:{fontSize:12}},children:["Reviewed"]}}]});
const raster=input=>execFileSync("pdftoppm",["-r","144","-"],{input,maxBuffer:32<<20});
assert.ok(raster(ref).equals(raster(stamped)),"Embedded stamp differs");
assert.ok(words(ref).equals(words(stamped)),"Embedded stamp text differs");
assert.ok(stamped.length <= 7800,"Two-page embedded stamp exceeds its size budget");
console.log("Embedded font pixels identical",stamped.length,ref.length);
