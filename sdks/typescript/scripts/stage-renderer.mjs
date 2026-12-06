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
    description: `PressJet native binary for Linux ${arch} (glibc 2.28 or later): PDF renderer, CLI and MCP server. Installed by the pressjet package.`,
    os: ["linux"],
    libc: ["glibc"],
  },
  musl: {
    name: `pressjet-linux-${arch}-musl`,
    description: `PressJet static native binary for Linux ${arch} (musl, Alpine and older glibc): PDF renderer, CLI and MCP server. Installed by the pressjet package.`,
    os: ["linux"],
    libc: ["musl"],
  },
  darwin: {
    name: `pressjet-darwin-${arch}`,
    description: `PressJet native binary for macOS 12 or later on ${arch === "arm64" ? "Apple silicon" : "Intel"}: PDF renderer, CLI and MCP server. Installed by the pressjet package.`,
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
  homepage: "https://pressjet.dev/docs/sdks/typescript/",
  keywords: ["pressjet", "pdf", "pdf-generation", "html-to-pdf", "cli", "mcp-server", "native-binary"],
  os,
  cpu: [arch],
  ...(libcs ? { libc: libcs } : {}),
};
await writeFile(join(destination, "package.json"), JSON.stringify(manifest, null, 2) + "\n");
await writeFile(
  join(destination, "README.md"),
  `# ${name}\n\n${description}\n\nInstall [\`pressjet\`](https://www.npmjs.com/package/pressjet) instead: npm installs the binary for your platform automatically.\n\nPressJet renders PDFs from JSON or HTML without a browser, fills templates, edits and signs PDFs, and runs e-signature workflows. [Documentation](https://pressjet.dev/docs/) · [Website](https://pressjet.dev/)\n`,
);
