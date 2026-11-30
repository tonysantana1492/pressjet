import { execFileSync, spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { renderLocal } from "pressjet/local";
import { expandTemplate } from "pressjet/template";
import { expect, it } from "vitest";

const binary = process.env.PRESSJET_TEST_BINARY;
const examples = new URL("../../../docs/agents/examples/", import.meta.url);
const template = fileURLToPath(new URL("invoice.template.json", examples));
const data = fileURLToPath(new URL("invoice.data.json", examples));

it.skipIf(!binary)("checks and renders the same flowing invoice as the SDK", async () => {
  const report = execFileSync(binary!, ["template", "check", template, data], { encoding: "utf8" });
  expect(JSON.parse(report)).toEqual({ ok: true, pageCount: 2, diagnostics: [], omitted: 0 });
  const native = execFileSync(binary!, ["template", "render", template, data, "-"]);
  const layout = expandTemplate(
    JSON.parse(readFileSync(template, "utf8")),
    JSON.parse(readFileSync(data, "utf8")),
  );
  expect(Buffer.compare(native, await renderLocal(layout, { binaryPath: binary! }))).toBe(0);
});

it.skipIf(!binary)("returns a failing status and bounded diagnostics for an invalid layout", () => {
  const children = Array.from({ length: 5 }, () => ["text", { style: { display: "unsupported" } }, "x"]);
  const result = spawnSync(binary!, ["template", "check", "-", data], {
    input: JSON.stringify({ v: 1, root: ["document", ["page", ...children]] }),
    encoding: "utf8",
  });
  expect(result.status).toBe(1);
  const report = JSON.parse(result.stdout);
  expect(report.ok).toBe(false);
  expect(report.diagnostics).toHaveLength(3);
  expect(report.diagnostics.map((entry: { severity: string }) => entry.severity)).toEqual([
    "error",
    "warning",
    "warning",
  ]);
  expect(report.omitted).toBe(3);
});
