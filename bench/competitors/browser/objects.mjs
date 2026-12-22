// Independent producer and reader. Run after staging the full WASM SDK.
import {PDFDocument, PDFName, StandardFonts} from "pdf-lib";
import {createRenderer} from "../../../sdks/wasm/dist/renderer.js";
import {readFileSync,writeFileSync,mkdirSync} from "node:fs";
import {execFileSync} from "node:child_process";
import assert from "node:assert/strict";
const renderer=process.argv[2] ? await import(process.argv[2]) :
  createRenderer(await WebAssembly.compile(readFileSync("../../../sdks/wasm/dist/pressjet.wasm")));
const text=pdf=>execFileSync("pdftotext",["-layout","-","-"],{input:pdf}).toString();
const png = color => new Uint8Array(execFileSync("python3",["-c",`from PIL import Image
import sys
Image.new("RGB",(20,20),"${color}").save(sys.stdout.buffer,"PNG")`]));
const doc=await PDFDocument.create();
const font=await doc.embedFont(StandardFonts.Helvetica);
const image=await doc.embedPng(png("red"));
for(let i=0;i<2;i++){
  const page=doc.addPage([612,792]);
  page.drawText("Invoice 123",{x:48,y:710,font,size:16});
  page.drawImage(image,{x:48,y:600,width:60,height:60});
}
doc.setTitle("Original");
await doc.attach(new Uint8Array([1,2]),"keep.txt");
const src=await doc.save();
const copy=src.slice();
const before=await renderer.inspectPdf(src);
assert.equal(before.metadata.title,"Original");
const name=before.pages[0].images[0].name;
const payload=new Uint8Array([0,10,255,18,77]);
const changes={
  replaceText:[{page:1,find:"123",replace:"456"}],
  replaceImages:[{page:1,name,data:png("blue")}],
  metadata:{title:"Revisión",author:"Equipo"},
  annotations:[{type:"link",page:1,rect:[48,705,180,730],url:"https://example.org/"},
    {type:"note",page:2,rect:[40,650,60,670],text:"Revisar"}],
  attachments:[{name:"datos.bin",data:payload}]
};
const updated=await renderer.editPdf(src,changes);
assert.deepEqual(src,copy);
const check=async pdf=>{
  assert.deepEqual(text(pdf).split("\f").slice(0,2).map(p=>p.trim()),["Invoice 456","Invoice 123"]);
  const info=await renderer.inspectPdf(pdf);
  assert.equal(info.pages[0].annotations[0].url,"https://example.org/");
  assert.equal(info.pages[1].annotations[0].text,"Revisar");
  assert.equal((await PDFDocument.load(pdf)).getTitle(),"Revisión");
  assert.deepEqual(await renderer.extractAttachment(pdf,"datos.bin"),payload);
  assert.deepEqual([...await renderer.extractAttachment(pdf,"keep.txt")],[1,2]);
  const pixels=execFileSync("python3",["-c",`import sys,subprocess,tempfile
from PIL import Image
with tempfile.TemporaryDirectory() as d:
 subprocess.run(["/usr/bin/pdftoppm","-r","72","-png","-",d+"/page"],input=sys.stdin.buffer.read(),check=True)
 for i in [1,2]:print(Image.open(d+"/page-%s.png"%i).getpixel((74,160)))`],{input:pdf}).toString();
  assert.equal(pixels,"(0, 0, 255)\n(255, 0, 0)\n");
};
await check(updated);
const revision=await renderer.editPdf(src,{...changes,incremental:true});
assert.deepEqual(revision.slice(0,src.length),src);
await check(revision);
const revised=await renderer.editPdf(revision,{incremental:true,
  annotations:[{type:"remove",index:0,page:2},{type:"link",page:1,index:0,rect:[30,702,175,740],url:"https://example.com/"}],
  attachments:[{name:"datos.bin",data:null}],metadata:{author:null}});
assert.deepEqual(revised.slice(0,revision.length),revision);
const info=await renderer.inspectPdf(revised);
assert.equal(info.pages[0].annotations[0].url,"https://example.com/");
assert.equal(info.pages[1].annotations.length,0);
assert.deepEqual(info.attachments,["keep.txt"]);
assert.equal(info.metadata.author,undefined);
await assert.rejects(renderer.extractAttachment(revised,"datos.bin"));
for(const bad of [
  {replaceText:[{page:1,find:"absent",replace:"a"}]},
  {replaceText:[{page:2,find:"123",replace:"東京"}]},
  {replaceImages:[{page:1,name,data:new Uint8Array([1])}]},
  {annotations:[{type:"link",page:1,rect:[0,0,5,5],url:"javascript:void(0)"}]},
  {attachments:[{name:"../bad",data:payload}]},{metadata:{unknown:"x"}}
])await assert.rejects(renderer.editPdf(src,bad));
const protectedDoc=await PDFDocument.load(src);
protectedDoc.catalog.set(PDFName.of("Perms"),protectedDoc.context.obj({}));
await assert.rejects(renderer.editPdf(await protectedDoc.save(),{metadata:{title:"Blocked"},incremental:true}));
mkdirSync("results/objects",{recursive:true});
for(const [key,bytes] of Object.entries({src,updated,revision,revised}))writeFileSync("results/objects/"+key+".pdf",bytes);
console.log("Text, image, metadata, annotations, attachments, revisions and refusals OK");

const xmp='<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about=""/></rdf:RDF></x:xmpmeta>';
const bookmarks=[{title:"Inicio",page:1,children:[{title:"Detalle",page:2,children:[]}]}];
const kinds=["highlight","underline","strikeout","square"];
const advanced=await renderer.editPdf(src,{xmp,bookmarks,optimize:true,
  annotations:kinds.map((type,i)=>({page:1,type,rect:[40,710-30*i,165,732-30*i],text:"Review"}))});
const inspected=await renderer.inspectPdf(advanced);
assert.deepEqual(inspected.bookmarks,bookmarks);
assert.equal(inspected.xmp,xmp);
assert.deepEqual(inspected.pages[0].annotations.map(n=>n.type.toLowerCase()),kinds);
assert.equal(execFileSync("pdfinfo",["-meta","-"],{input:advanced}).toString().trim(),xmp);
const cleared=await renderer.editPdf(advanced,{bookmarks:[],xmp:"",annotations:[{page:1,type:"remove",index:2}]});
assert.deepEqual((await renderer.inspectPdf(cleared)).bookmarks,[]);
assert.equal((await renderer.inspectPdf(cleared)).xmp,null);
await assert.rejects(renderer.editPdf(src,{xmp:"<bad/>"}));
await assert.rejects(renderer.editPdf(src,{bookmarks:[{title:"Invalid",page:3}]}));
await assert.rejects(renderer.editPdf(src,{incremental:true,optimize:true}));
const compact=await renderer.editPdf(src,{optimize:true});
assert.ok(compact.length<=src.length);
assert.equal(text(compact),text(src));
const reflow=await renderer.editPdf(src,{replaceText:[{page:1,find:"Invoice 123",replace:"Revisión de texto con más palabras y €",box:{x:38,y:30,width:134,height:90},style:{fontSize:12}}]});
const lines=text(reflow).split("\f")[0].trim();
assert.ok(lines.includes("\n") && !lines.includes("Invoice"),lines);
assert.match(lines.replace(/\s+/g," "),/Revisión de texto con más palabras y €/);
const container=await PDFDocument.create();
const [stamp]=await container.embedPdf(src,[0]);
for(let i=0;i<2;i++) container.addPage([612,792]).drawPage(stamp);
const placed=await container.save();
const nested=(await renderer.inspectPdf(placed)).pages[0].images[0];
assert.equal(nested.forms.length,1);
const replaced=await renderer.editPdf(placed,{replaceImages:[{page:1,forms:nested.forms,name:nested.name,data:png("blue")}]});
for(const [n,color] of [[1,"blue"],[2,"red"]]){
  const ppm=execFileSync("pdftoppm",["-f",String(n),"-singlefile","-r","72","-"],{input:replaced,maxBuffer:4<<20});
  execFileSync("python3",["-c",`from PIL import Image,ImageColor
import sys
assert Image.open(sys.stdin.buffer).getpixel((60,160)) == ImageColor.getrgb("${color}")`],{input:ppm});
}
console.log("Outline, XMP, markup, optimization, multiline replacement and shared form images OK");
