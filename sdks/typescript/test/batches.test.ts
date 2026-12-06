import { Pressjet } from "pressjet";
import { afterEach, describe, expect, it } from "vitest";
import { type FakeServer, ok, problem, startFakeServer } from "./fake-server.js";

let server: FakeServer | undefined;

afterEach(async () => {
  await server?.close();
  server = undefined;
});

const ID = `bat_${"0".repeat(32)}`;
const DOCUMENT = `doc_${"a".repeat(32)}`;
const QUEUED = { id: ID, state: "running", total: 2, output: "merged", url: `/v1/batches/${ID}` };

describe("batches", () => {
  it("sends the records and keeps one idempotency key across the retries of a call", async () => {
    server = await startFakeServer(
      problem(503, "server_busy", { headers: { "retry-after": "0" } }),
      ok(QUEUED),
    );
    const pressjet = new Pressjet({ apiKey: "pj_sk_secret", baseUrl: server.url });

    const queued = await pressjet.batches.render("invoice", [{ number: "A" }, { number: "B" }], {
      output: "merged",
      webhook: true,
    });

    expect(queued).toEqual(QUEUED);
    const [first, retry] = server.requests;
    expect(first?.method).toBe("POST");
    expect(first?.url).toBe("/v1/templates/invoice/batch");
    const body = JSON.parse(first?.body ?? "") as Record<string, unknown>;
    expect(body).toMatchObject({
      records: [{ number: "A" }, { number: "B" }],
      output: "merged",
      webhook: true,
    });
    const key = body.idempotencyKey;
    expect(key).toMatch(/^[A-Za-z0-9._-]{1,128}$/);
    expect(first?.headers["idempotency-key"]).toBe(key);
    expect(retry?.headers["idempotency-key"]).toBe(key);
    expect(JSON.parse(retry?.body ?? "")).toMatchObject({ idempotencyKey: key });

    await pressjet.batches.render("invoice", [{}]);
    expect(JSON.parse(server.requests[2]?.body ?? "")).not.toMatchObject({ idempotencyKey: key });
  });

  it("uses the caller's key and sends no output it was not given", async () => {
    server = await startFakeServer(ok({ ...QUEUED, output: "files" }));
    const pressjet = new Pressjet({ apiKey: "pj_sk_secret", baseUrl: server.url });

    await pressjet.batches.render("invoice", [{}], { idempotencyKey: "invoices-12" });

    const body = JSON.parse(server.requests[0]?.body ?? "") as Record<string, unknown>;
    expect(body).toEqual({ records: [{}], idempotencyKey: "invoices-12" });
    expect(server.requests[0]?.headers["idempotency-key"]).toBe("invoices-12");
  });

  it("refuses a bad template, record count, output or batch id before sending anything", async () => {
    server = await startFakeServer(ok(QUEUED));
    const pressjet = new Pressjet({ apiKey: "pj_sk_secret", baseUrl: server.url });

    await expect(pressjet.batches.render("Bad Id", [{}])).rejects.toThrow(RangeError);
    await expect(pressjet.batches.render("invoice", [])).rejects.toThrow(RangeError);
    await expect(
      pressjet.batches.render("invoice", new Array<Record<string, unknown>>(10_001).fill({})),
    ).rejects.toThrow(RangeError);
    await expect(
      pressjet.batches.render("invoice", [{}], { output: "zip" as unknown as "files" }),
    ).rejects.toThrow(RangeError);
    await expect(pressjet.batches.get("bat_short")).rejects.toThrow(RangeError);
    expect(server.requests).toHaveLength(0);
  });

  it("reads a batch's progress, failed records and documents", async () => {
    server = await startFakeServer(
      ok({
        id: ID,
        state: "partial",
        output: "files",
        total: 3,
        succeeded: 2,
        failed: 1,
        errors: [{ index: 1, code: "invalid_document", detail: "bad data" }],
        documents: [DOCUMENT, DOCUMENT],
        url: `/v1/batches/${ID}`,
        createdAt: "2026-12-06T10:00:00Z",
        finishedAt: "2026-12-06T10:00:05Z",
      }),
      ok({ id: ID, state: "ok" }),
    );
    const pressjet = new Pressjet({ apiKey: "pj_sk_secret", baseUrl: server.url });

    const batch = await pressjet.batches.get(ID);

    expect(server.requests[0]?.url).toBe(`/v1/batches/${ID}`);
    expect(batch.state).toBe("partial");
    expect(batch.errors).toEqual([{ index: 1, code: "invalid_document", detail: "bad data" }]);
    expect(batch.documents).toEqual([DOCUMENT, DOCUMENT]);
    expect(batch.merged).toBeUndefined();
    await expect(pressjet.batches.get(ID)).rejects.toThrow(TypeError);
  });

  it("raises the server's refusals", async () => {
    server = await startFakeServer(problem(409, "storage_unavailable"));
    const pressjet = new Pressjet({ apiKey: "pj_sk_secret", baseUrl: server.url });

    await expect(pressjet.batches.render("invoice", [{}])).rejects.toMatchObject({
      status: 409,
      code: "storage_unavailable",
    });
  });
});
