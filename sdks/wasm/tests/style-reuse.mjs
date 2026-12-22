// Compare installed SDKs on repeated styles and on transitions between
// otherwise similar cells. The comparison includes warnings as well as bytes.
import assert from "node:assert/strict";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const load = dir => import(pathToFileURL(resolve(dir, "index.js")));
const [before, after] = await Promise.all(process.argv.slice(2, 4).map(load));
const list = (n, fn) => Array.from({length:n}, (_, i) => fn(i)).join("");
const inputs = [
  '<ol type="i"><li>One<li type="A">Two<li>Three</ol><ul><li>Four<li>Five</ul>',
  '<style>section{display:flex}span{display:inline}</style>' +
    '<section><span>A</span><span>B</span></section><div><span>C</span><span>D</span></div>',
  '<style>p::before{content:"["}p::after{content:"]"}p::first-letter{color:#c00}</style>' +
    list(12, i => `<p>Item ${i}</p>`),
  '<style>.big{font-size:140%}p{font-size:10pt}b{line-height:inherit;letter-spacing:inherit}</style>' +
    list(10, i => `<div class="${i%2?"big":""}" style="line-height:1.3em;letter-spacing:.1em"><p><b>${i}</b></p></div>`),
  '<style>p{color:var(--ink);padding:var(--gap,2px)}div{color:#343434}</style>' +
    list(12, i => `<div style="--ink:${i%2?"red":"blue"};--gap:${i}px"><p>Sample</p><p>Text</p></div>`),
  '<style>div{margin:1px 2px 3px 4px;padding:4px 5px 6px 7px;border:2px solid red;border-left-color:blue}</style>' +
    list(15, i => `<div>Block ${i}</div>`),
  list(100, i => `<p style="margin-left:${i}px">A</p><p style="margin-left:${i}px">B</p>`),
];
for (const collapse of ["collapse", "separate"]) {
  for (const layout of ["fixed", "auto"]) {
    for (const attrs of ["", "cellpadding=4 border=1 cellspacing=3"]) {
      const css = `table{width:95%;border-collapse:${collapse};table-layout:${layout}}
        tr{font-size:10pt;line-height:1.4em}td{border:1px solid #111;letter-spacing:.01em}
        tr:nth-child(3n){font-size:12pt;color:navy}td:nth-child(2){color:inherit}
        td div{padding:.1em .2em}td:last-child{padding:1px 2px 3px 4px}`;
      inputs.push(`<style>${css}</style><table ${attrs}><thead><tr><th colspan="4">Items</th></tr></thead><tbody>` +
        list(52, i => `<tr><td>${i}<td ${i%2?"bgcolor=yellow align=right":""}>Value
          <td height="${i%3?15:22}"><div>Text</div><td>${i%2?"":"<div>Last</div>"}</tr>`) +
        "</tbody></table>");
    }
  }
}
for (const [index, html] of inputs.entries()) {
  const expected = await before.renderHtml(html);
  assert.ok(expected.pdf.length > 0);
  assert.deepEqual(await after.renderHtml(html), expected, "Style case " + index);
}
console.log(inputs.length, "style and table PDFs and diagnostics identical");
