import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { ErrorCode, Pressjet, PressjetError, type Envelope, type SigningFieldInput } from "pressjet";
import { afterEach, describe, expect, expectTypeOf, it } from "vitest";
import { decodeBase64 } from "../src/base64.js";
import { type FakeHandler, type FakeServer, startFakeServer } from "./fake-server.js";

type Json = Record<string, unknown>;

interface WireCase {
  name: string;
  method: string;
  path: string;
  status?: number;
  request: unknown;
  response: unknown;
}

const wirePath = fileURLToPath(new URL("../../../spec/fixtures/signing/wire.json", import.meta.url));
const wire = JSON.parse(readFileSync(wirePath, "utf8")) as Json & { cases: WireCase[] };

function expand(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(expand);
  if (typeof value === "object" && value !== null) {
    const record = value as Json;
    const keys = Object.keys(record);
    if (keys.length === 1 && keys[0] === "$ref") return structuredClone(wire[record.$ref as string]);
    return Object.fromEntries(Object.entries(record).map(([key, item]) => [key, expand(item)]));
  }
  return value;
}

const cases = wire.cases.map((item) => ({
  ...item,
  request: expand(item.request) as Json,
  response: expand(item.response) as Json,
}));

const bytes = (text: unknown): Uint8Array => decodeBase64(String(text));

let server: FakeServer | undefined;
afterEach(async () => {
  await server?.close();
  server = undefined;
});

function answer(status: number, body: unknown): FakeHandler {
  return (_request, response) => {
    response.writeHead(status, {
      "content-type": status === 200 ? "application/json" : "application/problem+json",
    });
    response.end(JSON.stringify(body));
  };
}

async function clientFor(status: number, body: unknown): Promise<{ pressjet: Pressjet; fake: FakeServer }> {
  const fake = await startFakeServer(answer(status, body));
  server = fake;
  return { pressjet: new Pressjet({ apiKey: "pj_sk_test", baseUrl: fake.url, maxRetries: 0 }), fake };
}

async function invoke(pressjet: Pressjet, method: string, request: Json): Promise<unknown> {
  const signing = pressjet.signing;
  switch (method) {
    case "prepareTemplate":
      return signing.prepareTemplate({
        templateId: request.templateId as string,
        data: request.data as Json,
        templateSha256: request.templateSha256 as string | undefined,
      });
    case "preparePdf":
      return signing.preparePdf({
        pdf: bytes(request.pdf),
        fields: request.fields as never,
      });
    case "open":
      return signing.open({
        revision: request.revision as never,
        recipients: request.recipients as string[],
        expiresAt: request.expiresAt as string | undefined,
      });
    case "view":
      return signing.view({ envelope: request.envelope as Envelope, token: request.token as string });
    case "decide":
      return signing.decide({
        envelope: request.envelope as Envelope,
        token: request.token as string,
        decision: request.decision as never,
        client: request.client as never,
        signatureImage: request.signatureImage === undefined ? undefined : bytes(request.signatureImage),
        initialsImage: request.initialsImage === undefined ? undefined : bytes(request.initialsImage),
      });
    case "revoke":
      return signing.revoke({ envelope: request.envelope as Envelope });
    case "seal":
      return signing.seal({
        envelope: request.envelope as Envelope,
        pdf: bytes(request.pdf),
        images: (request.images as string[] | undefined)?.map(bytes),
      });
    case "void":
      return signing.void({ envelope: request.envelope as Envelope, reason: request.reason as string });
    case "voidCopy":
      return signing.voidCopy({
        envelope: request.envelope as Envelope,
        pdf: bytes(request.pdf),
        label: request.label as string | undefined,
      });
    case "effects":
      return signing.effects({ envelope: request.envelope as Envelope });
    case "verify":
      return signing.verify({ envelope: request.envelope as Envelope, events: request.events as never });
    default:
      throw new Error(`unknown method ${method}`);
  }
}

/** The result the SDK must return for a 200 case: the response with binary members decoded. */
function expected(method: string, response: Json): unknown {
  const decodeSeal = (value: Json): Json => ({
    transition: value.transition,
    pdf: bytes(value.pdf),
  });
  switch (method) {
    case "prepareTemplate":
      return { revision: response.revision, pdf: bytes(response.pdf) };
    case "seal":
      return { ...decodeSeal(response), evidence: bytes(response.evidence) };
    case "voidCopy":
      return bytes(response.pdf);
    case "effects":
      return response.effects;
    case "verify":
      return undefined;
    default:
      return response;
  }
}

describe("signing wire", () => {
  it.each(cases)("$name", async (item) => {
    const { pressjet, fake } = await clientFor(item.status ?? 200, item.response);
    const outcome = invoke(pressjet, item.method, item.request);
    if (item.status !== undefined) {
      await expect(outcome).rejects.toBeInstanceOf(PressjetError);
      await expect(outcome).rejects.toMatchObject({
        status: item.status,
        code: item.response.code,
        requestId: item.response.requestId,
      });
    } else {
      expect(await outcome).toEqual(expected(item.method, item.response));
    }
    const [received] = fake.requests;
    expect(received?.method).toBe("POST");
    expect(received?.url).toBe(item.path);
    expect(JSON.parse(received?.body ?? "")).toEqual(item.request);
    expect(JSON.parse(received?.body ?? "")).not.toHaveProperty("version");
  });

  it("the envelope goes back untouched", async () => {
    const envelope = JSON.parse(JSON.stringify(wire.envelope)) as Envelope;
    expect(envelope).toHaveProperty("futureField");
    const { pressjet, fake } = await clientFor(200, { effects: [] });
    await pressjet.signing.effects({ envelope });
    const sent = JSON.parse(fake.requests[0]?.body ?? "") as Json;
    expect(sent.envelope).toEqual(wire.envelope);
    expect((sent.envelope as Json).futureField).toEqual({ a: 1.5 });

    const transition = { envelope: wire.envelope, events: wire.events, effects: [] };
    const { pressjet: second } = await clientFor(200, transition);
    const returned = await second.signing.revoke({ envelope });
    expect(returned.envelope).toEqual(wire.envelope);
    expect(returned.envelope.futureField).toEqual({ a: 1.5 });
  });

  it("refusals keep their code and details", async () => {
    const problem = {
      type: "https://example.test/x",
      title: "Too big",
      status: 413,
      code: "prepared_pdf_too_large",
      detail: "too many bytes",
      requestId: "req_1",
      maxBytes: 1000,
      max: 32,
      expected: "abc",
      seq: 3,
      diagnostics: [{ code: "x" }],
    };
    const { pressjet } = await clientFor(413, problem);
    const failure = await pressjet.signing
      .revoke({ envelope: wire.envelope as Envelope })
      .catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(PressjetError);
    const error = failure as PressjetError;
    expect(error.code).toBe(ErrorCode.PreparedPdfTooLarge);
    expect(error.detail).toBe("too many bytes");
    expect(error.extensions).toEqual({
      maxBytes: 1000,
      max: 32,
      expected: "abc",
      seq: 3,
      diagnostics: [{ code: "x" }],
    });
  });

  it("every signing code is listed", () => {
    const codes = Object.values(ErrorCode);
    for (const code of [
      "clock_behind",
      "consent_required",
      "decision_already_recorded",
      "decline_has_signature_values",
      "distinct_recipients_required",
      "envelope_closed",
      "envelope_expired",
      "envelope_seal_invalid",
      "envelope_version_unsupported",
      "event_chain_broken",
      "expiry_invalid",
      "incompatible_template",
      "invitation_invalid",
      "layout_invalid",
      "prepared_pdf_too_large",
      "prior_acceptance_changed",
      "recipient_count_mismatch",
      "revision_hash_mismatch",
      "signature_image_invalid",
      "signature_image_missing",
      "signature_initials_invalid",
      "signature_name_invalid",
      "signer_count_invalid",
      "signing_failed",
      "signing_field_invalid",
      "signing_keys_not_configured",
      "template_changed",
      "void_reason_invalid",
      "waiting_for_previous_signer",
    ]) {
      expect(codes).toContain(code);
    }
  });

  it("verify sends an empty event list as is", async () => {
    const { pressjet, fake } = await clientFor(200, {});
    await pressjet.signing.verify({ envelope: wire.envelope as Envelope, events: [] });
    const body = fake.requests[0]?.body ?? "";
    expect(body).toContain('"events":[]');
    expect((JSON.parse(body) as Json).events).toEqual([]);
  });

  it("verify without events checks only the seal", async () => {
    const { pressjet, fake } = await clientFor(200, {});
    await pressjet.signing.verify({ envelope: wire.envelope as Envelope });
    expect(JSON.parse(fake.requests[0]?.body ?? "")).not.toHaveProperty("events");
  });

  it("decide refuses an answer without a transition member", async () => {
    const decided = cases.find((item) => item.method === "decide" && item.status === undefined);
    if (decided === undefined) throw new Error("no decide case");
    const { transition: _dropped, ...withoutTransition } = decided.response;
    const { pressjet } = await clientFor(200, withoutTransition);
    await expect(invoke(pressjet, "decide", decided.request)).rejects.toThrow(/no "transition"/);
  });

  it("decide returns a null transition for a repeated decision", async () => {
    const decided = cases.find((item) => item.method === "decide" && item.status === undefined);
    if (decided === undefined) throw new Error("no decide case");
    const { pressjet } = await clientFor(200, { ...decided.response, transition: null });
    const outcome = (await invoke(pressjet, "decide", decided.request)) as { transition: unknown };
    expect(outcome.transition).toBeNull();
  });

  it("empty optional strings are not sent", async () => {
    const { pressjet, fake } = await clientFor(200, { revision: wire.revision ?? {}, pdf: "" });
    await pressjet.signing.prepareTemplate({ templateId: "t", data: {}, templateSha256: "" });
    expect(JSON.parse(fake.requests[0]?.body ?? "")).not.toHaveProperty("templateSha256");

    const { pressjet: second, fake: secondFake } = await clientFor(200, { pdf: "" });
    await second.signing.voidCopy({
      envelope: wire.envelope as Envelope,
      pdf: new Uint8Array([1]),
      label: "",
    });
    expect(JSON.parse(secondFake.requests[0]?.body ?? "")).not.toHaveProperty("label");
  });

  it("preparePdf takes fields with a required mark and no anchorId", () => {
    type Field = Parameters<Pressjet["signing"]["preparePdf"]>[0]["fields"][number];
    expectTypeOf<Field>().toEqualTypeOf<SigningFieldInput>();
    expectTypeOf<SigningFieldInput["mark"]>().toEqualTypeOf<"signature" | "initials">();
    expectTypeOf<SigningFieldInput>().not.toHaveProperty("anchorId");
  });

  it("verify returns nothing", () => {
    const pressjet = new Pressjet({ baseUrl: "http://localhost" });
    expectTypeOf(pressjet.signing.verify).returns.toEqualTypeOf<Promise<void>>();
  });
});
