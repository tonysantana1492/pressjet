// Every playground example must render in the browser engine, with no findings in its
// inspection report, and keep the page count that shows what it is for.
import { test } from "node:test";
import assert from "node:assert/strict";
import { playgroundCatalog, renderExample } from "../render-example.mjs";

const MIN_PAGES = {
  "html/invoice": 3,
  "html/quarterly-report": 6,
  "html/contract": 4,
  "html/intake-form": 2,
  "html/badge-sheet": 2,
  "html/resume": 2,
  "html/field-guide": 8,
};

const catalog = await playgroundCatalog();
for (const mode of ["html", "json"]) {
  for (const { id } of catalog[mode]) {
    test(`${mode}/${id} renders cleanly`, async () => {
      const { pdf, inspection, diagnostics = [] } = await renderExample(catalog, mode, id);
      assert.ok(pdf.byteLength > 1000);
      const findings = (inspection?.diagnostics ?? diagnostics).map((d) => d.message);
      assert.deepEqual(findings, [], `${mode}/${id} has findings`);
      assert.ok(inspection.pages.length >= (MIN_PAGES[`${mode}/${id}`] ?? 1), `${mode}/${id} pages`);
    });
  }
}

test("the fillable form keeps its fields", async () => {
  const { pdf } = await renderExample(catalog, "html", "intake-form");
  const widgets = Buffer.from(pdf).toString("latin1").match(/\/Subtype\s*\/Widget/g) ?? [];
  assert.ok(widgets.length >= 50, `expected at least 50 form widgets, got ${widgets.length}`);
});

test("the contract has two signature fields", async () => {
  const { pdf } = await renderExample(catalog, "html", "contract");
  const signatures = Buffer.from(pdf).toString("latin1").match(/\/FT\s*\/Sig/g) ?? [];
  assert.equal(signatures.length, 2);
});
