// Run after building the site runtime. Each result records the exact module and source.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { arch, argv, platform, resourceUsage } from "node:process";
import { join } from "node:path";
import { createRenderer } from "../../web/assets/runtime/renderer.js";

const [option, fixtureDir, ...extra] = argv.slice(2);
if (option && (option !== "--fixture-dir" || !fixtureDir || extra.length)) {
  throw new Error("Usage: node tools/site/measure-workspace.mjs [--fixture-dir DIRECTORY]");
}
if (fixtureDir) await mkdir(fixtureDir, { recursive: true });

const asset = (name) => readFile(new URL("../../web/assets/" + name, import.meta.url));
const digest = (value) => createHash("sha256").update(value).digest("hex");
const wasm = await asset("runtime/pressjet.wasm");
const font = await readFile(new URL("../../crates/pressjet-engine/fonts/Archivo_400Regular.ttf", import.meta.url));
const moduleStarted = performance.now();
const module = await WebAssembly.compile(wasm);
const moduleCompileMs = performance.now() - moduleStarted;

function contract(pages) {
  return Array.from({ length: pages }, (_, index) => index === 0
    ? "<h1>Service agreement</h1><p>Example scope and payment terms.</p>"
    : `<section style="break-before:page"><h2>Annex ${index}</h2><p>Example delivery schedule.</p></section>`).join("");
}

const overflow = '<style>@page { size: A5 } .total { width: 1500pt; }</style><h1>Invoice</h1><p class="total">Total due 500.00</p>';
const form = '<h1>Intake form</h1><form><label>Applicant <input name="applicant" value="Ada"></label></form>';
const cases = [
  { name: "invoice-overflow", html: overflow, pages: 1, warning: "outside_page" },
  { name: "invoice-corrected", html: overflow.replace("1500pt", "300pt"), pages: 1 },
  ...[1, 20, 200].map((pages) => ({ name: `contract-${pages}`, html: contract(pages), pages })),
  { name: "intake-form", html: form, pages: 1, acroForm: true },
];
const renderer = createRenderer(module);
const results = [];
for (const {name, html, pages, warning, acroForm} of cases) {
  for (const [mode, instance] of [["fresh", createRenderer(module)], ["reused", renderer]]) {
    const started = performance.now();
    const full = await instance.renderHtml(html, {inspect: true});
    const renderMs = performance.now() - started;
    const page = Math.max(1, Math.ceil(pages / 2));
    const beforeInspection = performance.now();
    const selected = await instance.renderHtml(html, {inspect: true, pages: {from: page, to: page}});
    const pageInspectionMs = performance.now() - beforeInspection;
    assert.equal(full.inspection.pages.length, pages, name);
    assert.deepEqual(selected.pdf, full.pdf, name);
    assert.deepEqual(selected.inspection.pages.map(({number}) => number), [page], name);
    if (fixtureDir && mode === "reused") {
      await writeFile(join(fixtureDir, name + ".pdf"), full.pdf, {flag: "wx"});
      await writeFile(join(fixtureDir, name + ".html"), html, {flag: "wx"});
    }
    assert(full.inspection.diagnostics.some(({code}) => code === "outside_page") === Boolean(warning), name);
    if (acroForm) assert.match(Buffer.from(full.pdf).toString("latin1"), /\/AcroForm\b/);
    results.push({
      name, mode, pages, sourceSha256: digest(html), pdfSha256: digest(full.pdf),
      renderMs, pageInspectionMs, pdfBytes: full.pdf.byteLength, processPeakRssKiB: resourceUsage().maxRSS,
    });
  }
}
console.log(JSON.stringify({
  node: process.version, platform, arch, wasmSha256: digest(wasm),
  archivoRegularSha256: digest(font), moduleCompileMs, results,
}, null, 2));
