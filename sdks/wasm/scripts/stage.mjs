import { copyFileSync, mkdirSync, readdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";
import { build } from "esbuild";

const sdk = fileURLToPath(new URL("../", import.meta.url));
const root = resolve(sdk, "../..");
const dist = resolve(sdk, "dist");
const wasm = process.env.PRESSJET_WASM_BINARY
  ?? resolve(root, "target/wasm32-wasip1/release/examples/browser_sdk.wasm");

rmSync(dist, { recursive: true, force: true });
mkdirSync(resolve(dist, "licenses"), { recursive: true });
copyFileSync(wasm, resolve(dist, "pressjet.wasm"));
for (const [source, name] of [
  ["LICENSE.md", "engine.md"],
  ["NOTICE", "NOTICE"],
  ["THIRD-PARTY-LICENSES.txt", "THIRD-PARTY-LICENSES.txt"],
  ["LICENSES/Apache-2.0.txt", "Apache-2.0.txt"],
  ["sdks/wasm/node_modules/@bjorn3/browser_wasi_shim/LICENSE-MIT", "wasi-shim.txt"],
]) {
  copyFileSync(resolve(root, source), resolve(dist, "licenses", name));
}
const fonts = resolve(root, "crates/pressjet-engine/fonts");
for (const file of readdirSync(fonts).filter((name) => name.endsWith(".txt"))) {
  copyFileSync(resolve(fonts, file), resolve(dist, "licenses", file));
}
await build({
  entryPoints: [resolve(sdk, "renderer.js")],
  bundle: true,
  format: "esm",
  target: "es2022",
  minify: true,
  outfile: resolve(dist, "renderer.js"),
});
