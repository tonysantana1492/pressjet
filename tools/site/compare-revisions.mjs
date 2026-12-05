// Emit the same text comparison used by the Template Builder. Requires Poppler's pdftotext.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import { comparePageText } from "../../web/template-builder/compare-model.mjs";

const files = process.argv.slice(2);
if (files.length !== 2) {
  console.error("Usage: node tools/site/compare-revisions.mjs BASELINE.pdf CURRENT.pdf");
  process.exit(2);
}
try {
  const [before, after] = files.map(path => {
    if (statSync(path).size > 16 * 1024 * 1024) throw new Error("Each comparison PDF must be 16 MiB or smaller.");
    const bytes = readFileSync(path);
    const pdf = execFileSync("pdftotext", ["-enc", "UTF-8", "-", "-"], {
      encoding: "utf8", input: bytes, maxBuffer: 2 * 1024 * 1024, timeout: 30_000,
    });
    const pages = pdf.split("\f");
    if (pages.at(-1) === "") pages.pop();
    return { pages, sha256: createHash("sha256").update(bytes).digest("hex") };
  });
  const comparison = comparePageText(before.pages, after.pages);
  console.log(JSON.stringify({
    ...comparison, revisions: {before: before.sha256, after: after.sha256}, visual: {}, comments: [],
  }, null, 2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
