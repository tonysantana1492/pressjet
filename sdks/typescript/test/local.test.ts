import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { document, image, page } from "pressjet";
import { renderLocal } from "pressjet/local";
import { VERSION } from "../src/version.js";
import { expect, it } from "vitest";
import { INVOICE_PNG } from "./fixtures.js";
import { buildInvoice } from "./invoice.js";
import { InvoiceJsx } from "./invoice-jsx.js";
import { buildVerified } from "./verified.js";
import { VerifiedJsx } from "./verified-jsx.js";

const binaryPath = process.env.PRESSJET_TEST_BINARY;

it("explains how to supply a missing executable", async () => {
  const missing = renderLocal(buildInvoice(), { binaryPath: "/missing/pressjet" });
  await expect(missing).rejects.toThrow("PRESSJET_BINARY");
  await expect(missing).rejects.toThrow(`pressjet-linux-${process.arch}-musl@${VERSION}`);
});

it.skipIf(!binaryPath)("exports the same PDF from builders and JSX", async () => {
  const options = { binaryPath: binaryPath! };
  const [built, jsx] = await Promise.all([
    renderLocal(buildInvoice(), options),
    renderLocal(InvoiceJsx(), options),
  ]);
  expect(Buffer.from(built.subarray(0, 5)).toString()).toBe("%PDF-");
  expect(Buffer.compare(built, jsx)).toBe(0);
});

it.skipIf(!binaryPath)(
  "exports barcodes and a verification code the same from builders and JSX",
  async () => {
    const options = { binaryPath: binaryPath! };
    const [built, jsx] = await Promise.all([
      renderLocal(buildVerified(), options),
      renderLocal(VerifiedJsx(), options),
    ]);
    expect(Buffer.from(built.subarray(0, 5)).toString()).toBe("%PDF-");
    expect(Buffer.compare(built, jsx)).toBe(0);
  },
);

it.skipIf(!binaryPath)("refuses a filesystem image path and accepts its embedded bytes", async () => {
  const folder = await mkdtemp(join(tmpdir(), "pressjet-local-"));
  try {
    const path = join(folder, "logo.png");
    await writeFile(path, INVOICE_PNG);
    const makeDocument = (src: string | Uint8Array) => document({}, page({}, image({ src })));
    const options = { binaryPath: binaryPath! };
    await expect(renderLocal(makeDocument(path), options)).rejects.toThrow(
      "/properties/src: Invalid binary content",
    );
    expect((await renderLocal(makeDocument(INVOICE_PNG), options)).length).toBeGreaterThan(0);
  } finally {
    await rm(folder, { recursive: true, force: true });
  }
});

it.skipIf(!binaryPath)("cancels an active local render", async () => {
  const controller = new AbortController();
  const result = renderLocal(buildInvoice(), { binaryPath: binaryPath!, signal: controller.signal });
  controller.abort();
  await expect(result).rejects.toMatchObject({ name: "AbortError" });
});
