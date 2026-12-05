// Assemble a platform npm package from the executable produced by the Rust release job.
import { chmod, copyFile, mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";

// `gnu` is the glibc build (pressjet-linux-<arch>), `musl` the static one (pressjet-linux-<arch>-musl)
// and `darwin` the macOS 12+ build (pressjet-darwin-<arch>).
const [arch, libc, version, executable, destination] = process.argv.slice(2);
if (
  !["x64", "arm64"].includes(arch) ||
  !["gnu", "musl", "darwin"].includes(libc) ||
  !version ||
  !executable ||
  !destination
) {
  throw new Error(
    "Usage: stage-renderer.mjs <x64|arm64> <gnu|musl|darwin> <version> <executable> <destination>",
  );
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

const platforms = {
  gnu: {
    name: `pressjet-linux-${arch}`,
    description: `Native Pressjet PDF renderer for Linux ${arch} with glibc 2.28 or later`,
    os: ["linux"],
    libc: ["glibc"],
  },
  musl: {
    name: `pressjet-linux-${arch}-musl`,
    description: `Static native Pressjet PDF renderer for Linux ${arch} (musl, Alpine and older glibc)`,
    os: ["linux"],
    libc: ["musl"],
  },
  darwin: {
    name: `pressjet-darwin-${arch}`,
    description: `Native Pressjet PDF renderer for macOS 12 or later on ${arch === "arm64" ? "Apple silicon" : "Intel"}`,
    os: ["darwin"],
  },
};
const { name, description, os, libc: libcs } = platforms[libc];
const manifest = {
  main: "index.cjs",
  name,
  version,
  description,
  license: "SEE LICENSE IN LICENSE.md",
  repository: { type: "git", url: "git+https://github.com/tonysantana1492/pressjet.git" },
  os,
  cpu: [arch],
  ...(libcs ? { libc: libcs } : {}),
};
await writeFile(join(destination, "package.json"), JSON.stringify(manifest, null, 2) + "\n");
