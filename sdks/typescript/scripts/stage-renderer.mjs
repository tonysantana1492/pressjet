// Assemble a platform npm package from the executable produced by the Rust release job.
import { chmod, copyFile, mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";

// `gnu` is the glibc build (pressjet-linux-<arch>); `musl` the static one (pressjet-linux-<arch>-musl).
const [arch, libc, version, executable, destination] = process.argv.slice(2);
if (
  !["x64", "arm64"].includes(arch) ||
  !["gnu", "musl"].includes(libc) ||
  !version ||
  !executable ||
  !destination
) {
  throw new Error("Usage: stage-renderer.mjs <x64|arm64> <gnu|musl> <version> <executable> <destination>");
}

const root = new URL("../../../", import.meta.url);
await mkdir(join(destination, "bin"), { recursive: true });
const binary = join(destination, "bin", "pressjet");
await copyFile(executable, binary);
await chmod(binary, 0o755);
for (const name of ["LICENSE.md", "NOTICE", "THIRD-PARTY-LICENSES.txt"]) {
  await copyFile(new URL(name, root), join(destination, name));
}
const fonts = "crates/pressjet-engine/fonts";
await mkdir(join(destination, fonts), { recursive: true });
for (const name of ["OFL.txt", "LIBERATION-COPYRIGHT.txt", "DEJAVU-LICENSE.txt"]) {
  await copyFile(new URL(`${fonts}/${name}`, root), join(destination, fonts, name));
}

await writeFile(join(destination, "index.cjs"), 'module.exports = require.resolve("./bin/pressjet");\n');

const manifest = {
  main: "index.cjs",
  name: libc === "gnu" ? `pressjet-linux-${arch}` : `pressjet-linux-${arch}-musl`,
  version,
  description:
    libc === "gnu"
      ? `Native Pressjet PDF renderer for Linux ${arch} with glibc 2.28 or later`
      : `Static native Pressjet PDF renderer for Linux ${arch} (musl, Alpine and older glibc)`,
  license: "SEE LICENSE IN LICENSE.md",
  repository: { type: "git", url: "git+https://github.com/tonysantana1492/pressjet.git" },
  os: ["linux"],
  cpu: [arch],
  libc: [libc === "gnu" ? "glibc" : "musl"],
};
await writeFile(join(destination, "package.json"), JSON.stringify(manifest, null, 2) + "\n");
