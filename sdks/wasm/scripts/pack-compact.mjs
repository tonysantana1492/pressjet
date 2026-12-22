// Check the real npm archive, including JS, adapters, types and notices.
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

const out = resolve(process.argv[2] ?? fileURLToPath(new URL("../../../target/wasm-compact/", import.meta.url)));
const [archive] = JSON.parse(execFileSync("npm", ["pack", "--ignore-scripts", "--json",
  "--pack-destination", out], { cwd: resolve(out, "package"), encoding: "utf8" }));
console.log(archive.filename, archive.size, "bytes packed,", archive.unpackedSize, "bytes installed");
if (archive.size >= 3_000_000) throw new Error("Compact npm package must be under 3 MB");
