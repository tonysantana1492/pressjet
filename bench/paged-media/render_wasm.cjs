// Render a print-HTML fixture through the production WASI JSON interface.
const fs = require("node:fs");
const { WASI } = require("node:wasi");

async function main() {
  const [wasm, html, pdf, ...conformance] = process.argv.slice(2);
  if (!pdf) throw new Error("Usage: node render_wasm.cjs MODULE INPUT.html OUTPUT.pdf [PROFILE ...]");
  const body = { version: 1, html: fs.readFileSync(html, "utf8") };
  if (conformance.length) {
    body.conformance = conformance;
    body.created = "2026-12-08T17:00:00Z";
  }
  const request = JSON.stringify(body);
  const temporary = fs.mkdtempSync(require("node:os").tmpdir() + "/pressjet-paged-wasi-");
  const input = temporary + "/request.json";
  fs.writeFileSync(input, request);
  const stdin = fs.openSync(input, "r");
  const stdout = fs.openSync(pdf, "w");
  try {
    const wasi = new WASI({ version: "preview1", stdin, stdout, stderr: 2 });
    const module = await WebAssembly.compile(fs.readFileSync(wasm));
    const instance = await WebAssembly.instantiate(module, wasi.getImportObject());
    wasi.initialize(instance);
    if (instance.exports.pressjet_render(1) !== 0) process.exitCode = 1;
  } finally {
    fs.closeSync(stdin);
    fs.closeSync(stdout);
    fs.rmSync(temporary, { recursive: true });
  }
}

main().catch((error) => {
  process.exitCode = 1;
  console.error(error);
});
