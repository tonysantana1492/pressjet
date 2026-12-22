// Warm latency only. Both builds share one tab to minimize drift between
// runs. Use edit-memory.mjs in separate processes for cold starts and RSS.
import { chromium } from "playwright-core";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const packages = {old: process.argv[2], current: process.argv[3]};
const server = createServer((req, res) => {
  if (req.url === "/") {
    const scopes = Object.fromEntries(Object.keys(packages).map(name =>
      ["/"+name+"/", {"#reader":"/"+name+"/web.js"}]));
    res.writeHead(200, {"Content-Type":"text/html"});
    return res.end('<script type="importmap">'+JSON.stringify({scopes})+'</script>');
  }
  const match = /^\/(old|current)\/((?:fonts\/)?[\w.-]+\.(?:js|pjz|wasm))$/.exec(req.url);
  if (!match) return res.writeHead(404).end();
  const [,name,file] = match;
  const mime = file.endsWith(".js") ? "text/javascript" : file.endsWith(".wasm") ?
    "application/wasm" : "application/octet-stream";
  res.writeHead(200, {"Content-Type":mime});
  res.end(readFileSync(resolve(packages[name],file)));
});
await new Promise(done => server.listen(0, "127.0.0.1", done));
const browser = await chromium.launch({executablePath:process.env.CHROME || "/usr/bin/google-chrome"});
try {
  const page = await browser.newPage();
  await page.goto("http://127.0.0.1:"+server.address().port);
  const results = await page.evaluate(async ({short,long}) => {
    const engines = [(await import("/old/index.js")).PressJet, (await import("/current/index.js")).PressJet];
    const docs = {short:new Uint8Array(short), long:new Uint8Array(long)};
    const results = {};
    for (const mode of ["short","long","fill","layout","varied"]) {
      const input = mode === "long" ? docs.long : docs.short;
      const samples = [[],[]];
      for (let i = 0; i < 120; i++) {
        const text = mode === "varied" ? "Reviewed "+i : "Reviewed";
        const edits = mode === "layout" || mode === "varied" ?
          {marks:[{pages:[2],x:36,y:130,width:140,height:24,content:{
            type:"text",properties:{style:{fontSize:12}},children:[text]}}]} :
          {drawText:[{page:2,x:36,y:647,size:12,text}]};
        let previous;
        for (const j of i%2 ? [0,1] : [1,0]) {
          const start = performance.now();
          const pdf = await engines[j].open(input);
          const bytes = mode === "fill" ?
            await pdf.fillForm({person:"José García",consent:true}).save() : await pdf.save(edits);
          if (i>=20) samples[j].push(performance.now()-start);
          if (previous && (bytes.length!==previous.length || bytes.some((b,k)=>b!==previous[k]))) {
            throw Error("Different PDF in "+mode+" iteration "+i);
          }
          previous = bytes;
        }
      }
      results[mode] = samples.map(times => {
        times.sort((a,b)=>a-b);
        return {median:(times[49]+times[50])/2,p95:times[94]};
      });
    }
    return results;
  }, {short:Array.from(readFileSync("results/edit/source.pdf")),
      long:Array.from(readFileSync("results/final/chrome-long.pdf"))});
  console.log(JSON.stringify(results,null,2));
} finally {
  await browser.close();
  server.close();
}
