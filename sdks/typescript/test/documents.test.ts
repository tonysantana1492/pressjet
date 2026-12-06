import { Pressjet, type StoredDocument } from "pressjet";
import { afterEach, describe, expect, it } from "vitest";
import { type FakeServer, ok, problem, startFakeServer } from "./fake-server.js";
import { buildInvoice } from "./invoice.js";

let server: FakeServer | undefined;

afterEach(async () => {
  await server?.close();
  server = undefined;
});

const ID = `doc_${"0".repeat(32)}`;
const DOCUMENT: StoredDocument = {
  id: ID,
  bytes: 4,
  sha256: "a".repeat(64),
  pages: 1,
  url: `/v1/documents/${ID}/pdf`,
  createdAt: "2026-12-05T10:00:00Z",
  expiresAt: "2026-12-12T10:00:00Z",
  metadata: { customer: "acme" },
};

describe("documents", () => {
  it("follows a redirect to the presigned PDF without the API key or the client's headers", async () => {
    server = await startFakeServer((_request, response) => {
      response.writeHead(302, { location: `${server?.url}/bucket/doc.pdf?X-Amz-Signature=abc` });
      response.end();
    }, ok("%PDF"));
    const pressjet = new Pressjet({
      apiKey: "pj_sk_secret",
      baseUrl: server.url,
      headers: { "x-tenant": "t" },
    });

    const pdf = await pressjet.documents.pdf(ID);

    expect(new TextDecoder().decode(pdf)).toBe("%PDF");
    const [asked, followed] = server.requests;
    expect(asked?.url).toBe(`/v1/documents/${ID}/pdf`);
    expect(asked?.headers.authorization).toBe("Bearer pj_sk_secret");
    expect(followed?.url).toBe("/bucket/doc.pdf?X-Amz-Signature=abc");
    expect(followed?.headers.authorization).toBeUndefined();
    expect(followed?.headers["x-tenant"]).toBeUndefined();
  });

  it("keeps one idempotency key across the retries of a stored render", async () => {
    server = await startFakeServer(
      problem(503, "server_busy", { headers: { "retry-after": "0" } }),
      ok(DOCUMENT),
    );
    const pressjet = new Pressjet({ apiKey: "pj_sk_secret", baseUrl: server.url });

    const stored = await pressjet.documents.generate(buildInvoice(), { metadata: { customer: "acme" } });

    expect(stored).toEqual(DOCUMENT);
    const [first, retry] = server.requests;
    const key = first?.headers["idempotency-key"];
    expect(key).toMatch(/^[A-Za-z0-9._-]{1,128}$/);
    expect(retry?.headers["idempotency-key"]).toBe(key);
    expect(JSON.parse(first?.body ?? "")).toMatchObject({ store: true, metadata: { customer: "acme" } });

    await pressjet.documents.generate(buildInvoice());
    expect(server.requests[2]?.headers["idempotency-key"]).not.toBe(key);
  });
});
