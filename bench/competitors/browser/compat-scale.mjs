// Synthetic print stress cases. No customer data or network resources.
import { chromium } from "playwright-core";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { mkdirSync, writeFileSync } from "node:fs";
import assert from "node:assert/strict";

const { renderHtml } = await import(pathToFileURL(resolve(process.argv[2], "index.js")));
const out = resolve(process.argv[3]);
mkdirSync(out, {recursive:true});
const families = ["invoice", "ledger", "report", "contract", "form", "grid", "flex", "labels", "sections", "longrow"];
function sample(family, n) {
  const rows = 3 + (n * 37) % 87;
  const repeat = (fn, count = rows) => Array.from({length:count}, (_, i) => fn(i + 1)).join("");
  const text = "Materials received at the regional warehouse and checked against the delivery note. ";
  const paragraph = i => `<p><strong>Item ${i}</strong> ${text.repeat(1 + i % 3)}</p>`;
  const table = body => `<table><thead><tr><th>Code</th><th>Description</th><th>Units</th></tr></thead><tbody>${body}</tbody></table>`;
  const line = i => `<tr><td>A${i}</td><td>${family === "invoice" ? "Printed labels" : text.repeat(1+i%2)}</td><td>${n+i}</td></tr>`;
  const content = {
    invoice: () => table(repeat(line)) + "<p>Payment due in 30 days</p>",
    ledger: () => table(repeat(line)),
    report: () => repeat(paragraph),
    contract: () => repeat(paragraph, 2+n%13) + '<div style="break-inside:avoid;padding-top:70px">Signature __________________</div>',
    form: () => repeat(i => `<p><input type="checkbox" ${i%2?"checked":""}> Option ${i} <input type="radio" name="g${i}"> Yes <input type="radio" name="g${i}"> No</p>`),
    grid: () => `<div style="display:grid;grid-template-columns:1fr 1fr;gap:8px">${repeat(paragraph, rows%16+1)}</div>`,
    flex: () => repeat(i => `<div style="display:flex;justify-content:space-between"><span>Line ${i}</span><span>USD ${n+i}</span></div>`),
    labels: () => repeat(i => `<div style="border:1px solid;padding:8px;break-inside:avoid">Shipment ${i}<br>14 Oak Street<br>Bay ${i+n}</div>`),
    sections: () => repeat(i => `<section style="break-inside:avoid"><h2>Chapter ${i}</h2>${paragraph(i)}</section>`),
    longrow: () => table(`<tr><td>A1</td><td>${repeat(paragraph, rows%23+2)}</td><td>1</td></tr>`),
  };
  return `<!doctype html><style>@page{size:${n%2?"A4":"letter"};margin:${20+n%35}pt}
    body{margin:0;font:${11+n%5}px/1.4 "Liberation Sans",sans-serif}
    h1,h2{font-size:16px;margin:6px 0} p{margin:4px 0}
    table{width:100%;border-collapse:collapse}td,th{border:1px solid #555;padding:${2+n%4}px}
    th{background:#ddd;text-align:left}</style><h1>${family} ${n}</h1>${content[family]()}<p>End ${n}</p>`;
}
const browser = await chromium.launch({executablePath:process.env.PRESSJET_TEST_BROWSER});
try {
  assert.equal(browser.version(), "159.0.8154.58");
  const page = await browser.newPage({javaScriptEnabled:false});
  await page.emulateMedia({media:"print"});
  for (let n = 0; n < 100; n++) for (const family of families) {
    const html = sample(family,n);
    const base = resolve(out, family+"-"+n);
    writeFileSync(base+".html",html);
    await page.setContent(html);
    await page.evaluate(() => document.fonts.ready.then(() => true));
    await page.pdf({path:base+".chrome.pdf",preferCSSPageSize:true,printBackground:true,tagged:false});
    const {pdf} = await renderHtml(html);
    writeFileSync(base+".pj.pdf",pdf);
  }
} finally {
  await browser.close();
}
