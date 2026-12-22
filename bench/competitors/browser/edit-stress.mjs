// Run with --expose-gc. Keep generated inputs outside the working tree.
import assert from "node:assert/strict";
import {resolve} from "node:path";
import {pathToFileURL} from "node:url";
import {PDFDocument,PDFName,StandardFonts} from "pdf-lib";
import {execFileSync} from "node:child_process";
import {randomFillSync} from "node:crypto";
const {editPdf,readForm,inspectPdf}=await import(pathToFileURL(resolve(process.argv[2],"edit.js")));
const out={pages:[],images:[],rssMiB:[]};
const stamp=(page,text)=>({drawText:[{page,x:24,y:36,size:12,text}]});
let small;
for(const count of [1,100,500,1000]){
  const doc=await PDFDocument.create();
  const font=await doc.embedFont(StandardFonts.Helvetica);
  for(let i=1;i<=count;i++) doc.addPage([612,792]).drawText("Sheet "+i,{x:24,y:710,size:12,font});
  const src=await doc.save();
  if(count===1){small=src;continue}
  const start=performance.now();
  const result=await editPdf(src,stamp(count,"Done"));
  const ms=performance.now()-start;
  assert.equal((await inspectPdf(result)).pages.length,count);
  const pages=execFileSync("pdftotext",["-layout","-","-"],{input:result}).toString().split("\f");
  assert.equal(pages.length,count+1);
  for(let n=1;n<=count;n++)assert.equal(pages[n-1].trim().replace(/\s+/g," "),"Sheet "+n+(count===n?" Done":""));
  out.pages.push({count,bytes:result.length,ms});
}
for(const mib of [5,10,16]){
  const doc=await PDFDocument.create();
  const page=doc.addPage([612,792]);
  const width=1024,height=mib*1024-8;
  const data=randomFillSync(new Uint8Array(width*height));
  const ref=doc.context.register(doc.context.stream(data,{Type:"XObject",Subtype:"Image",ColorSpace:"DeviceGray",Width:width,Height:height,BitsPerComponent:8}));
  page.node.set(PDFName.of("Resources"),doc.context.obj({XObject:{Scan:ref}}));
  page.node.set(PDFName.of("Contents"),doc.context.register(doc.context.stream("q 500 0 0 650 30 90 cm /Scan Do Q")));
  const pdf=await doc.save({useObjectStreams:false});
  const src=new Uint8Array(mib*1024*1024).fill(32);
  // Whitespace after the trailer keeps startxref near EOF without moving the xref.
  const cut=Buffer.from(pdf).lastIndexOf("startxref");
  assert.ok(cut>0);
  src.set(pdf.subarray(0,cut));
  src.set(pdf.subarray(cut),src.length-pdf.length+cut);
  const start=performance.now();
  const result=await editPdf(src,stamp(1,"Checked"));
  const ms=performance.now()-start;
  const copy=await PDFDocument.load(result);
  const image=copy.getPage(0).node.Resources().lookup(PDFName.of("XObject")).lookup(PDFName.of("Scan"));
  assert.ok(Buffer.from(data).equals(image.contents));
  assert.match(execFileSync("pdftotext",["-","-"],{input:result}).toString(),/Checked/);
  out.images.push({mib,bytes:result.length,ms});
}
const doc=await PDFDocument.create(),form=doc.getForm(),values={};
for(let p=0;p<10;p++){
  const page=doc.addPage([612,792]);
  for(let i=0;i<30;i++){
    const name="f"+(30*p+i);
    form.createTextField(name).addToPage(page,{x:50,y:750-24*i,width:200,height:18});
    values[name]="Test "+name;
  }
}
const source=await doc.save();
const filled=await editPdf(source,{values});
assert.deepEqual(await readForm(filled),values);
out.fields=Object.keys(values).length;
await assert.rejects(editPdf(new Uint8Array(16*1024*1024+1),stamp(1,"Too large")));
const start=performance.now();
for(let i=1;i<=1000;i++){
  const edited=await editPdf(small,stamp(1,"Edit "+i));
  if(i%100===0){
    assert.match(execFileSync("pdftotext",["-","-"],{input:edited}).toString(),new RegExp("Edit "+i));
    global.gc?.();
    out.rssMiB.push(process.memoryUsage().rss/1048576);
  }
}
out.batchMs=performance.now()-start;
console.log(JSON.stringify(out,null,2));
