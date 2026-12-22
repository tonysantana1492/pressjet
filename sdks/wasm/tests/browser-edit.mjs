// Copy to an empty Vite project with the combined browser package installed.
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { build, preview, createServer } from "vite";
import { chromium } from "playwright-core";
import { renderHtml } from "@pressjet/wasm-browser";
import { execFileSync } from "node:child_process";

const source = (await renderHtml("<p>Incoming invoice</p>")).pdf;
writeFileSync("index.html", '<script type="module" src="./main.js"></script>', { flag:"wx" });
writeFileSync("main.js", `
import { editPdf, inspectPdf, extractAttachment, prepareEditor, releaseEditor } from "@pressjet/wasm-browser/edit";
window.prepare = prepareEditor;
window.release = releaseEditor;
window.edit = async bytes => {
  const pdf = await editPdf(new Uint8Array(bytes), {
    metadata: {title: "April"},
    attachments: [{name:"details",data:new Uint8Array([3,5,12])}],
    incremental:true,
  });
  const [info, data] = await Promise.all([inspectPdf(pdf),extractAttachment(pdf, "details")]);
  return [info.metadata.title,...data];
};
window.label = async bytes => Array.from(await editPdf(new Uint8Array(bytes), {
  drawText:[{page:1,x:30,y:120,size:12,text:"Approved"}]
}));
window.mark = async (bytes, label="Reviewed") => Array.from(await editPdf(new Uint8Array(bytes), {
  marks:[{pages:"all",x:30,y:190,width:200,height:40,
    content:{type:"text",properties:{},children:[label]}}]
}));
`, {flag:"wx"});
const browser=await chromium.launch({executablePath:process.env.PRESSJET_TEST_BROWSER});
try {
  for(const dev of [false,true]){
    const options={base:"/sample/",logLevel:"warn"};
    if(!dev) await build(options);
    const server=dev?await createServer(options):await preview(options);
    if(dev)await server.listen();
    try {
      const page=await browser.newPage();
      const requests=[];
      page.on("request",r=>{
        const path=new URL(r.url()).pathname;
        if(/\.(wasm|ttf|pjz)$/.test(path))requests.push(path);
      });
      await page.goto(server.resolvedUrls.local[0],{waitUntil:"networkidle"});
      assert.deepEqual(requests,[]);
      const edit=()=>page.evaluate(bytes=>window.edit(bytes),Array.from(source));
      await page.route("**/editor*.pjz",r=>r.fulfill({status:503}),{times:1});
      await assert.rejects(edit(),/503/);
      requests.length=0;
      assert.deepEqual(await edit(),["April",3,5,12]);
      assert.equal(requests.length,1);
      assert.match(requests[0],/editor.*\.pjz$/);
      requests.length=0;
      await edit();
      assert.deepEqual(requests,[]);
      const label=await page.evaluate(bytes=>window.label(bytes),Array.from(source));
      assert.match(execFileSync("pdftotext",["-","-"],{input:Buffer.from(label)}).toString(),/Approved/);
      assert.deepEqual(requests,[]);
      await page.evaluate(()=>window.release());
      await page.evaluate(()=>Promise.all([window.prepare(),window.prepare()]));
      assert.equal(requests.length,1);
      assert.match(requests[0],/editor.*\.pjz$/);
      requests.length=0;
      await edit();
      assert.deepEqual(requests,[]);
      const pdf=await page.evaluate(bytes=>window.mark(bytes),Array.from(source));
      assert.match(execFileSync("pdftotext",["-","-"],{input:Buffer.from(pdf)}).toString(),/Reviewed/);
      assert.ok(requests.some(path=>/engine.*\.(wasm|pjz)$/.test(path)));
      assert.ok(!requests.some(path=>/editor.*\.pjz$/.test(path)));
      const changed = await page.evaluate(bytes=>window.mark(bytes,"Updated"),Array.from(source));
      const changedText = execFileSync("pdftotext",["-","-"],{input:Buffer.from(changed)}).toString();
      assert.match(changedText,/Updated/);
      assert.doesNotMatch(changedText,/Reviewed/);
      await page.close();
      console.log(dev?"dev":"production","edit on demand, retry, cache and lazy marks OK");
    } finally {await server.close()}
  }
} finally {await browser.close()}
