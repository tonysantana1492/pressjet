// Linux only. Fresh single-tab Chrome per workload and library, source preloaded.
import {chromium} from "playwright-core";
import {readFileSync, writeFileSync} from "node:fs";
import {createServer} from "node:http";
import {resolve} from "node:path";
import assert from "node:assert/strict";

let pkg=resolve(process.argv[2]);
const previous=process.env.PREVIOUS_EDITOR;
const sameApi=process.env.SAME_API==="1";
if(sameApi && (!previous || !["1","direct"].includes(process.env.UNIFIED))){
  throw new Error("SAME_API requires PREVIOUS_EDITOR and UNIFIED=1 or direct");
}
const server=createServer((req,res)=>{
  const path=req.url.slice(1);
  if(!path) return res.writeHead(200,{"content-type":"text/html"}).end(
    '<script type="importmap">{"imports":{"#reader":"/web.js"}}</script>');
  const file=path==="lib.js"?"node_modules/pdf-lib/dist/pdf-lib.min.js":
    path==="fontkit.js"?"node_modules/@pdf-lib/fontkit/dist/fontkit.umd.min.js":
    path==="short.pdf"?"results/edit/source.pdf":
    path==="long.pdf"?"results/final/chrome-long.pdf":
    /^(fonts\/)?[\w.-]+\.(js|pjz|wasm)$/.test(path)?resolve(pkg,path):null;
  if(!file)return res.writeHead(404).end();
  res.writeHead(200,{"content-type":path.endsWith(".js")?"text/javascript":
    path.endsWith(".wasm")?"application/wasm":"application/octet-stream"}).end(readFileSync(file));
});
await new Promise(r=>server.listen(0,"127.0.0.1",r));
const rows=[];
async function trial(engine,mode){
  const browser=await chromium.launch({executablePath:process.env.CHROME||"/usr/bin/google-chrome"});
  try{
    const page=await browser.newPage();
    await page.goto("http://127.0.0.1:"+server.address().port);
    await page.evaluate(async long=>{
      window.src=new Uint8Array(await (await fetch(long?"/long.pdf":"/short.pdf")).arrayBuffer());
    },mode==="long");
    const cdp=await browser.newBrowserCDPSession();
    const pids=(await cdp.send("SystemInfo.getProcessInfo")).processInfo.filter(p=>p.type==="renderer").map(p=>p.id);
    const rss=()=>Math.max(...pids.map(pid=>{
      try{return Number(readFileSync("/proc/"+pid+"/status","utf8").match(/VmRSS:\s+(\d+)/)[1])/1024}
      catch{return 0}
    }));
    await page.waitForTimeout(150);
    const base=rss();
    assert(base>0);
    let peak=base;
    const sample=()=>peak=Math.max(peak,rss());
    const timer=setInterval(sample,3);
    try{
      const result=await page.evaluate(async ({engine,mode,unified})=>{
        const start=performance.now();
        const pj=engine!=="pdflib";
        const sdk=unified ? await import("/index.js") : pj?await import("/edit.js"):await import("/lib.js");
        const embedded = mode==="layout" || mode==="varied";
        let face;
        if(!pj && embedded){
          await import("/fontkit.js");
          const res=await fetch("/fonts/LiberationSans-Regular.ttf.pjz");
          face=await new Response(res.body.pipeThrough(new DecompressionStream("gzip"))).arrayBuffer();
        }
        // Optional explicit preloading. Keep import and compilation in cold.
        if(mode==="prepared" && pj && !unified)await sdk.prepareEditor();
        const times=[];
        let firstEdit;
        let out;
        for(let i=0;i<31;i++){
          const begin=performance.now();
          const label={page:2,x:36,y:647,size:12,text:mode==="varied" ? "Reviewed "+i : "Reviewed"};
          if(pj){
            const edits=mode==="fill"?{values:{person:"José García",consent:true}}:
              embedded?{marks:[{pages:[2],x:36,y:130,width:140,height:24,
                content:{type:"text",properties:{style:{fontSize:12}},children:[label.text]}}]}:
              {drawText:[label]};
            if(unified === "direct"){
              out=await sdk.PressJet.edit(src,edits);
            }else if(unified){
              const pdf=await sdk.PressJet.open(src);
              out=mode==="fill" ? await pdf.fillForm(edits.values).save() : await pdf.save(edits);
            }else out=await sdk.editPdf(src,edits);
          }else{
            const doc=await PDFLib.PDFDocument.load(src,{updateMetadata:false});
            if(mode==="fill"){
              const form=doc.getForm();
              form.getTextField("person").setText("José García");
              form.getCheckBox("consent").check();
            }else if(face){
              doc.registerFontkit(window.fontkit);
              const font=await doc.embedFont(face,{subset:true});
              // Same baseline as the centered 140 x 24 layout box.
              doc.getPage(1).drawText(label.text,{x:79.65332,y:645.8,size:12,font});
            }else doc.getPage(1).drawText(label.text,{x:label.x,y:label.y,size:label.size});
            out=await doc.save({updateFieldAppearances:mode==="fill"});
          }
          const end=performance.now();
          if(i===0)firstEdit=end-begin;
          times.push(end-(i?begin:start));
        }
        const cold=times.shift();
        times.sort((a,b)=>a-b);
        const binary=performance.getEntriesByType("resource").find(e=>e.name.endsWith("/editor.wasm.pjz"));
        const binaryStart=binary ? binary.startTime-start : null;
        return {cold,firstEdit,binaryStart,ms:(times[14]+times[15])/2,bytes:out.length};
      },{engine,mode,unified:(sameApi || engine==="pressjet") && ["1","direct"].includes(process.env.UNIFIED) && process.env.UNIFIED});
      sample();
      const row={engine,mode,base,peak,delta:peak-base,...result};
      rows.push(row);
      console.log(JSON.stringify(row));
    }finally{clearInterval(timer)}
  }finally{await browser.close()}
}
try{
  for(let round=0;round<Number(process.env.ROUNDS||5);round++)
    for(const mode of (process.env.MODES||"short,long,fill,layout").split(","))
      {
        const engines=[previous?"previous":"pdflib","pressjet"];
        for(const engine of round%2?engines:engines.reverse()){
          pkg=resolve(engine==="previous"?previous:process.argv[2]);
          await trial(engine,mode);
        }
      }
  writeFileSync(sameApi?"results/edit/same-api.json":process.env.UNIFIED==="direct"?"results/edit/direct.json":process.env.UNIFIED==="1"?"results/edit/unified.json":previous?"results/edit/previous.json":"results/edit/memory.json",JSON.stringify(rows,null,2)+"\n");
}finally{server.close()}
