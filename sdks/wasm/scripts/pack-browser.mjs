// A single install for bundler users. The compact build remains available
// for applications that manage their own static files.
import { createHash } from "node:crypto";
import { build } from "esbuild";
import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, readdirSync, writeFileSync } from "node:fs";
import { gunzipSync, gzipSync } from "node:zlib";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const sdk = fileURLToPath(new URL("../", import.meta.url));
const out = resolve(process.argv[2] ?? resolve(sdk, "../../target/wasm-compact"));
const compact = resolve(out, "package");
const assets = resolve(out, "assets");
const routes = resolve(assets, "patterns.json");
const dictionaries = existsSync(routes) ? JSON.parse(readFileSync(routes)) : ["patterns.wasm"];
const editor = process.argv[3];
const packedEngine = process.env.PRESSJET_PACK_ENGINE === "gzip";
const split = process.env.PRESSJET_SPLIT === "1";
const hashes = split && JSON.parse(readFileSync(resolve(out,"split/hashes.json")));
function verify(path, key) {
  if (createHash("sha256").update(readFileSync(path)).digest("hex") !== hashes[key]) {
    throw new Error("Stale split module. Run split-printer.mjs again.");
  }
}
if (split) {
  if (!packedEngine) throw new Error("Split packaging requires PRESSJET_PACK_ENGINE=gzip");
  verify(resolve(assets,"engine.wasm"),"original");
  for (const name of ["engine.wasm","extension.wasm"]) verify(resolve(out,"split",name),name);
}
const extensions = split ? ["extension.wasm"] : [];
const pkg = resolve(out, editor ? "browser-edit" : "browser");
mkdirSync(pkg, { recursive: true });
cpSync(resolve(sdk, "browser"), pkg, { recursive: true });
for (const name of ["LICENSE.md", "LICENSES", "NOTICE", "THIRD-PARTY-LICENSES.txt", "licenses"]) {
  cpSync(resolve(compact, name), resolve(pkg, name), { recursive: true });
}
copyFileSync(resolve(compact, "index.js"), resolve(pkg, "runtime.js"));
copyFileSync(resolve(compact, "index.d.ts"), resolve(pkg, "runtime.d.ts"));
const { version, repository, license, peerDependencies } = JSON.parse(readFileSync(resolve(compact, "package.json")));
const entry = name => ({ types: `./${name}.d.ts`, import: `./${name}.js` });
writeFileSync(resolve(pkg, "package.json"), JSON.stringify({
  name: "@pressjet/wasm-browser", version, repository, license, type: "module",
  exports: { ".": entry("index"), "./vite": entry("vite"), "./react": entry("react"), ...(editor ? { "./edit": entry("edit") } : {}) },
  imports: { "#reader": { browser: "./web.js", node: "./node.js", default: "./web.js" } },
  files: [...(editor ? ["editor.wasm.pjz"] : []), "*.js", "*.d.ts", packedEngine ? "engine.wasm.pjz" : "engine.wasm", ...[...extensions, ...dictionaries].map(name => name + ".pjz"), "fonts/*.ttf.pjz",
    "LICENSES", "NOTICE", "THIRD-PARTY-LICENSES.txt", "licenses"],
  peerDependencies: { react: peerDependencies.react, "react-dom": peerDependencies["react-dom"] },
  peerDependenciesMeta: { react: { optional: true }, "react-dom": { optional: true } },
}, null, 2));
// Literal URL expressions let bundlers find, fingerprint and rebase each
// asset. Keep them out of the entry chunk and never inline binary data.
const files = ["engine.wasm", ...extensions, ...dictionaries, ...readdirSync(resolve(assets, "fonts"))
  .filter(name => name.endsWith(".ttf")).sort().map(name => "fonts/" + name)];
mkdirSync(resolve(pkg, "fonts"), { recursive: true });
// Optional release compression. The decoder and file format stay the same.
function compress(source) {
  const bytes = readFileSync(source);
  if (!process.env.ZOPFLI) return gzipSync(bytes, { level: 9 });
  // Spend extra build time only on independently cacheable assets.
  const iterations = source.endsWith(".tar") ? 5 : bytes.length > 2_000_000 ? 10 : 20;
  const packed = execFileSync(process.env.ZOPFLI, ["--i" + iterations, "-c", source], { maxBuffer: 32 << 20 });
  if (!gunzipSync(packed).equals(bytes)) throw new Error("Invalid compressed file " + source);
  return packed;
}

const options = { bundle:true, minify:true, format:"esm", target:"es2022" };
if (editor) {
  appendFileSync(resolve(pkg, "index.d.ts"), readFileSync(resolve(sdk, "edit/universal.d.ts")));
  appendFileSync(resolve(pkg, "index.d.ts"), '\nexport * from "./edit.js";\n');
  const module = new WebAssembly.Module(readFileSync(editor));
  const names = WebAssembly.Module.exports(module).map(e => e.name);
  if (!names.includes("pressjet_pdf_query") || !names.includes("pressjet_edit_pdf") || names.includes("pressjet_render")) {
    throw new Error("Build the standalone editor with --no-default-features --features editor");
  }
  copyFileSync(resolve(sdk,"edit/edit.d.ts"),resolve(pkg,"edit.d.ts"));
  // The entry contains the small loader only. Fetch the WASI adapter and
  // compile the reactor in parallel on the first edit, never on import.
  rmSync(resolve(pkg,"load-editor.js"), {force:true});
  copyFileSync(resolve(sdk,"index.d.ts"),resolve(pkg,"editor-runtime.d.ts"));
  writeFileSync(resolve(pkg,"editor.wasm.pjz"), compress(resolve(editor)));
  await build({
    ...options, entryPoints:[resolve(sdk, "renderer.js")],
    define:{ PRESSJET_REACTOR: "true", PRESSJET_EDITOR_ONLY:"true" }, outfile:resolve(pkg,"editor-runtime.js"),
  });
  writeFileSync(resolve(pkg,"edit.js"),
    'export {prepareEditor,releaseEditor,readForm,inspectPdf,extractAttachment,editPdf} from "./index.js";\n');
}
await build({
  ...options, entryPoints:[resolve(sdk, editor ? "edit/universal.js" : "browser/index.js")],
  define:{ PRESSJET_ENGINE_FILE:JSON.stringify(packedEngine ? "./engine.wasm.pjz" : "./engine.wasm") },
  external:["#reader", "./editor-runtime.js", "./load.js", "./react.js"],
  outfile: resolve(pkg,"index.js"),
});
rmSync(resolve(pkg,packedEngine ? "engine.wasm" : "engine.wasm.pjz"), {force:true});
if (!split) rmSync(resolve(pkg, "extension.wasm.pjz"), {force:true});
const entries = files.map(path => {
  const source = split && (path === "engine.wasm" || extensions.includes(path))
    ? resolve(out, "split", path) : resolve(assets, path);
  // Keep the engine streamable. Store each cold asset independently so a
  // first export can read a single face without inflating the whole set.
  const file = !packedEngine && path === "engine.wasm" ? path : path + ".pjz";
  if (file === path) copyFileSync(source, resolve(pkg, file));
  else writeFileSync(resolve(pkg, file), compress(source));
  if (path === "engine.wasm") return "";
  return `  "${path.split("/").pop()}": () => new URL("./${file}", import.meta.url),`;
});
writeFileSync(resolve(pkg, "urls.js"), `export const extensionHash = ${JSON.stringify(split ? hashes["extension.wasm"] : null)};\nexport const urls = {\n${entries.join("\n")}\n};\n`);
const [archive] = JSON.parse(execFileSync("npm", ["pack", "--ignore-scripts", "--json",
  "--pack-destination", out], { cwd: pkg, encoding: "utf8" }));
// Preserve npm's tar entries, ordering and modes. Recompress only the
// transport layer. No postinstall script or client-side decoder is needed.
if (process.env.ZOPFLI) {
  const temp = mkdtempSync(resolve(tmpdir(), "pressjet-pack-"));
  try {
    const tar = resolve(temp, "package.tar");
    const file = resolve(out, archive.filename);
    writeFileSync(tar, gunzipSync(readFileSync(file)));
    const packed = compress(tar);
    if (packed.length < archive.size) {
      writeFileSync(file, packed);
      archive.size = packed.length;
    }
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}
console.log(archive.filename, archive.size, "bytes packed,", archive.unpackedSize, "bytes installed");
