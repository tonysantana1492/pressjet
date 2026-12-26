/**
 * The Pressjet client.
 *
 * @module
 */

import {
  readCheck,
  readHealth,
  readInfo,
  parseJson,
  readPdfText,
  readPreview,
  readRaster,
  readSignatureValidation,
  readVerification,
} from "./answers.js";
import { toBase64Input } from "./base64.js";
import type { PressjetElement } from "./components.js";
import { Batches } from "./batches.js";
import { Documents } from "./documents.js";
import { type FetchLike, type HttpRequest, type RequestOptions, send, type TransportConfig } from "./http.js";
import { isBrowser, readEnvironment } from "./runtime.js";
import { readTicket, ticketBody, type RenderTicket, type TicketRequest } from "./tickets.js";
import { Signing } from "./signing.js";
import type {
  BinaryInput,
  CheckResult,
  DocumentNode,
  Flow,
  FontFile,
  HealthResult,
  HtmlCheckOptions,
  HtmlOptions,
  OverlayMark,
  PdfTextPage,
  PreviewResult,
  RasterOptions,
  RasterResult,
  ServerInfo,
  EncryptionOptions,
  SignatureOptions,
  SignatureValidationOptions,
  SignatureValidationReport,
  TextEdit,
  VerificationResult,
} from "./types.js";
import { VERSION } from "./version.js";

/** The server origin used when neither `baseUrl` nor `PRESSJET_URL` is set. */
export const DEFAULT_BASE_URL = "http://localhost:8080";
/** The default timeout for a whole call, retries included: 60 seconds. */
export const DEFAULT_TIMEOUT_MS = 60_000;
/** The default number of retries. */
export const DEFAULT_MAX_RETRIES = 2;
/** The default answer size limit: 128 MiB. */
export const DEFAULT_MAX_RESPONSE_BYTES = 128 * 1024 * 1024;

const PROTOCOL_VERSION = 1;
const PDF = "application/pdf";
const JSON_TYPE = "application/json";

/** Options of the {@link Pressjet} client. */
export interface PressjetOptions {
  /**
   * Sent as `Authorization: Bearer <key>`. Defaults to `PRESSJET_API_KEY` where an environment
   * exists. Use only publishable `pj_pk_` keys in browsers.
   */
  apiKey?: string | undefined;
  /** The server origin. Defaults to `PRESSJET_URL`, else `http://localhost:8080`. */
  baseUrl?: string | undefined;
  /** Milliseconds for a whole call, retries included. Defaults to 60000. */
  timeoutMs?: number | undefined;
  /** Retries after 429, 502, 503, 504 and connection failures. Defaults to 2. */
  maxRetries?: number | undefined;
  /** Larger answers fail instead of filling memory. Defaults to 128 MiB. */
  maxResponseBytes?: number | undefined;
  /** Extra headers on every request. */
  headers?: Record<string, string> | undefined;
  /** A `fetch` implementation. Defaults to the global `fetch`. */
  fetch?: FetchLike | undefined;
}

/** A document to render: a {@link DocumentNode} from the builders, or a `<Document>` JSX element. */
export type DocumentInput = DocumentNode | PressjetElement;

/**
 * Per-call options of {@link Pressjet.generate}, {@link Pressjet.preview}, {@link Pressjet.check}
 * and {@link Pressjet.overlay}.
 */
export interface RenderOptions extends RequestOptions {
  /** Font files the document may name in `fontFamily`, besides the built-in and installed ones; up to 32. */
  fonts?: readonly FontFile[] | undefined;
}

/** Per-call options of {@link Pressjet.verify}. */
export interface VerifyOptions extends RequestOptions {
  /**
   * The Ed25519 public key to check the signature with, base64url without padding, as
   * {@link ServerInfo.verificationKey} lists it. Defaults to the server's own key.
   */
  publicKey?: string | undefined;
  /** The source document, to check that the code names this one: its digest is compared with the code's. */
  layout?: DocumentInput | unknown;
}

function encodeFonts(fonts: readonly FontFile[]): Record<string, unknown>[] {
  return fonts.map((font) => {
    const encoded: Record<string, unknown> = {};
    if (font.family !== undefined) encoded.family = font.family;
    if (font.weight !== undefined) encoded.weight = font.weight;
    if (font.style !== undefined) encoded.style = font.style;
    encoded.src = toBase64Input(font.src);
    return encoded;
  });
}

function documentBody(document: unknown, fonts: readonly FontFile[] | undefined): Record<string, unknown> {
  const body: Record<string, unknown> = { version: PROTOCOL_VERSION, layout: document };
  if (fonts !== undefined) body.fonts = encodeFonts(fonts);
  return body;
}

function htmlBody(html: string, settings: HtmlOptions): Record<string, unknown> {
  const { images, fonts, created, ...rest } = settings;
  const body: Record<string, unknown> = { ...rest, version: PROTOCOL_VERSION, html };
  if (images !== undefined) {
    body.images = Object.fromEntries(
      Object.entries(images).map(([url, value]) => [url, toBase64Input(value)]),
    );
  }
  if (fonts !== undefined) body.fonts = encodeFonts(fonts);
  if (created !== undefined) body.created = created instanceof Date ? created.toISOString() : created;
  return body;
}

function positive(name: string, value: number): number {
  if (!Number.isFinite(value) || value <= 0) {
    throw new RangeError(`${name} must be a positive number, got ${value}`);
  }
  return value;
}

function retries(value: number): number {
  if (!Number.isInteger(value) || value < 0) {
    throw new RangeError(`maxRetries must be a whole number of zero or more, got ${value}`);
  }
  return value;
}

function defaultFetch(): FetchLike {
  if (typeof fetch !== "function") {
    throw new TypeError("This runtime has no global fetch; pass one with the fetch option");
  }
  return (input, init) => fetch(input, init);
}

/**
 * The Pressjet client. Every operation is safe to retry and retried on transient failures;
 * refusals are thrown as `PressjetError`.
 *
 * @example
 * ```ts
 * const pressjet = new Pressjet({ apiKey: process.env.PRESSJET_API_KEY });
 * const pdf = await pressjet.generate(invoice);
 * ```
 */
export class Pressjet {
  readonly #config: TransportConfig;

  /** The stateless signing routes, for keeping envelopes in your own database. */
  readonly signing: Signing;

  /** Saved documents: renders the server keeps for the key's project. */
  readonly documents: Documents;

  /** Batches: one stored template rendered for many records, in the background. */
  readonly batches: Batches;

  /** Creates a client; options fall back to the environment, then to the defaults. */
  constructor(options: PressjetOptions = {}) {
    const baseUrl = options.baseUrl ?? readEnvironment("PRESSJET_URL") ?? DEFAULT_BASE_URL;
    this.#config = {
      baseUrl: baseUrl.replace(/\/+$/, ""),
      apiKey: options.apiKey ?? readEnvironment("PRESSJET_API_KEY"),
      timeoutMs: positive("timeoutMs", options.timeoutMs ?? DEFAULT_TIMEOUT_MS),
      maxRetries: retries(options.maxRetries ?? DEFAULT_MAX_RETRIES),
      maxResponseBytes: positive("maxResponseBytes", options.maxResponseBytes ?? DEFAULT_MAX_RESPONSE_BYTES),
      headers: { ...options.headers },
      fetch: options.fetch ?? defaultFetch(),
      userAgent: isBrowser() ? undefined : `pressjet-typescript/${VERSION}`,
    };
    this.signing = new Signing((path, body, request) =>
      this.#json({ method: "POST", path, accept: JSON_TYPE, body }, request),
    );
    this.documents = new Documents({
      send: (request, call) => send(this.#config, request, call),
      // A presigned URL carries its own authorization: neither the key nor custom headers go there.
      download: (url, call) =>
        send(
          { ...this.#config, baseUrl: "", apiKey: undefined, headers: {} },
          { method: "GET", path: url, accept: PDF },
          call,
        ),
      documentBody,
      htmlBody,
    });
    this.batches = new Batches({ send: (request, call) => send(this.#config, request, call) });
  }

  /** The server origin this client talks to. */
  get baseUrl(): string {
    return this.#config.baseUrl;
  }

  async #bytes(path: string, body: Record<string, unknown>, options?: RequestOptions): Promise<Uint8Array> {
    const answer = await send(this.#config, { method: "POST", path, accept: PDF, body }, options);
    return answer.body;
  }

  async #json(
    request: HttpRequest,
    options?: RequestOptions,
  ): Promise<{ value: unknown; requestId: string }> {
    const answer = await send(this.#config, request, options);
    return { value: parseJson(answer.body, answer.requestId), requestId: answer.requestId };
  }

  async #check(body: Record<string, unknown>, options?: RequestOptions): Promise<CheckResult> {
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/check", accept: JSON_TYPE, body },
      options,
    );
    return readCheck(value, requestId);
  }

  /** Renders a document to PDF bytes (`POST /v1/generate`), with the request's `fonts` if given. */
  generate(document: DocumentInput, options: RenderOptions = {}): Promise<Uint8Array> {
    const { fonts, ...request } = options;
    return this.#bytes("/v1/generate", documentBody(document, fonts), request);
  }

  /**
   * Prints populated HTML and its print CSS (`POST /v1/html`) with the same engine as
   * `generate`, or with the server's optional reference service when `engine` is `"reference"`.
   */
  html(html: string, settings: HtmlOptions = {}, options?: RequestOptions): Promise<Uint8Array> {
    return this.#bytes("/v1/html", htmlBody(html, settings), options);
  }

  /** Prints HTML with binary JPEG or PNG attachments named by their image src. */
  async htmlMultipart(
    html: string,
    images: Readonly<Record<string, Uint8Array>>,
    settings: Omit<HtmlOptions, "engine"> = {},
    options?: RequestOptions,
  ): Promise<Uint8Array> {
    const form = new FormData();
    form.append("request", JSON.stringify(htmlBody(html, settings)));
    for (const [name, bytes] of Object.entries(images)) {
      form.append(name, new Blob([Uint8Array.from(bytes)]), "image");
    }
    const answer = await send(this.#config, { method: "POST", path: "/v1/html", accept: PDF, form }, options);
    return answer.body;
  }

  /** Renders a document and returns the PDF with one PNG per page (`POST /v1/preview`). */
  async preview(
    document: DocumentInput,
    rasterOptions: RasterOptions = {},
    options: RenderOptions = {},
  ): Promise<PreviewResult> {
    const { fonts, ...request } = options;
    const body = { ...documentBody(document, fonts), options: rasterOptions };
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/preview", accept: JSON_TYPE, body },
      request,
    );
    return readPreview(value, requestId);
  }

  /**
   * Reports what is wrong with a document's layout, without rendering it (`POST /v1/check`):
   * every problem with its place as a JSON Pointer and a stated fix. A document that cannot be
   * rendered is a report whose `ok` is false, not an error, so the document may be any JSON value,
   * such as one written by a model.
   */
  check(document: DocumentInput | unknown, options: RenderOptions = {}): Promise<CheckResult> {
    const { fonts, ...request } = options;
    return this.#check(documentBody(document, fonts), request);
  }

  /**
   * Reports what is wrong with HTML printed as by {@link Pressjet.html} (`POST /v1/check`): the
   * HTML compiler's findings, such as CSS left out or a resource not attached, come first, then
   * the layout's. Answers the same report as {@link Pressjet.check}.
   */
  checkHtml(html: string, settings: HtmlCheckOptions = {}, options?: RequestOptions): Promise<CheckResult> {
    return this.#check(htmlBody(html, settings), options);
  }

  /**
   * Reads the text of a scanned verification code (`POST /v1/verify`), in either form: the url
   * with `id`, `v`, `d`, `p` and `s` parameters, or `PJV1:id:digest:page/total:signature`. The
   * signature is checked with `publicKey`, or else the server's own key; with `layout`, the code's
   * digest is compared with that source. Codes are public, so a publishable key may call it.
   */
  async verify(code: string, options: VerifyOptions = {}): Promise<VerificationResult> {
    const { publicKey, layout, ...request } = options;
    const body: Record<string, unknown> = { version: PROTOCOL_VERSION, code };
    if (publicKey !== undefined) body.publicKey = publicKey;
    if (layout !== undefined) body.layout = layout;
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/verify", accept: JSON_TYPE, body },
      request,
    );
    return readVerification(value, requestId);
  }

  /** Draws a flow on fixed pages, optionally followed by the pages of other PDFs (`POST /v1/draw`). */
  draw(flow: Flow, appendPdfs?: readonly BinaryInput[], options?: RequestOptions): Promise<Uint8Array> {
    const body: Record<string, unknown> = { version: PROTOCOL_VERSION, flow };
    if (appendPdfs !== undefined) body.appendPdfs = appendPdfs.map(toBase64Input);
    return this.#bytes("/v1/draw", body, options);
  }

  /** Joins PDFs into one, in order (`POST /v1/merge`). */
  merge(pdfs: readonly BinaryInput[], options?: RequestOptions): Promise<Uint8Array> {
    return this.#bytes("/v1/merge", { version: PROTOCOL_VERSION, pdfs: pdfs.map(toBase64Input) }, options);
  }

  /**
   * Paints marks over the pages of an unsigned PDF (`POST /v1/overlay`). Each mark's content is
   * rendered into its box and drawn upright on the page as a reader shows it, in order.
   */
  overlay(pdf: BinaryInput, marks: readonly OverlayMark[], options: RenderOptions = {}): Promise<Uint8Array> {
    const { fonts, ...request } = options;
    const body: Record<string, unknown> = { version: PROTOCOL_VERSION, pdf: toBase64Input(pdf), marks };
    if (fonts !== undefined) body.fonts = encodeFonts(fonts);
    return this.#bytes("/v1/overlay", body, request);
  }

  /**
   * Changes text an unsigned PDF already shows (`POST /v1/edit-text`), in order. The new text takes
   * the font, size and color of the old, and what follows it moves. `onMissingGlyph: "substitute"`
   * uses a similar font for characters the PDF's own font lacks; by default they are refused.
   */
  editText(
    pdf: BinaryInput,
    edits: readonly TextEdit[],
    options: RenderOptions & { onMissingGlyph?: "error" | "substitute" | undefined } = {},
  ): Promise<Uint8Array> {
    const { fonts, onMissingGlyph, ...request } = options;
    const body = dropUndefined({
      version: PROTOCOL_VERSION,
      pdf: toBase64Input(pdf),
      edits: edits.map((edit) => dropUndefined({ ...edit })),
      onMissingGlyph,
      fonts: fonts === undefined ? undefined : encodeFonts(fonts),
    });
    return this.#bytes("/v1/edit-text", body, request);
  }

  /** Reads the text blocks of a PDF's pages, all or those of `pages` (`POST /v1/read-text`). */
  async readText(
    pdf: BinaryInput,
    textOptions: { pages?: readonly number[] | undefined } = {},
    options?: RequestOptions,
  ): Promise<PdfTextPage[]> {
    const { pages } = textOptions;
    const body = dropUndefined({
      version: PROTOCOL_VERSION,
      pdf: toBase64Input(pdf),
      options: pages === undefined ? undefined : { pages: [...pages] },
    });
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/read-text", accept: JSON_TYPE, body },
      options,
    );
    return readPdfText(value, requestId);
  }

  /** Turns a PDF's pages, or an image, into PNG images (`POST /v1/rasterize`). */
  async rasterize(
    bytes: BinaryInput,
    rasterOptions: RasterOptions = {},
    options?: RequestOptions,
  ): Promise<RasterResult> {
    const body = { version: PROTOCOL_VERSION, bytes: toBase64Input(bytes), options: rasterOptions };
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/rasterize", accept: JSON_TYPE, body },
      options,
    );
    return readRaster(value, requestId);
  }

  /**
   * Signs a PDF with the server's certificate (`POST /v1/sign`): a PAdES signature in an
   * incremental revision, so a signed PDF can be signed again and earlier signatures stay valid.
   * A server without a certificate refuses with `signing_not_configured`; `level` above `B-B`
   * without a time-stamp authority with `timestamp_authority_not_configured`.
   */
  sign(pdf: BinaryInput, signature: SignatureOptions, options?: RequestOptions): Promise<Uint8Array> {
    const { signingTime, visible, lock, ...rest } = signature;
    const fields: Record<string, unknown> = {
      ...rest,
      signingTime: signingTime instanceof Date ? signingTime.toISOString() : signingTime,
    };
    if (visible !== undefined) fields["visible"] = { ...visible, rect: [...visible.rect] };
    if (lock !== undefined) fields["lock"] = lock;
    const body = { version: PROTOCOL_VERSION, pdf: toBase64Input(pdf), signature: dropUndefined(fields) };
    return this.#bytes("/v1/sign", body, options);
  }

  /**
   * Validates every signature and document time-stamp of a PDF (`POST /v1/validate-signatures`),
   * offline: revocation data comes from the PDF itself, so sign at `B-LT` or `B-LTA` to validate
   * without the network.
   */
  async validateSignatures(
    pdf: BinaryInput,
    validation: SignatureValidationOptions = {},
    options?: RequestOptions,
  ): Promise<SignatureValidationReport> {
    const { validationTime, trustAnchors, revocation } = validation;
    const body = dropUndefined({
      version: PROTOCOL_VERSION,
      pdf: toBase64Input(pdf),
      trustAnchors:
        typeof trustAnchors === "string" || trustAnchors === undefined ? trustAnchors : [...trustAnchors],
      validationTime: validationTime instanceof Date ? validationTime.toISOString() : validationTime,
      revocation,
    });
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/validate-signatures", accept: JSON_TYPE, body },
      options,
    );
    return readSignatureValidation(value, requestId);
  }

  /** Protects an unsigned PDF with AES-256 passwords (`POST /v1/encrypt`). Signed PDFs are refused. */
  encrypt(pdf: BinaryInput, encryption: EncryptionOptions, options?: RequestOptions): Promise<Uint8Array> {
    const fields = dropUndefined({
      ...encryption,
      permissions: encryption.permissions === undefined ? undefined : [...encryption.permissions],
    });
    return this.#bytes(
      "/v1/encrypt",
      { version: PROTOCOL_VERSION, pdf: toBase64Input(pdf), encryption: fields },
      options,
    );
  }

  /** Renders application data against an operator-supplied template ID. */
  renderTemplate(id: string, data: Record<string, unknown>, options?: RequestOptions): Promise<Uint8Array> {
    if (!/^[a-z0-9][a-z0-9-]{0,63}$/.test(id)) throw new RangeError("Invalid template ID");
    return this.#bytes(`/v1/templates/${id}/render`, { version: PROTOCOL_VERSION, data }, options);
  }

  /**
   * Asks for a render ticket (`POST /v1/tickets`) with this client's secret key. Hand the whole
   * answer to the browser, which calls {@link Pressjet.renderWithTicket} with it.
   */
  async createTicket(request: TicketRequest, options?: RequestOptions): Promise<RenderTicket> {
    const { value, requestId } = await this.#json(
      { method: "POST", path: "/v1/tickets", accept: JSON_TYPE, body: ticketBody(request) },
      options,
    );
    return readTicket(value, requestId);
  }

  /**
   * Runs the request a ticket opens and returns the answer's bytes: a PDF, or the JSON of a
   * check or preview. In a browser, create the client with only `baseUrl`. A ticket that pinned a
   * body sends that exact text; otherwise pass `body`.
   */
  async renderWithTicket(
    ticket: RenderTicket,
    options: RequestOptions & { body?: unknown } = {},
  ): Promise<Uint8Array> {
    const { body, ...request } = options;
    const sendsBody = ticket.method === "POST";
    if (!sendsBody && body !== undefined) {
      throw new TypeError("This ticket opens a stored PDF; it takes no body");
    }
    if (sendsBody && ticket.body !== undefined && body !== undefined) {
      throw new TypeError("This ticket pinned its body; send it as issued");
    }
    if (sendsBody && ticket.body === undefined && body === undefined) {
      throw new TypeError("This ticket pinned no body; pass one");
    }
    const content = !sendsBody ? {} : ticket.body === undefined ? { body } : { raw: ticket.body };
    const answer = await send(
      this.#config,
      { method: ticket.method, path: ticket.path, accept: "*/*", ...content },
      { ...request, headers: { ...request.headers, authorization: `Bearer ${ticket.ticket}` } },
    );
    return answer.body;
  }

  /**
   * The full URL of a link or `job-pdf` ticket on this client's server, for an `<iframe>`, a
   * link or `window.open`.
   */
  ticketUrl(ticket: RenderTicket): string {
    if (ticket.url === undefined) throw new TypeError("This ticket is not a link; issue it with link: true");
    return `${this.#config.baseUrl}${ticket.url}`;
  }

  /** What the server offers and its limits (`GET /v1/info`). */
  async info(options?: RequestOptions): Promise<ServerInfo> {
    const { value, requestId } = await this.#json(
      { method: "GET", path: "/v1/info", accept: JSON_TYPE },
      options,
    );
    return readInfo(value, requestId);
  }

  /** Liveness (`GET /health`). */
  async health(options?: RequestOptions): Promise<HealthResult> {
    const { value, requestId } = await this.#json(
      { method: "GET", path: "/health", accept: JSON_TYPE },
      options,
    );
    return readHealth(value, requestId);
  }
}

function dropUndefined(fields: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(fields).filter(([, value]) => value !== undefined));
}
