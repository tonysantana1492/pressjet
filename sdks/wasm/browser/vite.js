import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

// For production hosts with HTTP compression. Keep Vite in charge of asset
// fingerprinting and base paths. Never modify the installed package.
export function pressjetHttp() {
  const entry = fileURLToPath(new URL("./index.js", import.meta.url)).replaceAll("\\", "/");
  let cache;
  return {
    name: "pressjet:http-wasm",
    apply: "build",
    enforce: "pre",
    configResolved(config) {
      cache = join(config.cacheDir, "pressjet");
    },
    async transform(code, id) {
      const literal = '"./engine.wasm.pjz"';
      if (id !== entry || !code.includes(literal)) return;
      const dir = dirname(id);
      const bytes = gunzipSync(await readFile(join(dir, "engine.wasm.pjz")));
      const hash = createHash("sha256").update(bytes).digest("hex").slice(0, 16);
      const file = join(cache, "engine-" + hash + ".wasm");
      await mkdir(cache, {recursive:true});
      await writeFile(file, bytes);
      const path = relative(dir, file).replaceAll("\\", "/");
      if (/^[A-Za-z]:/.test(path)) this.error("PressJet requires a Vite cache on the package drive");
      return { code: code.replace(literal, () => JSON.stringify("./" + path)), map: null };
    },
  };
}
