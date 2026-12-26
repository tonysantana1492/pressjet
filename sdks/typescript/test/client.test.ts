import { readFileSync } from "node:fs";
import { createServer } from "node:net";
import {
  DiagnosticCode,
  ErrorCode,
  Pressjet,
  PressjetConnectionError,
  PressjetError,
  PressjetResponseTooLargeError,
  PressjetTimeoutError,
  VERSION,
  type FontFile,
  type OverlayMark,
} from "pressjet";
import { afterEach, describe, expect, it } from "vitest";
import { backoffDelayMs, parseRetryAfter } from "../src/http.js";
import { type FakeServer, ok, problem, startFakeServer } from "./fake-server.js";
import { buildInvoice } from "./invoice.js";
import { buildVerified } from "./verified.js";

const PDF_BYTES = new TextEncoder().encode("%PDF-1.7 fake");
const KEY = "pj_sk_unit_test";

let server: FakeServer | undefined;

afterEach(async () => {
  await server?.close();
  server = undefined;
});

async function serve(...handlers: Parameters<typeof startFakeServer>): Promise<FakeServer> {
  server = await startFakeServer(...handlers);
  return server;
}

function client(url: string, options: ConstructorParameters<typeof Pressjet>[0] = {}): Pressjet {
  return new Pressjet({ apiKey: KEY, baseUrl: url, ...options });
}

async function closedPortUrl(): Promise<string> {
  const probe = createServer();
  await new Promise<void>((resolve) => probe.listen(0, "127.0.0.1", resolve));
  const address = probe.address();
  await new Promise<void>((resolve) => probe.close(() => resolve()));
  if (typeof address !== "object" || address === null) throw new Error("no address");
  return `http://127.0.0.1:${address.port}`;
}

function parseBody(body: string): Record<string, unknown> {
  const value: unknown = JSON.parse(body);
  if (typeof value !== "object" || value === null || Array.isArray(value)) throw new Error("not an object");
  return Object.fromEntries(Object.entries(value));
}

describe("requests", () => {
  it("rejects invalid credentials without disclosing their value", async () => {
    await expect(
      client("http://localhost", { apiKey: "private-key-marker\nsecond" }).health(),
    ).rejects.toThrow(/^Invalid request header$/);
  });

  it("returns redirects without resending the document", async () => {
    const fake = await serve((_request, response) => {
      response.writeHead(307, { location: "/elsewhere" }).end();
    });
    await expect(client(fake.url).generate(buildInvoice())).rejects.toMatchObject({ status: 307 });
    expect(fake.requests).toHaveLength(1);
  });

  it("sends the document with auth, user agent, a request id and JSON", async () => {
    const fake = await serve(ok(PDF_BYTES));
    const pdf = await client(`${fake.url}/`, { headers: { "x-extra": "1" } }).generate(buildInvoice());
    expect(new TextDecoder().decode(pdf)).toBe("%PDF-1.7 fake");
    const [request] = fake.requests;
    expect(request?.method).toBe("POST");
    expect(request?.url).toBe("/v1/generate");
    expect(request?.headers.authorization).toBe(`Bearer ${KEY}`);
    expect(request?.headers["user-agent"]).toBe(`pressjet-typescript/${VERSION}`);
    expect(request?.headers["content-type"]).toBe("application/json");
    expect(request?.headers["x-request-id"]).toMatch(/^[0-9a-f-]{32,36}$/);
    expect(request?.headers["x-extra"]).toBe("1");
    expect(parseBody(request?.body ?? "{}")).toEqual({ version: 1, layout: buildInvoice() });
  });

  it("encodes HTML image attachments", async () => {
    const fake = await serve(ok(PDF_BYTES));
    expect(
      await client(fake.url).html("<p>Hi</p>", { images: { logo: new Uint8Array([97, 98, 99]) } }),
    ).toEqual(PDF_BYTES);
    expect(fake.requests[0]?.url).toBe("/v1/html");
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      html: "<p>Hi</p>",
      images: { logo: "YWJj" },
    });
  });

  it("uploads binary images with a multipart manifest", async () => {
    const fake = await serve(ok(PDF_BYTES));
    const html = '<img src="photos/logo.jpg">';
    expect(
      await client(fake.url).htmlMultipart(html, { "photos/logo.jpg": new Uint8Array([97, 98, 99]) }),
    ).toEqual(PDF_BYTES);
    const [request] = fake.requests;
    expect(request?.url).toBe("/v1/html");
    expect(request?.headers["content-type"]).toMatch(/^multipart\/form-data; boundary=/);
    expect(request?.body).toContain(JSON.stringify({ version: 1, html }));
    expect(request?.body).toContain('name="photos/logo.jpg"; filename="image"');
    expect(request?.body).toContain("\r\nabc\r\n");
  });

  it("sends request fonts with generate, preview and check, encoding their bytes", async () => {
    const fake = await serve(
      ok(PDF_BYTES),
      ok({ totalPages: 1, pdfBase64: "JVBERi0=", pages: [] }),
      ok({ ok: true, pageCount: 1, pages: [], diagnostics: [] }),
    );
    const pressjet = client(fake.url);
    const fonts: FontFile[] = [
      { family: "Brand", weight: 700, style: "italic", src: new Uint8Array([1, 2, 3]) },
      { src: "AAEAAAAB", family: undefined },
    ];
    await pressjet.generate(buildInvoice(), { fonts, headers: { "x-extra": "1" } });
    await pressjet.preview(buildInvoice(), { scale: 1 }, { fonts });
    await pressjet.check(buildInvoice(), { fonts });
    const sent = [{ family: "Brand", weight: 700, style: "italic", src: "AQID" }, { src: "AAEAAAAB" }];
    expect(fake.requests.map((request) => request.url)).toEqual(["/v1/generate", "/v1/preview", "/v1/check"]);
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      layout: buildInvoice(),
      fonts: sent,
    });
    expect(fake.requests[0]?.headers["x-extra"]).toBe("1");
    expect(parseBody(fake.requests[1]?.body ?? "{}")).toEqual({
      version: 1,
      layout: buildInvoice(),
      fonts: sent,
      options: { scale: 1 },
    });
    expect(parseBody(fake.requests[2]?.body ?? "{}")).toEqual({
      version: 1,
      layout: buildInvoice(),
      fonts: sent,
    });
  });

  it("sends the HTML print settings with fonts and a UTC creation date", async () => {
    const fake = await serve(ok(PDF_BYTES));
    await client(fake.url).html("<p>Lease</p>", {
      engine: "reference",
      profile: "pdf-a-2b",
      conformance: ["pdf-a-2b", "pdf-ua-1"],
      created: new Date(Date.UTC(2026, 10, 1, 9, 0, 0)),
      lang: "en",
      fontFamily: "Brand",
      fonts: [{ family: "Brand", src: new Uint8Array([1, 2, 3]) }],
    });
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      html: "<p>Lease</p>",
      engine: "reference",
      profile: "pdf-a-2b",
      conformance: ["pdf-a-2b", "pdf-ua-1"],
      created: "2026-11-01T09:00:00.000Z",
      lang: "en",
      fontFamily: "Brand",
      fonts: [{ family: "Brand", src: "AQID" }],
    });
  });

  it("checks HTML and reads the anchors of the report", async () => {
    const fake = await serve(
      ok({
        ok: false,
        pageCount: 2,
        pages: [{ number: 1, width: 612, height: 792, filled: 1 }],
        diagnostics: [
          {
            code: "missing_resource",
            severity: "error",
            pointer: "",
            message: "logo.png is not attached",
            fix: "Attach it in images.",
          },
        ],
        anchors: [{ id: "signatures", page: 2, x: 65, y: 120.5, width: 482, height: 90 }],
      }),
    );
    const report = await client(fake.url).checkHtml('<img src="logo.png">', {
      stylesheets: ["@page { size: LETTER }"],
      images: { seal: new Uint8Array([97, 98, 99]) },
      created: "2026-11-01T09:00:00Z",
      fonts: [{ src: new Uint8Array([1]) }],
    });
    expect(fake.requests[0]?.url).toBe("/v1/check");
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      html: '<img src="logo.png">',
      stylesheets: ["@page { size: LETTER }"],
      images: { seal: "YWJj" },
      created: "2026-11-01T09:00:00Z",
      fonts: [{ src: "AQ==" }],
    });
    expect(report.diagnostics[0]?.code).toBe(DiagnosticCode.MissingResource);
    expect(report.anchors).toEqual([{ id: "signatures", page: 2, x: 65, y: 120.5, width: 482, height: 90 }]);
  });

  it("lists the HTML diagnostic codes", () => {
    expect([
      DiagnosticCode.FontSubstituted,
      DiagnosticCode.InvalidRequest,
      DiagnosticCode.IgnoredCss,
      DiagnosticCode.IgnoredHtml,
      DiagnosticCode.MissingResource,
    ]).toEqual(["font_substituted", "invalid_request", "ignored_css", "ignored_html", "missing_resource"]);
  });

  it("refuses a report whose anchors are malformed", async () => {
    const fake = await serve(
      ok({ ok: true, pageCount: 1, pages: [], diagnostics: [], anchors: [{ id: 1 }] }),
    );
    await expect(client(fake.url).check(buildInvoice())).rejects.toThrow(/"id" is not a string/);
  });

  it("verifies a code with a public key and the source document", async () => {
    const answer = {
      valid: true,
      id: "OH-2026-0417",
      digest: "q2Vz1lB3kO0m3Ut2Hn7xXw",
      page: 2,
      totalPages: 3,
      signature: "valid",
      documentMatches: true,
    };
    const fake = await serve(ok(answer));
    const code = "https://verify.example/check?id=OH-2026-0417&v=1&d=q2Vz1lB3kO0m3Ut2Hn7xXw&p=2/3&s=c2ln";
    const verification = await client(fake.url).verify(code, {
      publicKey: "_PcciQ5ftDndrN7RrENDK9DuDm9z4pgZ8OMtIg5XybY",
      layout: buildVerified(),
      headers: { "x-extra": "1" },
    });
    expect(verification).toEqual(answer);
    const [request] = fake.requests;
    expect(request?.method).toBe("POST");
    expect(request?.url).toBe("/v1/verify");
    expect(request?.headers.accept).toBe("application/json");
    expect(request?.headers["x-extra"]).toBe("1");
    expect(parseBody(request?.body ?? "{}")).toEqual({
      version: 1,
      code,
      publicKey: "_PcciQ5ftDndrN7RrENDK9DuDm9z4pgZ8OMtIg5XybY",
      layout: buildVerified(),
    });
  });

  it("sends only the code by default and reads a code that is not one", async () => {
    const fake = await serve(ok({ valid: false, reason: "not a Pressjet verification code" }));
    expect(await client(fake.url).verify("hello")).toEqual({
      valid: false,
      reason: "not a Pressjet verification code",
    });
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({ version: 1, code: "hello" });
  });

  it("refuses a verification answer that is malformed", async () => {
    const fake = await serve(ok({ valid: "yes" }), ok({ valid: true, signature: "forged" }), ok([]));
    const pressjet = client(fake.url);
    await expect(pressjet.verify("PJV1:OH-1:abc:1/1")).rejects.toThrow(/"valid" is not a boolean/);
    await expect(pressjet.verify("PJV1:OH-1:abc:1/1")).rejects.toThrow(/unknown signature "forged"/);
    await expect(pressjet.verify("PJV1:OH-1:abc:1/1")).rejects.toThrow(/not an object/);
  });

  it("reads the server's verification key, or null when it signs no codes", async () => {
    const fake = await serve(
      ok({ name: "pressjet", operations: ["check", "verify"], verificationKey: "_Pcci" }),
      ok({ name: "pressjet", verificationKey: null }),
      ok({ name: "pressjet", verificationKey: 7 }),
    );
    const pressjet = client(fake.url);
    expect(await pressjet.info()).toEqual({
      name: "pressjet",
      operations: ["check", "verify"],
      verificationKey: "_Pcci",
    });
    expect(await pressjet.info()).toEqual({ name: "pressjet", verificationKey: null });
    expect(await pressjet.info()).toEqual({ name: "pressjet" });
  });

  it("lists the barcode diagnostic codes and reads the module width", async () => {
    expect([DiagnosticCode.BarcodeTooSmall, DiagnosticCode.BarcodeCovered]).toEqual([
      "barcode_too_small",
      "barcode_covered",
    ]);
    const fake = await serve(
      ok({
        ok: true,
        pageCount: 1,
        pages: [],
        diagnostics: [
          {
            code: "barcode_too_small",
            severity: "warning",
            pointer: "/children/0/children/0/children/1",
            page: 1,
            message: "The modules are 0.12 mm wide",
            fix: "Make the barcode wider.",
            module: 0.12,
          },
        ],
      }),
    );
    const report = await client(fake.url).check(buildVerified());
    expect(report.diagnostics[0]).toMatchObject({ code: DiagnosticCode.BarcodeTooSmall, module: 0.12 });
  });

  it("sends a verification code with HTML", async () => {
    const fake = await serve(ok(PDF_BYTES));
    const verification = { id: "OH-2026-0417", position: "bottom-center", caption: false } as const;
    await client(fake.url).html("<p>Lease</p>", { verification });
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      html: "<p>Lease</p>",
      verification,
    });
  });

  it("leaves signingTime out of the body when it is not given", async () => {
    const fake = await serve(ok(PDF_BYTES));
    await client(fake.url).sign(new Uint8Array([1, 2, 3]), { name: "Ada", reason: "Approval" });
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQID",
      signature: { name: "Ada", reason: "Approval" },
    });
  });

  it("encodes binary inputs and sends signing time as UTC RFC 3339", async () => {
    const fake = await serve(ok(PDF_BYTES));
    const pressjet = client(fake.url);
    await pressjet.merge([new Uint8Array([1, 2, 3]), "data:application/pdf;base64,AAAA"]);
    await pressjet.sign(new Uint8Array([1, 2, 3]), {
      name: "Ada",
      reason: "Approval",
      signingTime: new Date(Date.UTC(2026, 0, 2, 3, 4, 5)),
    });
    await pressjet.draw({
      page: { width: 100, height: 100, margin: 10 },
      defaults: { size: 10, gap: 2 },
      commands: [],
    });
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      pdfs: ["AQID", "data:application/pdf;base64,AAAA"],
    });
    expect(parseBody(fake.requests[1]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQID",
      signature: { name: "Ada", reason: "Approval", signingTime: "2026-01-02T03:04:05.000Z" },
    });
    expect(parseBody(fake.requests[2]?.body ?? "{}")).not.toHaveProperty("appendPdfs");
  });

  it("sends PAdES options, validates signatures and encrypts", async () => {
    const report = {
      valid: false,
      validationTime: "2026-01-02T03:04:05Z",
      signatures: [
        {
          field: "Signature1",
          kind: "signature",
          indication: "FAILED",
          level: null,
          errors: ["tampered"],
          warnings: [],
        },
      ],
    };
    const fake = await serve(ok(PDF_BYTES), ok(report), ok(PDF_BYTES));
    const pressjet = client(fake.url);
    await pressjet.sign(new Uint8Array([1, 2, 3]), {
      name: "Ada",
      reason: "Approval",
      signingTime: "2026-01-02T03:04:05Z",
      certify: 2,
      level: "B-LTA",
      visible: { page: 1, rect: [72, 72, 272, 132] },
      lock: { action: "all" },
      digest: "SHA-384",
    });
    expect(await pressjet.validateSignatures(new Uint8Array([1]), { trustAnchors: ["PEM"] })).toEqual(report);
    await pressjet.encrypt(new Uint8Array([1]), { ownerPassword: "owner", permissions: ["print"] });
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQID",
      signature: {
        name: "Ada",
        reason: "Approval",
        signingTime: "2026-01-02T03:04:05Z",
        certify: 2,
        level: "B-LTA",
        visible: { page: 1, rect: [72, 72, 272, 132] },
        lock: { action: "all" },
        digest: "SHA-384",
      },
    });
    expect(fake.requests[1]?.url).toBe("/v1/validate-signatures");
    expect(parseBody(fake.requests[1]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQ==",
      trustAnchors: ["PEM"],
    });
    expect(fake.requests[2]?.url).toBe("/v1/encrypt");
    expect(parseBody(fake.requests[2]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQ==",
      encryption: { ownerPassword: "owner", permissions: ["print"] },
    });
  });

  it("refuses a malformed validation report", async () => {
    const fake = await serve(
      ok({
        valid: true,
        validationTime: "2026-01-02T03:04:05Z",
        signatures: [{ field: "x", kind: "signature", indication: "MAYBE" }],
      }),
    );
    await expect(client(fake.url).validateSignatures(new Uint8Array([1]))).rejects.toThrow(
      /unknown kind, indication/,
    );
  });

  it("edits and reads the text of a PDF", async () => {
    const pages = [{ page: 1, width: 612, height: 792, unreadableText: false, blocks: [] }];
    const fake = await serve(ok(PDF_BYTES), ok({ version: 1, pages }), ok({ version: 1, pages: [{}] }));
    const pressjet = client(fake.url);
    const edited = await pressjet.editText(
      new Uint8Array([1]),
      [{ page: 1, find: "Draft", replace: "Final", all: true, block: undefined }],
      { onMissingGlyph: "substitute" },
    );
    expect(edited).toEqual(PDF_BYTES);
    expect(await pressjet.readText(new Uint8Array([1]), { pages: [1] })).toEqual(pages);
    expect(fake.requests[0]?.url).toBe("/v1/edit-text");
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQ==",
      edits: [{ page: 1, find: "Draft", replace: "Final", all: true }],
      onMissingGlyph: "substitute",
    });
    expect(fake.requests[1]?.url).toBe("/v1/read-text");
    expect(parseBody(fake.requests[1]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQ==",
      options: { pages: [1] },
    });
    await expect(pressjet.readText(new Uint8Array([1]))).rejects.toThrow(/no text blocks/);
  });

  it("sends overlay marks with the PDF and the request fonts", async () => {
    const fake = await serve(ok(PDF_BYTES));
    const mark: OverlayMark = {
      pages: "all",
      width: 300,
      height: 80,
      content: { type: "text", properties: {}, children: ["VOIDED"] },
    };
    await client(fake.url).overlay(new Uint8Array([1, 2, 3]), [mark], {
      fonts: [{ family: "Brand", src: new Uint8Array([4, 5, 6]) }],
    });
    expect(fake.requests[0]?.url).toBe("/v1/overlay");
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({
      version: 1,
      pdf: "AQID",
      marks: [mark],
      fonts: [{ family: "Brand", src: "BAUG" }],
    });
  });

  it("decodes page images and the preview PDF into bytes", async () => {
    const fake = await serve(
      ok({
        totalPages: 3,
        pdfBase64: "JVBERi0=",
        pages: [{ pageNumber: 1, width: 10, height: 20, dataUrl: "data:image/png;base64,iVBORw==" }],
      }),
    );
    const preview = await client(fake.url).preview(buildInvoice(), { scale: 1, maximumPages: 1 });
    expect(new TextDecoder().decode(preview.pdf)).toBe("%PDF-");
    expect(preview.totalPages).toBe(3);
    expect(preview.pages).toEqual([
      { pageNumber: 1, width: 10, height: 20, png: new Uint8Array([0x89, 0x50, 0x4e, 0x47]) },
    ]);
    expect(parseBody(fake.requests[0]?.body ?? "{}").options).toEqual({ scale: 1, maximumPages: 1 });
  });

  it("reads a layout report and sends the document as it is", async () => {
    const fake = await serve(
      ok({
        ok: false,
        pageCount: 1,
        pages: [{ number: 1, width: 595.3, height: 841.9, filled: 0.4 }],
        diagnostics: [
          {
            code: "missing_glyph",
            severity: "error",
            pointer: "/children/0/children/2",
            page: 1,
            message: "1 character(s) have no glyph",
            fix: "Replace them.",
            characters: ["U+4E2D"],
            count: 1,
          },
          {
            code: "outside_page",
            severity: "error",
            pointer: "/children/0/children/3",
            page: 1,
            message: "past the right edge",
            fix: "Make it fit.",
            overflow: { right: 12.5 },
          },
        ],
      }),
    );
    const loose = { type: "document", children: [] };
    const report = await client(fake.url).check(loose);
    expect(report.ok).toBe(false);
    expect(report.pageCount).toBe(1);
    expect(report.dropped).toBe(0);
    expect(report.pages).toEqual([{ number: 1, width: 595.3, height: 841.9, filled: 0.4 }]);
    expect(report.diagnostics[0]).toEqual({
      code: DiagnosticCode.MissingGlyph,
      severity: "error",
      pointer: "/children/0/children/2",
      page: 1,
      message: "1 character(s) have no glyph",
      fix: "Replace them.",
      characters: ["U+4E2D"],
      count: 1,
    });
    expect(report.diagnostics[1]?.overflow).toEqual({ right: 12.5 });
    expect(report).not.toHaveProperty("anchors");
    expect(fake.requests[0]?.url).toBe("/v1/check");
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({ version: 1, layout: loose });
  });

  it("refuses an answer that is not a layout report", async () => {
    const fake = await serve(ok({ ok: "yes", pageCount: 0, pages: [], diagnostics: [] }));
    await expect(client(fake.url).check(buildInvoice())).rejects.toThrow(/"ok" is not a boolean/);
  });

  it("sends empty raster options by default", async () => {
    const fake = await serve(ok({ totalPages: 1, pages: [] }));
    await client(fake.url).rasterize(new Uint8Array([1]));
    expect(parseBody(fake.requests[0]?.body ?? "{}")).toEqual({ version: 1, bytes: "AQ==", options: {} });
  });

  it("falls back to the environment for the key and the URL", async () => {
    const fake = await serve(ok({ status: "ok", version: "9.9.9" }));
    process.env.PRESSJET_URL = fake.url;
    process.env.PRESSJET_API_KEY = "pj_sk_from_env";
    try {
      const pressjet = new Pressjet();
      expect(pressjet.baseUrl).toBe(fake.url);
      expect(await pressjet.health()).toEqual({ status: "ok", version: "9.9.9" });
      expect(fake.requests[0]?.headers.authorization).toBe("Bearer pj_sk_from_env");
      expect(fake.requests[0]?.method).toBe("GET");
    } finally {
      delete process.env.PRESSJET_URL;
      delete process.env.PRESSJET_API_KEY;
    }
  });

  it("does not set User-Agent in browsers", async () => {
    const fake = await serve(ok({ status: "ok", version: "1" }));
    Reflect.set(globalThis, "document", {});
    try {
      await client(fake.url).health();
    } finally {
      Reflect.deleteProperty(globalThis, "document");
    }
    expect(fake.requests[0]?.headers["user-agent"]).not.toContain("pressjet-typescript");
  });

  it("uses an injected fetch", async () => {
    const seen: string[] = [];
    const pressjet = new Pressjet({
      baseUrl: "https://pressjet.invalid",
      fetch: async (input) => {
        seen.push(input);
        return new Response(JSON.stringify({ status: "ok", version: "2" }), { status: 200 });
      },
    });
    expect(await pressjet.health()).toEqual({ status: "ok", version: "2" });
    expect(seen).toEqual(["https://pressjet.invalid/health"]);
  });

  it("refuses invalid options", () => {
    expect(() => new Pressjet({ timeoutMs: 0 })).toThrow(RangeError);
    expect(() => new Pressjet({ maxRetries: -1 })).toThrow(RangeError);
    expect(() => new Pressjet({ maxResponseBytes: Number.NaN })).toThrow(RangeError);
  });

  it("keeps the SDK version equal to package.json", () => {
    const manifest: unknown = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8"));
    expect(manifest).toMatchObject({ version: VERSION });
  });
});

describe("problems", () => {
  it("turns a problem document into a PressjetError", async () => {
    const fake = await serve(problem(422, ErrorCode.InvalidDocument, { detail: "/children/0: unknown key" }));
    const error = await client(fake.url)
      .generate(buildInvoice())
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetError);
    expect(error).toMatchObject({
      status: 422,
      code: "invalid_document",
      title: "Title of invalid_document",
      detail: "/children/0: unknown key",
      requestId: "req-from-body",
      retryAfter: undefined,
      message:
        "Title of invalid_document: /children/0: unknown key (invalid_document, request req-from-body)",
    });
    expect(fake.requests).toHaveLength(1);
  });

  it("gives answers that are not problems the code http_<status>", async () => {
    const fake = await serve((_request, response) => {
      response.writeHead(500, { "content-type": "text/html", "x-request-id": "proxy-id" });
      response.end("<h1>oops</h1>");
    });
    const error = await client(fake.url)
      .info()
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetError);
    expect(error).toMatchObject({ status: 500, code: "http_500", requestId: "proxy-id", detail: undefined });
    expect(String(error)).toContain("(http_500, request proxy-id)");
  });

  it("parses Retry-After as seconds or an HTTP date", () => {
    expect(parseRetryAfter("3")).toBe(3);
    expect(parseRetryAfter(null)).toBeUndefined();
    expect(parseRetryAfter("soon")).toBeUndefined();
    const now = Date.UTC(2026, 0, 1);
    expect(parseRetryAfter(new Date(now + 5000).toUTCString(), now)).toBe(5);
  });
});

describe("retries", () => {
  it("retries 503 after the Retry-After the server sends", async () => {
    const fake = await serve(
      problem(503, ErrorCode.ServerBusy, { headers: { "retry-after": "1" } }),
      ok(PDF_BYTES),
    );
    await client(fake.url).generate(buildInvoice());
    expect(fake.requests).toHaveLength(2);
    const waited = (fake.requests[1]?.receivedAt ?? 0) - (fake.requests[0]?.receivedAt ?? 0);
    expect(waited).toBeGreaterThanOrEqual(950);
    expect(fake.requests[0]?.headers["x-request-id"]).not.toBe(fake.requests[1]?.headers["x-request-id"]);
  });

  it("retries 429, 502 and 504 with backoff, then gives up after maxRetries", async () => {
    const fake = await serve(
      problem(429, ErrorCode.RateLimited, { headers: { "retry-after": "0" } }),
      problem(502, "bad_gateway"),
      problem(504, "gateway_timeout"),
    );
    const error = await client(fake.url, { maxRetries: 2 })
      .generate(buildInvoice())
      .catch((caught: unknown) => caught);
    expect(error).toMatchObject({ status: 504 });
    expect(fake.requests).toHaveLength(3);
    const backoff = (fake.requests[2]?.receivedAt ?? 0) - (fake.requests[1]?.receivedAt ?? 0);
    expect(backoff).toBeGreaterThanOrEqual(350);
  });

  it("does not retry other refusals", async () => {
    const fake = await serve(problem(500, ErrorCode.InternalError), ok(PDF_BYTES));
    await expect(client(fake.url).generate(buildInvoice())).rejects.toBeInstanceOf(PressjetError);
    expect(fake.requests).toHaveLength(1);
  });

  it("stops when Retry-After would pass the timeout", async () => {
    const fake = await serve(
      problem(429, ErrorCode.RateLimited, { headers: { "retry-after": "30" } }),
      ok(PDF_BYTES),
    );
    const started = Date.now();
    const error = await client(fake.url, { timeoutMs: 2000 })
      .generate(buildInvoice())
      .catch((caught: unknown) => caught);
    expect(error).toMatchObject({ code: "rate_limited", retryAfter: 30 });
    expect(Date.now() - started).toBeLessThan(1000);
    expect(fake.requests).toHaveLength(1);
  });

  it("retries connection failures and keeps the cause", async () => {
    const url = await closedPortUrl();
    const error = await client(url, { maxRetries: 1 })
      .health()
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetConnectionError);
    expect(error).toHaveProperty("cause");
  });

  it("computes backoff as 0.5 s × 2^attempt with ±25% jitter, capped at 8 s", () => {
    expect(backoffDelayMs(0, () => 0)).toBe(375);
    expect(backoffDelayMs(0, () => 1)).toBe(625);
    expect(backoffDelayMs(2, () => 0.5)).toBe(2000);
    expect(backoffDelayMs(10, () => 1)).toBe(8000);
  });
});

describe("limits", () => {
  it("times out the whole call, waiting for headers", async () => {
    const fake = await serve(() => undefined);
    const error = await client(fake.url, { timeoutMs: 200 })
      .generate(buildInvoice())
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetTimeoutError);
    expect(error).toMatchObject({ timeoutMs: 200 });
    expect(error).toHaveProperty("cause");
  });

  it("times out while the body is still arriving, with a per-call override", async () => {
    const fake = await serve((_request, response) => {
      response.writeHead(200, { "content-type": "application/pdf" });
      response.write("%PDF-");
    });
    await expect(client(fake.url).generate(buildInvoice(), { timeoutMs: 200 })).rejects.toBeInstanceOf(
      PressjetTimeoutError,
    );
  });

  it("throws the caller's abort reason", async () => {
    const fake = await serve(() => undefined);
    const controller = new AbortController();
    setTimeout(() => controller.abort(new Error("stop")), 50);
    await expect(client(fake.url).generate(buildInvoice(), { signal: controller.signal })).rejects.toThrow(
      "stop",
    );
  });

  it("refuses a declared length above maxResponseBytes", async () => {
    const fake = await serve(ok(new Uint8Array(2048)));
    const error = await client(fake.url, { maxResponseBytes: 1024 })
      .generate(buildInvoice())
      .catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetResponseTooLargeError);
    expect(error).toBeInstanceOf(PressjetConnectionError);
    expect(fake.requests).toHaveLength(1);
  });

  it("stops reading a streamed answer once it passes maxResponseBytes", async () => {
    const fake = await serve((_request, response) => {
      response.writeHead(200, { "content-type": "application/pdf" });
      response.write(new Uint8Array(800));
      setTimeout(() => response.end(new Uint8Array(800)), 20);
    });
    await expect(
      client(fake.url, { maxResponseBytes: 1024 }).generate(buildInvoice()),
    ).rejects.toBeInstanceOf(PressjetResponseTooLargeError);
  });
});
