// Run in its own Node process after compact.mjs. Keep the original compact
// build intact. Only pack-browser.mjs with PRESSJET_SPLIT=1 uses this output.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, rmSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { basename, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const out = resolve(process.argv[2]);
const dest = resolve(out, "split");
mkdirSync(dest, { recursive: true });
const file = (name) => resolve(dest, name);
const source = resolve(out, "assets/engine.wasm");
// A failed rebuild must not leave an old manifest that can still be packed.
rmSync(file("hashes.json"), { force: true });
const tools = process.env.BINARYEN_BIN;
const run = (tool, ...args) =>
  execFileSync(tools ? resolve(tools, tool) : tool, ["--all-features", ...args], { stdio: "inherit" });
run("wasm-split", "--instrument", source, "-o", file("profile.wasm"));
const { createCompactRenderer } = await import(pathToFileURL(resolve(out, "package/index.js")));
const instrumented = await WebAssembly.compile(readFileSync(file("profile.wasm")));
let instance;
// Capture the live profiling instance only in this isolated build process.
// Dictionary modules may be instantiated by the same host.
const instantiate = WebAssembly.instantiate;
WebAssembly.instantiate = async (module, imports) => {
  const guest = await instantiate(module, imports);
  if (module === instrumented) {
    if (instance)
      throw new Error("Profile lost across instances. Enable JSPI and use smaller training documents.");
    instance = guest;
  }
  return guest;
};
try {
  const renderer = createCompactRenderer(instrumented, {
    readFont: (name) => readFileSync(resolve(out, "assets/fonts", name)),
    readPatterns: (name) => readFileSync(resolve(out, "assets", name)),
  });
  const corpus = resolve("bench/fidelity/browser");
  for (const item of readdirSync(corpus)
    .filter((n) => n.endsWith(".html"))
    .sort()) {
    await renderer.renderHtml(readFileSync(resolve(corpus, item), "utf8"));
  }
  // Exercise static markup with external style rules, repeated pages,
  // numeric columns, inline colors and international text.
  const row =
    '<tr><td style="width:200pt;background-color:#ddeeff"><div>Descripción</div></td><td>€ 123.45</td></tr>';
  const stylesheets = [
    '@page{size:612pt 792pt;margin:36pt} body{font:10pt/20pt "Liberation Sans",sans-serif;color:#123456} section+section{break-before:page} table{width:500pt;border-collapse:collapse;table-layout:fixed} td{padding:0;height:20pt}td div{padding-left:5pt}',
  ];
  await renderer.renderHtml(
    ("<section><div>Order</div><table><tbody>" + row.repeat(25) + "</tbody></table></section>").repeat(3),
    { stylesheets },
  );
  await renderer.renderHtml("<h1>Résumé</h1><p>International printing</p>");
  const rules = [
    '@page { size: letter; margin: 32pt } html, body {margin:0; padding:0; font-size:11pt; line-height:19pt; font-family:"Liberation Sans",sans-serif; color:#123456} .heading {font-size:18pt;line-height:26pt} .note {margin:6pt 0} * {print-color-adjust:exact} table {font-family:"Liberation Sans",sans-serif;font-size:10pt;line-height:16pt;width:510pt;table-layout:fixed;border-collapse:collapse} td {padding:0;height:18pt} td div{padding-left:4pt} section + section {break-before:page}',
  ];
  const cells = ["Number", "Services provided", "Qty", "Cost", "Total"];
  const sheet =
    '<section><div class="heading">Statement 2026</div><div class="note">Información mensual / Décembre</div><table><tbody>' +
    Array.from(
      { length: 30 },
      (_, i) =>
        "<tr>" +
        cells
          .map(
            (v, j) =>
              '<td style="width:' +
              (j === 1 ? 190 : 80) +
              "pt;background-color:" +
              (i % 2 ? "#eeeaff" : "#ffffff") +
              '"><div>' +
              (i === 0 ? v : ["R-" + i, "Reparación de impresoras y equipos", i, "10.50", "20.00"][j]) +
              "</div></td>",
          )
          .join("") +
        "</tr>",
    ).join("") +
    '</tbody></table><div class="note">Total EUR 1000.00</div></section>';
  for (const count of [1, 5, 11]) await renderer.renderHtml(sheet.repeat(count), { stylesheets: rules });
  const body = "<h2>Work order</h2><p><strong>Service:</strong> Repairs and Maintenance</p>";
  for (const display of ["grid", "flex"]) {
    await renderer.renderHtml(
      '<div style="display:' +
        display +
        ';grid-template-columns:1fr 1fr;gap:8px">' +
        ("<div>" + body + "</div>").repeat(12) +
        "</div>",
    );
  }
  await renderer.renderHtml(
    '<style>body{font:13px/1.4 "Liberation Sans",sans-serif}table{width:100%;border-collapse:collapse} td,th{border:1px solid #555;padding:5px} th{background:#ddd;text-align:left}</style><table><thead><tr><th>Code</th><th>Description</th></tr></thead><tbody>' +
      "<tr><td>123</td><td>Monthly charges and accounts receivable</td></tr>".repeat(100) +
      "</tbody></table>",
  );
  await renderer.renderHtml(
    '<section style="break-inside:avoid"><h2>Options</h2><p><input type=checkbox checked>Yes<input type=radio name=q>No</p></section>'.repeat(
      32,
    ),
  );
  await renderer.renderHtml('<p lang="en" style="width:45pt;hyphens:auto">internationalization</p>');
  // Vary the page boundary relative to each block and control baseline.
  for (const size of [10, 12, 15, 17]) {
    const paper =
      "<style>@page{size:letter;margin:0.45in} body{font:" +
      size +
      'px/1.35 "Liberation Sans",sans-serif}p,h2{margin:0.3em 0} h2{font-size:16px}</style>';
    const list = (fn) => Array.from({ length: 90 }, (_, i) => fn(i)).join("");
    await renderer.renderHtml(
      paper +
        "<h1>Record</h1>" +
        list(
          (i) =>
            '<p><input type="checkbox" ' +
            (i % 2 ? "checked" : "") +
            "> Selection " +
            i +
            ' <input type="radio" name="group' +
            i +
            '"> In stock <input type="radio" name="group' +
            i +
            '"> Out</p>',
        ) +
        "<p>Approved</p>",
    );
    await renderer.renderHtml(
      paper +
        "<h1>Handbook</h1>" +
        list(
          (i) =>
            '<section style="break-inside:avoid"><h2>Part ' +
            i +
            "</h2><p><strong>Contents</strong> " +
            "Preparation requirements and quality control information for storage and shipping. ".repeat(
              (i % 3) + 1,
            ) +
            "</p></section>",
        ) +
        "<p>Appendix</p>",
    );
  }
  // Exercise multi-page lists and wrapping in narrow columns. Vary the
  // amount of available space independently of the verification corpus.
  for (const width of [310, 487]) {
    const css =
      "<style>@page{size:" +
      width +
      'pt 440pt;margin:18pt}body{font:12px/1.5 "Liberation Sans",sans-serif}p{margin:5px 0}</style>';
    const text = "Review the delivery instructions and confirm the items received. ";
    const entries = (make) => Array.from({ length: 55 }, (_, i) => make(i)).join("");
    await renderer.renderHtml(
      css +
        entries(
          (i) =>
            '<div style="display:flex;justify-content:space-between"><span>Quantity ' +
            i +
            "</span><span>" +
            i +
            " kg</span></div>",
        ),
    );
    await renderer.renderHtml(
      css +
        entries(
          (i) =>
            '<p><input type="checkbox" ' +
            (i % 3 ? "checked" : "") +
            "> Accept " +
            i +
            ' <input type="radio" name="choice' +
            i +
            '"> Defer</p>',
        ),
    );
    await renderer.renderHtml(
      css +
        entries(
          (i) =>
            '<section style="break-inside:avoid"><h3>Instructions ' +
            i +
            "</h3><p><b>Note</b> " +
            text.repeat((i % 4) + 1) +
            "</p></section>",
        ),
    );
    await renderer.renderHtml(
      css +
        '<div style="display:grid;grid-template-columns:1fr 1fr;gap:6px">' +
        entries((i) => "<p><b>Package " + i + "</b> " + text.repeat((i % 3) + 1) + "</p>") +
        "</div>",
    );
  }
} finally {
  WebAssembly.instantiate = instantiate;
}
// Reserve fresh pages outside the guest heap for Binaryen's profile.
const { memory, __write_profile } = instance.exports;
const size = __write_profile(0, 0);
if (!(size > 0)) throw new Error("Empty printer profile");
const ptr = memory.grow(Math.ceil(size / 65536)) * 65536;
if (__write_profile(ptr, size) !== size) throw new Error("Incomplete profile");
writeFileSync(file("profile.data"), new Uint8Array(memory.buffer, ptr, size));
run(
  "wasm-split",
  source,
  "--profile",
  file("profile.data"),
  "-o1",
  file("engine.wasm"),
  "-o2",
  file("extension.wasm"),
);
// Binaryen emits thousands of placeholder imports. Keep type-correct Wasm
// stubs in the module and cross the JS boundary through one throwing hook.
// Fail closed if a future Binaryen changes the WAT format.
const core = file("engine.wasm");
const placeholderImports = () =>
  WebAssembly.Module.imports(new WebAssembly.Module(readFileSync(core))).filter(
    (i) => i.module === "placeholder",
  );
const expected = placeholderImports().length;
let replaced = 0;
const text = file("core.wat");
const stub = file("stub.wasm");
try {
  run("wasm-dis", core, "-o", text);
  const wat = readFileSync(text, "utf8")
    .replace(/^ \(import "placeholder" "\d+" \(func (\S+) (.+)\)\)$/gm, (_, name, type) => {
      replaced++;
      return " (func " + name + " " + type + " (call $defer) (unreachable))";
    })
    .replace(" (import ", ' (import "placeholder" "load" (func $defer))\n (import ');
  if (!expected || replaced !== expected) throw new Error("Unexpected Binaryen placeholder format");
  writeFileSync(text, wat);
  run("wasm-as", text, "-o", stub);
  run("wasm-opt", stub, "--duplicate-function-elimination", "-o", core);
  const imports = placeholderImports();
  if (imports.length !== 1 || imports[0].name !== "load") throw new Error("Unexpected split imports");
} finally {
  for (const path of [text, stub]) rmSync(path, { force: true });
}
const hashes = {};
for (const path of [source, file("engine.wasm"), file("extension.wasm")]) {
  const bytes = readFileSync(path);
  if (!WebAssembly.validate(bytes)) throw new Error("Invalid module " + path);
  hashes[path === source ? "original" : basename(path)] = createHash("sha256").update(bytes).digest("hex");
}
writeFileSync(file("hashes.json"), JSON.stringify(hashes));
