// Differential test for optional print paths. Run with two installed SDK directories.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const load = dir => import(pathToFileURL(resolve(dir, "index.js")));
const [previous, candidate] = await Promise.all(process.argv.slice(2, 4).map(load));
const plain = "<p>Plain document</p>";
const examples = [
  plain,
  '<style>@page{margin:18mm;@bottom-center{content:"Page " counter(page) " of " counter(pages)}}' +
    'h2{break-before:page}</style><p>First</p><h2>Next</h2>',
  '<style>section{columns:2;column-gap:12pt;column-rule:1px solid navy}</style>' +
    '<section>' + '<p>First and second columns</p>'.repeat(16) + '</section>',
  '<style>body{counter-reset:item}p:has(b){counter-increment:item}' +
    'p::before{content:counter(item) ". "}</style><p><b>First</b></p><p>Second</p>',
  '<style>a::after{content:target-counter(attr(href),page)}h2{break-before:page}</style>' +
    '<a href="#next">See page </a><h2 id="next">Next section</h2>',
  '<style>div{background:#eee;border:2px solid black;border-radius:4px 6px;' +
    'box-shadow:1px 2px 3px gray;outline:1px dashed navy;padding:2pt 4pt}</style><div>Frame</div>',
  '<table border="1" cellspacing="3" cellpadding="6"><tr><td>Inherited<td>Spacing</table>',
  '<style>section{display:flex;gap:3px 4px}div{flex:1 1 40%;margin:2px 3px 4px}</style>' +
    '<section><div>Left</div><div>Right</div></section>',
];
async function compare(method, input, label) {
  const expected = await previous[method](input);
  assert.ok(expected.pdf.length > 0);
  assert.deepEqual(await candidate[method](input), expected, label);
  return expected.pdf;
}
for (const [index, html] of examples.entries()) {
  await compare("renderHtml", html, "Optional print path " + index);
}
const layout = JSON.parse(readFileSync("spec/fixtures/invoice.document.json", "utf8"));
const stamped = structuredClone(layout);
stamped.properties.verification = { id: "test-42" };
const stamp = await compare("renderDocument", stamped, "Verification stamp");
const unstamped = await compare("renderDocument", layout, "Reset verification identity");
assert.notDeepEqual(stamp, unstamped);
await compare("renderHtml", plain, "Return to plain HTML");
console.log(examples.length + 3, "first-use PDFs and diagnostics identical");
