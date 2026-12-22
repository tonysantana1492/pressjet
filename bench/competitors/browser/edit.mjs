// Compare editing the same external PDF in a real browser with both engines warm.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { chromium } from "playwright-core";

const out = "results/edit";
mkdirSync(out, {recursive:true});
const files = new Map([
  ["/", ["text/html", "<!doctype html><meta charset=utf-8>"]],
  ["/lib.js", ["text/javascript",readFileSync("node_modules/pdf-lib/dist/pdf-lib.min.js")]],
  ["/sdk.js", ["text/javascript",readFileSync("../../../sdks/wasm/dist/renderer.js")]],
  ["/engine.wasm", ["application/wasm",readFileSync("../../../sdks/wasm/dist/pressjet.wasm")]],
]);
const server = createServer((req,res)=>{
  if(!files.has(req.url)) return res.writeHead(404).end();
  const [type,body]=files.get(req.url);
  res.writeHead(200,{
    "Content-Type":type,
    "Cross-Origin-Opener-Policy":"same-origin",
    "Cross-Origin-Embedder-Policy":"require-corp",
  }).end(body);
});
await new Promise(r=>server.listen(0,"127.0.0.1",r));
const browser = await chromium.launch({executablePath:process.env.CHROME || "/usr/bin/google-chrome"});
try {
  console.log(browser.version());
  const page=await browser.newPage();
  await page.goto("http://127.0.0.1:"+server.address().port);
  await page.addScriptTag({url:"/lib.js"});
  await page.evaluate(async()=>{
    const {PDFDocument}=PDFLib;
    const {createRenderer}=await import("/sdk.js");
    const renderer=createRenderer(await WebAssembly.compileStreaming(fetch("/engine.wasm")));
    const doc=await PDFDocument.create();
    const first=doc.addPage([612,792]);
    first.drawText("Original",{x:36,y:700});
    const form=doc.getForm();
    const field=form.createTextField("person");
    field.addToPage(first,{x:36,y:600,width:240,height:26});
    field.setText("Initial");
    form.createCheckBox("consent").addToPage(first,{x:36,y:540,width:20,height:20});
    doc.addPage([612,792]).drawText("Second",{x:36,y:700});
    const src=await doc.save();
    const values={person:"José García",consent:true};
    const marks=[{pages:[2],x:36,y:130,width:140,height:24,
      content:{type:"text",properties:{style:{fontSize:12}},children:["Reviewed"]}}];
    window.samples={source:src};
    window.trial=async (mode,id)=>{
      const start=performance.now();
      let result;
      if(mode==="label" && id==="pressjet"){
        result=await renderer.editPdf(src,{drawText:[{page:2,x:36,y:647,size:12,text:"Reviewed"}]});
      }else if(mode==="title" && id==="pressjet"){
        result=await renderer.editPdf(src,{metadata:{title:"Revised"},incremental:true});
      }else if(id==="pressjet"){
        result=mode==="read"?await renderer.readForm(src):await renderer.editPdf(src,{
          ...mode==="stamp"?{}:{values},flatten:mode==="flat"||mode==="both",
          ...mode==="stamp"||mode==="both"?{marks}:{}
        });
      }else{
        const loaded=await PDFDocument.load(src,{updateMetadata:false});
        if(mode==="title") loaded.setTitle("Revised");
        else if(mode!=="stamp" && mode!=="label"){
          const fields=loaded.getForm();
          const person=fields.getTextField("person");
          const consent=fields.getCheckBox("consent");
          if(mode==="read") result={person:person.getText(),consent:consent.isChecked()};
          else {
            person.setText(values.person);
            consent.check();
            if(mode==="flat"||mode==="both") fields.flatten();
          }
        }
        if(mode==="stamp"||mode==="both"||mode==="label") loaded.getPage(1).drawText("Reviewed",{x:36,y:647,size:12});
        if(mode!=="read") result=await loaded.save({updateFieldAppearances:mode==="fill"});
      }
      const ms=performance.now()-start;
      if(mode==="read"){
        if(result.person!=="Initial"||result.consent!==false) throw Error("Incorrect original values");
      }else window.samples[id+"-"+mode]=result;
      return ms;
    };
    window.validate=async()=>{
      const protectedDoc = await PDFDocument.load(src);
      protectedDoc.catalog.set(PDFLib.PDFName.of("Perms"),protectedDoc.context.obj({}));
      const protectedBytes = await protectedDoc.save();
      for(const request of [{values},{flatten:true},{marks}]){
        try {
          await renderer.editPdf(protectedBytes,request);
          throw Error("Rewrote protected bytes");
        } catch(error) {
          if(!/unsigned/.test(error.message))throw error;
        }
      }
      for(const id of ["pressjet","pdflib"]){
        for(const mode of ["fill","flat","stamp","both","title","label"]){
          const bytes=window.samples[id+"-"+mode];
          const loaded=await PDFDocument.load(bytes);
          if(mode==="title" && loaded.getTitle()!=="Revised")throw Error("Title not updated");
          const f=loaded.getForm();
          if(loaded.getPageCount()!==2)throw Error("Page count changed");
          if(mode==="flat"||mode==="both"){
            if(f.getFields().length)throw Error("Interactive widgets remain");
          }else{
            const expected=mode==="fill"?"José García":"Initial";
            if(f.getTextField("person").getText()!==expected||f.getCheckBox("consent").isChecked()!==(mode==="fill"))
              throw Error("Field values changed");
            const values=await renderer.readForm(bytes);
            if(values.person!==expected||values.consent!==(mode==="fill"))throw Error("Readback failed");
          }
        }
      }
    };
  });
  const data={};
  for(const mode of ["read","fill","flat","stamp","both","title","label"]){
    const times=await page.evaluate(async mode=>{
      const times={pressjet:[],pdflib:[]};
      for(let i=0;i<60;i++)for(const id of i%2?["pressjet","pdflib"]:["pdflib","pressjet"]){
        const ms=await window.trial(mode,id);
        if(i>=10)times[id].push(ms);
      }
      return times;
    },mode);
    data[mode]=times;
    console.log(mode,...Object.values(times).map(a=>{
      const sorted=[...a].sort((x,y)=>x-y);
      return [(sorted[24]+sorted[25])/2,sorted[47]];
    }));
  }
  await page.evaluate(()=>window.validate());
  const samples=await page.evaluate(()=>Object.fromEntries(Object.entries(window.samples).map(([k,v])=>[k,Array.from(v)])));
  for(const [name,bytes] of Object.entries(samples)){
    const file=out+"/"+name+".pdf";
    writeFileSync(file,Buffer.from(bytes));
    const [one,two]=execFileSync("pdftotext",["-layout",file,"-"]).toString().split("\f");
    assert.match(one,/Original/);
    assert.match(two,/Second/);
    assert.doesNotMatch(one,/Reviewed/);
    if(/-(flat|both)$/.test(name)) assert.match(one,/José García/);
    if(/-(stamp|both|label)$/.test(name)) assert.match(two,/Reviewed/);
  }
  // Compare all pixels on both pages with the same standard font and coordinates.
  const raster=id=>execFileSync("pdftoppm",["-r","144",out+"/"+id+"-label.pdf"],{maxBuffer:32<<20});
  assert.ok(raster("pressjet").equals(raster("pdflib")),"Helvetica stamp differs");
  assert.ok(samples["pressjet-label"].length < samples["pdflib-label"].length);
  writeFileSync(out+"/measurements.json",JSON.stringify(data));
} finally {
  await browser.close();
  server.close();
}
