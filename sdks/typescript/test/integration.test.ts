import { createHash } from "node:crypto";
import { ErrorCode, Pressjet, PressjetError, type DocumentNode, type Flow } from "pressjet";
import { describe, expect, it } from "vitest";
import { readFixtureJson } from "./fixtures.js";
import { buildInvoice } from "./invoice.js";
import { buildVerified } from "./verified.js";

const url = process.env.PRESSJET_TEST_URL;
const apiKey = process.env.PRESSJET_TEST_API_KEY;
const PNG_SIGNATURE = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

function startsWithPdf(bytes: Uint8Array): boolean {
  return new TextDecoder().decode(bytes.subarray(0, 5)) === "%PDF-";
}

function isFlow(value: unknown): value is Flow {
  return (
    typeof value === "object" &&
    value !== null &&
    "page" in value &&
    "defaults" in value &&
    "commands" in value
  );
}

// JSON with object keys sorted and no whitespace, as the engine digests a source.
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (typeof value === "object" && value !== null) {
    const entries = Object.entries(value).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonical(item)}`).join(",")}}`;
  }
  return JSON.stringify(value);
}

// The digest a verification code carries: SHA-256 of the canonical source without its
// `verification` property, first 16 bytes, base64url.
function sourceDigest(document: DocumentNode): string {
  const { verification: _verification, ...properties } = document.properties;
  const text = canonical({ ...document, properties });
  return createHash("sha256").update(text).digest().subarray(0, 16).toString("base64url");
}

describe.skipIf(!url || !apiKey)("integration", () => {
  const pressjet = new Pressjet({ baseUrl: url, apiKey });
  const flow = readFixtureJson("terms.flow.json");
  if (!isFlow(flow)) throw new Error("terms.flow.json is not a flow");

  it("generates the invoice fixture", async () => {
    expect(startsWithPdf(await pressjet.generate(buildInvoice()))).toBe(true);
  });

  it("previews with PNG bytes per page", async () => {
    const preview = await pressjet.preview(buildInvoice(), { scale: 0.5 });
    expect(startsWithPdf(preview.pdf)).toBe(true);
    expect(preview.totalPages).toBeGreaterThanOrEqual(2);
    expect(preview.pages).toHaveLength(preview.totalPages);
    for (const image of preview.pages) {
      expect([...image.png.subarray(0, 8)]).toEqual(PNG_SIGNATURE);
      expect(image.width).toBeGreaterThan(0);
    }
  });

  it("checks a document against the conformance report", async () => {
    expect((await pressjet.check(buildInvoice())).ok).toBe(true);
    const { dropped, ...report } = await pressjet.check(readFixtureJson("defects.document.json"));
    expect(dropped).toBe(0);
    expect(report).toEqual(readFixtureJson("defects.report.json"));
  });

  it("renders and checks barcodes and a verification code", async () => {
    expect(startsWithPdf(await pressjet.generate(buildVerified()))).toBe(true);
    const report = await pressjet.check(buildVerified());
    expect(report.ok).toBe(true);
    expect(report.pageCount).toBe(1);
  });

  it("verifies an unsigned code against its source document", async () => {
    const source = buildVerified();
    const code = `PJV1:OH-2026-0417:${sourceDigest(source)}:1/1`;
    expect(await pressjet.verify(code, { layout: source })).toEqual({
      valid: true,
      id: "OH-2026-0417",
      digest: sourceDigest(source),
      page: 1,
      totalPages: 1,
      signature: "absent",
      documentMatches: true,
    });
    const changed = { ...source, properties: { ...source.properties, title: "Changed" } };
    expect(await pressjet.verify(code, { layout: changed })).toMatchObject({
      valid: false,
      documentMatches: false,
    });
    expect(await pressjet.verify(`PJV1:OH-2026-0417:${sourceDigest(source)}:2/1`)).toMatchObject({
      valid: false,
      page: 2,
      totalPages: 1,
    });
    const stranger = await pressjet.verify("hello");
    expect(stranger.valid).toBe(false);
    expect(stranger.reason).toEqual(expect.any(String));
  });

  it("draws the terms flow, merges and rasterizes", async () => {
    const terms = await pressjet.draw(flow);
    expect(startsWithPdf(terms)).toBe(true);
    const invoice = await pressjet.generate(buildInvoice());
    const withAppendix = await pressjet.draw(flow, [invoice]);
    expect(startsWithPdf(withAppendix)).toBe(true);
    const merged = await pressjet.merge([invoice, terms]);
    expect(startsWithPdf(merged)).toBe(true);
    const raster = await pressjet.rasterize(merged, { scale: 0.25, maximumPages: 1 });
    expect(raster.totalPages).toBe(4);
    expect(raster.pages).toHaveLength(1);
    expect([...(raster.pages[0]?.png.subarray(0, 8) ?? [])]).toEqual(PNG_SIGNATURE);
  });

  it("overlays a mark on every page", async () => {
    const invoice = await pressjet.generate(buildInvoice());
    const marked = await pressjet.overlay(invoice, [
      {
        pages: "all",
        width: 300,
        height: 80,
        content: { type: "text", properties: { style: { fontSize: 48 } }, children: ["VOIDED"] },
      },
    ]);
    expect(startsWithPdf(marked)).toBe(true);
  });

  it("signs with a Date signing time", async () => {
    const pdf = await pressjet.generate(buildInvoice());
    const signed = await pressjet.sign(pdf, {
      name: "Pressjet SDK",
      reason: "Integration test",
      signingTime: new Date(),
    });
    expect(startsWithPdf(signed)).toBe(true);
    expect(signed.byteLength).toBeGreaterThan(pdf.byteLength);
  });

  it("reports info and health", async () => {
    const info = await pressjet.info();
    expect(info.name).toBe("pressjet");
    expect(info.operations).toContain("generate");
    expect(info.operations).toContain("verify");
    expect(info.verificationKey === null || typeof info.verificationKey === "string").toBe(true);
    const health = await pressjet.health();
    expect(health.status).toBe("ok");
  });

  it("refuses an invalid document with a JSON Pointer", async () => {
    const invoice = buildInvoice();
    const broken = { ...invoice, children: [{ ...invoice.children[0], children: [{ type: "table" }] }] };
    const error = await pressjet
      .generate(JSON.parse(JSON.stringify(broken)))
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetError);
    expect(error).toMatchObject({ code: ErrorCode.InvalidDocument, status: 422 });
    expect(error instanceof PressjetError ? error.detail : "").toContain("/children/");
  });

  it("refuses a wrong key", async () => {
    const stranger = new Pressjet({ baseUrl: url, apiKey: "pj_sk_wrong_0000000000000000000000000000" });
    const error = await stranger.generate(buildInvoice()).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetError);
    expect(error).toMatchObject({ code: ErrorCode.Unauthorized, status: 401 });
    expect(error instanceof PressjetError ? error.requestId : "").not.toBe("");
  });
  it("prepares an own PDF, opens it and views it with the first signer's token", async (context) => {
    const info = await pressjet.info();
    if (!info.operations?.includes("signing")) context.skip();
    const pdf = await pressjet.generate(buildInvoice());
    const { revision } = await pressjet.signing.preparePdf({
      pdf,
      fields: [{ role: "signer-1", mark: "signature", page: 1, x: 72, y: 600, width: 180, height: 48 }],
    });
    const opened = await pressjet.signing.open({ revision, recipients: ["ana@example.test"] });
    const invite = opened.effects.find((effect) => effect.kind === "invite");
    expect(invite?.token).toBeTruthy();
    const view = await pressjet.signing.view({ envelope: opened.envelope, token: invite?.token ?? "" });
    expect(view.status).toBe("open");
    expect(view.role).toBe("signer-1");
  });

  it("stores a render, reads it back by id and deletes it", async (context) => {
    let stored;
    try {
      stored = await pressjet.documents.generate(buildInvoice(), { metadata: { customer: "acme" } });
    } catch (error) {
      // A server without the durable jobs database keeps no documents.
      if (error instanceof PressjetError && error.code === ErrorCode.StorageUnavailable) context.skip();
      throw error;
    }
    expect(stored.id).toMatch(/^doc_[0-9a-f]{32}$/);
    expect(stored.metadata).toEqual({ customer: "acme" });
    expect(await pressjet.documents.get(stored.id)).toEqual(stored);
    const pdf = await pressjet.documents.pdf(stored.id);
    expect(pdf.byteLength).toBe(stored.bytes);
    expect(createHash("sha256").update(pdf).digest("hex")).toBe(stored.sha256);
    await pressjet.documents.delete(stored.id);
    const error = await pressjet.documents.get(stored.id).catch((caught: unknown) => caught);
    expect(error).toMatchObject({ code: ErrorCode.NotFound, status: 404 });
  });
});
