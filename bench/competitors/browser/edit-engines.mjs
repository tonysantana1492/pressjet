import {chromium, firefox, webkit, devices} from "playwright-core";
import {createServer} from "node:http";
import {readFileSync} from "node:fs";
import {resolve} from "node:path";
import {execFileSync} from "node:child_process";
import assert from "node:assert/strict";
const root=resolve(process.argv[2]);
const server=createServer((req,res)=>{
  const file=req.url.slice(1);
  if(!file) return res.writeHead(200,{"Content-Type":"text/html"}).end('<script type="importmap">{"imports":{"#reader":"/web.js"}}</script>');
  if(!/^(fonts\/)?[\w.-]+\.(js|pjz|wasm)$/.test(file)) return res.writeHead(404).end();
  res.writeHead(200,{"Content-Type":file.endsWith(".js")?"text/javascript":file.endsWith(".wasm")?"application/wasm":"application/octet-stream"}).end(readFileSync(resolve(root,file)));
});
await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve));
const url="http://127.0.0.1:"+server.address().port;
try{
 for(const [browserType,profiles] of [[chromium,[null,"Pixel 7"]],[firefox,[null]],[webkit,[null,"iPhone 13"]]]){
  let browser;
  try{
   browser=await browserType.launch(browserType===chromium?{executablePath:process.env.CHROME||"/usr/bin/google-chrome"}:browserType===webkit?{executablePath:process.env.WEBKIT}:{});
   for(const device of profiles){
    if(device)assert.ok(devices[device]);
    const page=await browser.newPage(device?devices[device]:{});
    await page.goto(url);
    const bytes=await page.evaluate(async()=>{
      const {renderHtml,PressJet}=await import("/index.js");
      const {editPdf,inspectPdf}=await import("/edit.js");
      const {pdf}=await renderHtml("<p>Sample invoice</p>");
      const stamped=await editPdf(pdf,{drawText:[{page:1,x:30,y:42,size:14,text:"Approved"}],
        metadata:{title:"Edited"},bookmarks:[{page:1,title:"Start"}]});
      if((await inspectPdf(stamped)).bookmarks[0].title!=="Start") throw Error("Bookmark missing");
      if(PressJet){
        const generated=await PressJet.html("<p>Sample invoice</p>");
        const updated=await (await PressJet.open(generated)).save({
          drawText:[{page:1,x:30,y:42,size:14,text:"Approved"}],
          metadata:{title:"Edited"},bookmarks:[{page:1,title:"Start"}]});
        if(updated.length!==stamped.length || updated.some((b,i)=>b!==stamped[i])) throw Error("SDK mismatch");
      }
      return Array.from(stamped);
    });
    const text=execFileSync("pdftotext",["-","-"],{input:Buffer.from(bytes)}).toString();
    assert.match(text,/Approved/);
    assert.match(text,/Sample invoice/);
    console.log(browserType.name(),browser.version(),device||"desktop","OK");
    await page.close();
   }
  }catch(e){console.error(browserType.name(),e);process.exitCode=1}
  finally{await browser?.close()}
 }
}finally{server.close()}
