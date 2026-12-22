import { traceCompilation } from "./v8-trace.mjs";
import { chromium } from "playwright-core";
import fs from "node:fs";
import { createServer } from "node:http";
import { brotliCompressSync, brotliDecompressSync } from "node:zlib";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

const paired = process.env.HTTP_PAIR === "1";
const ids = paired ? ["pressjet","http"] : ["pressjet","reactpdf","pdflib","jspdf","pdfmake"];
const cases = ["invoice","report","table","long"];
const out = process.env.OUT || "results";
fs.mkdirSync(out,{recursive:true});
fs.mkdirSync("results/cache",{recursive:true});
const assets = new Map();
const add = (name,source,type) => {
  const raw=fs.readFileSync(source);
  const file="results/cache/"+createHash("sha256").update(raw).digest("hex");
  const known="../../../target/shrink/merge.wasm.br";
  if(!fs.existsSync(file)) {
    if(type==="application/wasm" && fs.existsSync(known) && brotliDecompressSync(fs.readFileSync(known)).equals(raw)) fs.copyFileSync(known,file);
    else fs.writeFileSync(file,brotliCompressSync(raw));
  }
  const br=fs.readFileSync(file);
  assert.ok(brotliDecompressSync(br).equals(raw));
  assets.set(name,{type,body:br.length<raw.length?br:raw,compressed:br.length<raw.length});
};
function mount(prefix, dir) {
  add(prefix, dir + "/index.html", "text/html; charset=utf-8");
  for (const p of fs.readdirSync(dir + "/assets")) {
    const type = p.endsWith(".js") ? "text/javascript" :
      p.endsWith(".wasm") ? "application/wasm" : "application/octet-stream";
    add(prefix + "assets/" + p, dir + "/assets/" + p, type);
  }
}
mount("/", process.env.BASE_DIR || "dist");
if (paired) mount("/http/", process.env.PAIR_DIR || "dist-http");
add("/regular.ttf","../../../crates/pressjet-engine/fonts/LiberationSans-Regular.ttf","font/ttf");
const server=createServer((req,res)=>{
  const asset=assets.get(req.url);
  if(!asset)return res.writeHead(404).end();
  res.writeHead(200,{"Content-Type":asset.type,"Content-Length":asset.body.length,
    "Cache-Control":"public,max-age=3600",...asset.compressed?{"Content-Encoding":"br"}:{}}).end(asset.body);
});
await new Promise(r=>server.listen(0,"127.0.0.1",r));
const config={executablePath:process.env.CHROME || "/usr/bin/google-chrome"};
async function open(id) {
  const browser=await chromium.launch(config);
  const page=await browser.newPage();
  page.on("pageerror",e=>console.error(e.message));
  if (process.env.PROFILE === "1") await page.addInitScript({path:"profile.js"});
  await page.goto("http://127.0.0.1:"+server.address().port+(id==="http"?"/http/":"/"));
  await page.waitForSelector("button");
  return {browser,page};
}
if (process.env.WARM_PAIR === "1") {
  assert.ok(paired && !process.env.PROFILE, "Use HTTP_PAIR=1 without profiling");
  const {warmPair} = await import("./warm-pair.mjs");
  const {browser,page} = await open(process.env.SWAP_FRAMES === "1" ? "http" : "pressjet");
  try {
    const results = await warmPair(page, cases, Number(process.env.REPS || 50));
    fs.writeFileSync(out + "/warm.json", JSON.stringify(results));
  } finally {
    await browser.close();
    server.close();
  }
  process.exit(0);
}
const {browser,page}=await open();
console.log(browser.version());
for(const key of cases){
  await page.evaluate(k=>window.reference(k),key);
  await page.pdf({path:out+"/chrome-"+key+".pdf",preferCSSPageSize:true,printBackground:true});
}
await browser.close();

// Read Linux RSS outside the JS runtime. Take the largest renderer in a
// fresh single-tab browser, excluding the browser, network and GPU processes.
async function sample(tab,id,round) {
  const {browser,page}=tab;
  const cdp=await browser.newBrowserCDPSession();
  const pids=(await cdp.send("SystemInfo.getProcessInfo")).processInfo.filter(p=>p.type==="renderer").map(p=>p.id);
  function rss() {
    return Math.max(...pids.map(pid=>{
      try {return Number(fs.readFileSync("/proc/"+pid+"/status","utf8").match(/VmRSS:\s+(\d+)/)[1])/1024}
      catch{return 0}
    }));
  }
  await page.waitForTimeout(150);
  const base=rss();
  assert.ok(base>0 && Number.isFinite(base));
  const resources=()=>page.evaluate(()=>performance.getEntriesByType("resource").map(e=>[e.name.split("/").pop(),e.encodedBodySize,e.transferSize]));
  const mbps = Number(process.env.MBPS || 0);
  if (mbps) {
    const client = await page.context().newCDPSession(page);
    await client.send("Network.enable");
    await client.send("Network.emulateNetworkConditions", {
      offline:false, latency:0, downloadThroughput:mbps * 1e6 / 8, uploadThroughput:-1,
    });
  }
  const stages = [];
  const profiler = process.env.PROFILE === "1" ? await page.context().newCDPSession(page) : null;
  async function record(stage) {
    const heap = await profiler.send("Runtime.getHeapUsage");
    const linear = await page.evaluate(() => window.pressjetProfile().linearBytes);
    stages.push({stage, rss:rss()-base, linear, ...heap});
  }
  if (profiler) await record("shell");
  const before=await resources();
  const stopTrace = profiler && process.env.TRACE_WASM === "1" ? await traceCompilation(profiler) : null;
  let peak=base;
  const update=()=>{peak=Math.max(peak,rss())};
  const timer=setInterval(update,10);
  const render=k=>page.evaluate(([id,k])=>window.run(id,k),[id==="http"?"pressjet":id,k]);
  let data;
  try{
    const cold=await render("invoice");
    update();
    const coldPeak=peak;
    const first=await resources();
    const profile = process.env.PROFILE === "1" ? await page.evaluate(() => window.pressjetProfile()) : undefined;
    if (profiler) await record("cold");
    if (stopTrace) profile.compilation = await stopTrace();
    const warm={};
    for(const key of cases){
      await render(key);
      const pre=await render(key);
      const times=[];
      for(let i=0;i<Number(process.env.REPS || 4);i++) times.push((await render(key)).ms);
      update();
      if (profiler) await record(key);
      warm[key]={times,bytes:pre.size};
    }
    if (profile) profile.stages = stages;
    data={id,round,mbps,profile,base,peak,coldPeak,cold:cold.ms,warm,initial:before,first:first.slice(before.length),later:(await resources()).slice(first.length)};
  }finally{clearInterval(timer)}
  if(round===0) for(const key of cases){
    await render(key);
    const bytes=await page.evaluate(()=>Array.from(window.lastPdf));
    if (id === "http") assert.deepEqual(Buffer.from(bytes),fs.readFileSync(out+"/pressjet-"+key+".pdf"));
    fs.writeFileSync(out+"/"+id+"-"+key+".pdf",Buffer.from(bytes));
  }
  return data;
}
const log=out+"/runs.jsonl";
fs.writeFileSync(log,"");
try {
  for(let round=0;round<Number(process.env.ROUNDS || 5);round++){
    for(let i=0;i<ids.length;i++){
      const id=ids[(i+round)%ids.length];
      const tab=await open(id);
      try{
        const row=await sample(tab,id,round);
        fs.appendFileSync(log,JSON.stringify(row)+"\n");
        console.log(round,id,row.cold.toFixed(1),row.peak.toFixed(1),row.first,row.later);
      }catch(e){console.error(id,e.message);process.exitCode=1}
      finally{await tab.browser.close()}
    }
  }
}finally{server.close()}
