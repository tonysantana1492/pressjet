// Build the print-only npm archive and a directory ready for static hosting.
// Run separately from prepack. Never overwrite the full SDK's dist directory.
import { build } from "esbuild";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, brotliDecompressSync, constants } from "node:zlib";

const sdk = fileURLToPath(new URL("../", import.meta.url));
const root = resolve(sdk, "../..");
const binary = resolve(process.argv[2] ?? resolve(root, "target/wasm32-wasip1/release/pressjet_wasm.wasm"));
const out = resolve(process.argv[3] ?? resolve(root, "target/wasm-compact"));
const pkg = resolve(out, "package");
const assets = resolve(out, "assets");
const fonts = resolve(root, "crates/pressjet-engine/fonts");
const wasm = readFileSync(binary);
const engine = new WebAssembly.Module(wasm);
if (!WebAssembly.Module.imports(engine).some(i => i.module === "pressjet" && i.name === "font")) {
  throw new Error("Build pressjet-wasm with --features compact first");
}

function copy(from, to) {
  mkdirSync(dirname(to), { recursive: true });
  copyFileSync(from, to);
}
const manifest = Object.create(null);
const dictionaries = resolve(process.argv[4] ?? resolve(out, "../patterns.wasm"));
const patterns = readFileSync(dictionaries);
if (!WebAssembly.Module.imports(engine).some(i => i.module === "pressjet" && i.name === "hyphenate") ||
    !WebAssembly.Module.exports(new WebAssembly.Module(patterns)).some(e => e.name === "pressjet_breaks")) {
  throw new Error("Build matching compact and patterns reactors");
}
// Optional split builds derive all language aliases from the Rust reactors.
// Fail packaging if the selected packs do not exactly partition the full set.
function supported(bytes) {
  const module = new WebAssembly.Module(bytes);
  const imports = Object.fromEntries(WebAssembly.Module.imports(module).map(({name}) =>
    [name, () => { throw new Error("Unexpected WASI call during language probe"); }]));
  const { pressjet_supports } = new WebAssembly.Instance(module, { wasi_snapshot_preview1: imports }).exports;
  const languages = [];
  for (let a = 97; a <= 122; a++) for (let b = 97; b <= 122; b++) {
    const iso = a | (b << 8);
    if (pressjet_supports(iso)) languages.push(iso);
  }
  return languages;
}
const packs = process.argv[5];
const names = packs ? ["patterns-common.wasm", "patterns-other.wasm"] : ["patterns.wasm"];
const missing = packs && new Set(supported(patterns));
if (packs) manifest.languages = {};
for (const name of names) {
  const source = packs ? resolve(packs, name) : dictionaries;
  const bytes = readFileSync(source);
  if (packs) for (const iso of supported(bytes)) {
    if (!missing.delete(iso)) throw new Error("Unexpected or duplicate language " + iso);
    manifest.languages[iso] = name;
  }
  manifest[name] = [bytes.length, createHash("sha256").update(bytes).digest("hex")];
  copy(source, resolve(assets, name));
}
if (missing?.size) throw new Error("Missing languages " + [...missing]);
writeFileSync(resolve(assets, "patterns.json"), JSON.stringify(names));
// Browser fallback assets are separate from the faces installed in the
// pinned Chromium reference image. Both sets use flat names at runtime.
for (const directory of [fonts, resolve(fonts, "browser")]) {
  for (const name of readdirSync(directory).sort()) {
    if (name.endsWith(".ttf")) {
      const bytes = readFileSync(resolve(directory, name));
      manifest[name] = [bytes.length, createHash("sha256").update(bytes).digest("hex")];
      copy(resolve(directory, name), resolve(assets, "fonts", name));
    } else if (name.endsWith(".txt")) {
      copy(resolve(directory, name), resolve(assets, "fonts", name));
      copy(resolve(directory, name), resolve(pkg, "licenses", name));
    }
  }
}
for (const path of ["LICENSE.md", "NOTICE", "THIRD-PARTY-LICENSES.txt", "LICENSES/Apache-2.0.txt"]) {
  copy(resolve(root, path), resolve(pkg, path));
}
copy(resolve(sdk, "node_modules/@bjorn3/browser_wasi_shim/LICENSE-MIT"), resolve(pkg, "licenses/wasi-shim.txt"));
copy(resolve(sdk, "COMPACT.md"), resolve(pkg, "README.md"));
const metadata = JSON.parse(readFileSync(resolve(sdk, "package.json")));
const { version, repository, peerDependencies, peerDependenciesMeta } = metadata;
const entries = {
  ".": { types: "./index.d.ts", import: "./index.js" },
  "./engine.wasm.br": "./engine.wasm.br",
};
for (const name of ["react", "preact", "svelte", "vue", "react-pdf"]) {
  for (const ext of [".d.ts", ".js"]) {
    const path = "frameworks/" + name + ext;
    copy(resolve(sdk, path), resolve(pkg, path));
  }
  entries["./" + name] = metadata.exports["./" + name];
}
writeFileSync(resolve(pkg, "package.json"), JSON.stringify({
  name: "@pressjet/wasm-compact", version, type: "module", repository,
  license: "SEE LICENSE IN LICENSE.md", exports: entries, peerDependencies, peerDependenciesMeta,
}, null, 2));
copy(resolve(sdk, "compact.d.ts"), resolve(pkg, "index.d.ts"));
await build({
  define: { PRESSJET_REACTOR: "true", PRESSJET_PRINT_ONLY: "true" },
  entryPoints: [resolve(sdk, "compact.js")], bundle: true, minify: true, format: "esm", target: "es2022",
  outfile: resolve(pkg, "index.js"),
  plugins: [{
    name: "built-in-fonts",
    setup(build) {
      build.onResolve({ filter: /^pressjet:font-manifest$/ }, args => ({ path: args.path, namespace: "fonts" }));
      build.onLoad({ filter: /.*/, namespace: "fonts" }, () => ({ contents: JSON.stringify(manifest), loader: "json" }));
    },
  }],
});
const compress = data => brotliCompressSync(data, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } });
const target = resolve(pkg, "engine.wasm.br");
// Reuse a previous compression only for identical input.
let packed;
try {
  const previous = readFileSync(target);
  if (brotliDecompressSync(previous).equals(wasm)) packed = previous;
} catch { /* No prior artifact. */ }
packed ??= compress(wasm);
writeFileSync(target, packed);
copy(target, resolve(assets, "engine.wasm.br"));
copy(binary, resolve(assets, "engine.wasm"));
const host = compress(readFileSync(resolve(pkg, "index.js"))).length;
console.log({ wasm: wasm.length, brotli: packed.length, host, totalBeforeFonts: packed.length + host });
