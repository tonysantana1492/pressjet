/**
 * The stateless signing routes (`/v1/signing/*`): the integrator keeps the envelope and the
 * events in its own storage and passes them back with each call.
 *
 * Envelopes, revisions and events are opaque: this group sends the very values it was given and
 * returns the very values the server answered, never rebuilding them.
 *
 * @module
 */

import { decodeBase64, toBase64Input } from "./base64.js";
import type { RequestOptions } from "./http.js";
import type {
  BinaryInput,
  ClientFacts,
  Decided,
  Decision,
  Effect,
  Envelope,
  PreparedTemplate,
  Receipt,
  Revision,
  Sealed,
  SignerView,
  SigningEvent,
  SigningFieldInput,
  Transition,
} from "./types.js";

/** Sends one signing request and returns the parsed answer with its request id. */
export type SigningTransport = (
  path: string,
  body: Record<string, unknown>,
  options?: RequestOptions,
) => Promise<{ value: unknown; requestId: string }>;

function unexpected(reason: string, requestId: string): TypeError {
  return new TypeError(`Unexpected answer from Pressjet: ${reason} (request ${requestId})`);
}

function record(value: unknown, what: string, requestId: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw unexpected(`${what} is not an object`, requestId);
  }
  return Object.fromEntries(Object.entries(value));
}

function member(value: unknown, key: string, requestId: string): unknown {
  const found = record(value, "the answer", requestId)[key];
  if (found === undefined) throw unexpected(`no "${key}"`, requestId);
  return found;
}

function bytesMember(value: unknown, key: string, requestId: string): Uint8Array {
  const text = member(value, key, requestId);
  if (typeof text !== "string") throw unexpected(`"${key}" is not a string`, requestId);
  return decodeBase64(text);
}

function transitionOf(value: unknown, requestId: string): Transition {
  const parts = record(value, "the transition", requestId);
  for (const key of ["envelope", "events", "effects"] as const) {
    if (parts[key] === undefined) throw unexpected(`no "${key}"`, requestId);
  }
  // The values are passed through as parsed, never rebuilt.
  return parts as unknown as Transition;
}

/** The input of {@link Signing.prepareTemplate}. */
export interface PrepareTemplateRequest {
  /** A template of the server's registry. */
  templateId: string;
  /** The template's data. */
  data: Record<string, unknown>;
  /** Refuses with `template_changed` unless the registry template has this digest. An empty string is not sent. */
  templateSha256?: string | undefined;
}

/** The input of {@link Signing.preparePdf}. */
export interface PreparePdfRequest {
  /** The PDF to sign: bytes, base64 or a `data:` URL. */
  pdf: BinaryInput;
  /** Where the signers' marks go; 1 to 256 fields. */
  fields: readonly SigningFieldInput[];
}

/** The input of {@link Signing.open}. */
export interface OpenRequest {
  revision: Revision;
  /** One email address per signing slot, in signing order. */
  recipients: readonly string[];
  /** When the invitations lapse, an ISO 8601 instant; the server's default otherwise. */
  expiresAt?: string | undefined;
}

/** The input of {@link Signing.view}. */
export interface ViewRequest {
  envelope: Envelope;
  /** The invitation token from the `invite` effect. */
  token: string;
}

/** The input of {@link Signing.decide}. */
export interface DecideRequest {
  envelope: Envelope;
  token: string;
  decision: Decision;
  client?: ClientFacts | undefined;
  /** The drawn signature as a PNG: bytes, base64 or a `data:` URL. */
  signatureImage?: BinaryInput | undefined;
  /** The drawn initials as a PNG. */
  initialsImage?: BinaryInput | undefined;
}

/** The input of {@link Signing.revoke} and {@link Signing.effects}. */
export interface EnvelopeRequest {
  envelope: Envelope;
}

/** The input of {@link Signing.seal}. */
export interface SealRequest {
  envelope: Envelope;
  /** The exact PDF bytes of the revision. */
  pdf: BinaryInput;
  /** The signers' drawn images, when they drew any. */
  images?: readonly BinaryInput[] | undefined;
}

/** The input of {@link Signing.void}. */
export interface VoidRequest {
  envelope: Envelope;
  reason: string;
}

/** The input of {@link Signing.voidCopy}. */
export interface VoidCopyRequest {
  envelope: Envelope;
  pdf: BinaryInput;
  /** The text across every page; the server's default otherwise. An empty string is not sent. */
  label?: string | undefined;
}

/** The input of {@link Signing.verify}. */
export interface VerifyEnvelopeRequest {
  envelope: Envelope;
  /** The envelope's stored events, to check their hash chain too. Omitted, only the seal is checked; `[]` is sent as is. */
  events?: readonly SigningEvent[] | undefined;
}

/** The stateless signing group, reached as `pressjet.signing`. Refusals are thrown as `PressjetError`. */
export class Signing {
  readonly #call: SigningTransport;

  /** Created by the client. */
  constructor(call: SigningTransport) {
    this.#call = call;
  }

  /** Prepares a registry template: renders it and fixes the revision (`POST /v1/signing/prepare`). Keep the PDF. */
  async prepareTemplate(
    request: PrepareTemplateRequest,
    options?: RequestOptions,
  ): Promise<PreparedTemplate> {
    const body: Record<string, unknown> = { templateId: request.templateId, data: request.data };
    if (request.templateSha256 !== undefined && request.templateSha256 !== "") {
      body.templateSha256 = request.templateSha256;
    }
    const { value, requestId } = await this.#call("/v1/signing/prepare", body, options);
    return {
      revision: member(value, "revision", requestId) as Revision,
      pdf: bytesMember(value, "pdf", requestId),
    };
  }

  /** Prepares your own PDF with the given signing fields (`POST /v1/signing/prepare`). */
  async preparePdf(request: PreparePdfRequest, options?: RequestOptions): Promise<{ revision: Revision }> {
    const body = { pdf: toBase64Input(request.pdf), fields: request.fields };
    const { value, requestId } = await this.#call("/v1/signing/prepare", body, options);
    return { revision: member(value, "revision", requestId) as Revision };
  }

  /** Opens an envelope for the recipients (`POST /v1/signing/open`). */
  async open(request: OpenRequest, options?: RequestOptions): Promise<Transition> {
    const body: Record<string, unknown> = { revision: request.revision, recipients: request.recipients };
    if (request.expiresAt !== undefined) body.expiresAt = request.expiresAt;
    const { value, requestId } = await this.#call("/v1/signing/open", body, options);
    return transitionOf(value, requestId);
  }

  /** What the holder of an invitation token sees (`POST /v1/signing/view`). */
  async view(request: ViewRequest, options?: RequestOptions): Promise<SignerView> {
    const body = { envelope: request.envelope, token: request.token };
    const { value, requestId } = await this.#call("/v1/signing/view", body, options);
    return record(value, "the view", requestId) as unknown as SignerView;
  }

  /** Records a signer's decision (`POST /v1/signing/decide`). `transition` is null for a repeat of a recorded decision. */
  async decide(request: DecideRequest, options?: RequestOptions): Promise<Decided> {
    const body: Record<string, unknown> = {
      envelope: request.envelope,
      token: request.token,
      decision: request.decision,
    };
    if (request.client !== undefined) body.client = request.client;
    if (request.signatureImage !== undefined) body.signatureImage = toBase64Input(request.signatureImage);
    if (request.initialsImage !== undefined) body.initialsImage = toBase64Input(request.initialsImage);
    const { value, requestId } = await this.#call("/v1/signing/decide", body, options);
    const receipt = member(value, "receipt", requestId) as Receipt;
    // Only an explicit null means "already recorded"; a missing member is an unexpected answer.
    const transition = member(value, "transition", requestId);
    return { receipt, transition: transition === null ? null : transitionOf(transition, requestId) };
  }

  /** Withdraws the invitations (`POST /v1/signing/revoke`). */
  async revoke(request: EnvelopeRequest, options?: RequestOptions): Promise<Transition> {
    const { value, requestId } = await this.#call(
      "/v1/signing/revoke",
      { envelope: request.envelope },
      options,
    );
    return transitionOf(value, requestId);
  }

  /** Seals the signed PDF and builds the evidence file (`POST /v1/signing/seal`). */
  async seal(request: SealRequest, options?: RequestOptions): Promise<Sealed> {
    const body: Record<string, unknown> = { envelope: request.envelope, pdf: toBase64Input(request.pdf) };
    if (request.images !== undefined) body.images = request.images.map(toBase64Input);
    const { value, requestId } = await this.#call("/v1/signing/seal", body, options);
    return {
      transition: transitionOf(member(value, "transition", requestId), requestId),
      pdf: bytesMember(value, "pdf", requestId),
      evidence: bytesMember(value, "evidence", requestId),
    };
  }

  /** Voids the envelope (`POST /v1/signing/void`). */
  async void(request: VoidRequest, options?: RequestOptions): Promise<Transition> {
    const body = { envelope: request.envelope, reason: request.reason };
    const { value, requestId } = await this.#call("/v1/signing/void", body, options);
    return transitionOf(value, requestId);
  }

  /** Returns the PDF marked as void (`POST /v1/signing/void-copy`). */
  async voidCopy(request: VoidCopyRequest, options?: RequestOptions): Promise<Uint8Array> {
    const body: Record<string, unknown> = { envelope: request.envelope, pdf: toBase64Input(request.pdf) };
    if (request.label !== undefined && request.label !== "") body.label = request.label;
    const { value, requestId } = await this.#call("/v1/signing/void-copy", body, options);
    return bytesMember(value, "pdf", requestId);
  }

  /** The effects the envelope still calls for (`POST /v1/signing/effects`). */
  async effects(request: EnvelopeRequest, options?: RequestOptions): Promise<Effect[]> {
    const { value, requestId } = await this.#call(
      "/v1/signing/effects",
      { envelope: request.envelope },
      options,
    );
    const effects = member(value, "effects", requestId);
    if (!Array.isArray(effects)) throw unexpected('"effects" is not an array', requestId);
    return effects as Effect[];
  }

  /** Checks the envelope's seal, and its event chain when `events` is given. A refusal is thrown. */
  async verify(request: VerifyEnvelopeRequest, options?: RequestOptions): Promise<void> {
    const body: Record<string, unknown> = { envelope: request.envelope };
    if (request.events !== undefined) body.events = request.events;
    await this.#call("/v1/signing/verify", body, options);
  }
}
