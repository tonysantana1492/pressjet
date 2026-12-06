/**
 * Saved documents: renders the server keeps (`"store": true`), read, listed and deleted by the
 * project of the client's key.
 *
 * @module
 */

import { parseJson } from "./answers.js";
import type { HttpAnswer, HttpRequest, RequestOptions } from "./http.js";
import { newRequestId } from "./runtime.js";
import type { FontFile, HtmlOptions } from "./types.js";

const JSON_TYPE = "application/json";
const PDF = "application/pdf";
const DOCUMENT_ID = /^doc_[0-9a-f]{32}$/;
const TEMPLATE_ID = /^[a-z0-9][a-z0-9-]{0,63}$/;

/** A saved document, as `"store": true` and `GET /v1/documents/{id}` answer it. */
export interface StoredDocument {
  /** `doc_` and 32 hexadecimal digits. */
  id: string;
  /** The PDF's length. */
  bytes: number;
  /** The PDF's SHA-256, in lowercase hexadecimal. */
  sha256: string;
  pages: number;
  /** The PDF's path on the server, `/v1/documents/{id}/pdf`. */
  url: string;
  /** RFC 3339, UTC. */
  createdAt: string;
  /** When the server removes it (RFC 3339, UTC), or null when it is kept until deleted. */
  expiresAt: string | null;
  /** The labels it was stored with. */
  metadata: Record<string, string>;
}

/** One page of {@link Documents.list}. */
export interface DocumentList {
  documents: StoredDocument[];
  /** Pass as `after` for the next page; null on the last one. */
  next: string | null;
}

/** Per-call options of the calls that store a render. */
export interface StoreOptions extends RequestOptions {
  /** Up to 16 labels, keys of 1 to 64 characters and values of at most 256, kept as given. */
  metadata?: Readonly<Record<string, string>> | undefined;
}

/** Options of {@link Documents.list}. */
export interface ListDocumentsOptions extends RequestOptions {
  /** The `next` of the previous page. */
  after?: string | undefined;
  /** 1 to 100; the server's default is 20. */
  limit?: number | undefined;
}

/** What the client lends the group: its transport and request bodies. */
export interface DocumentsTransport {
  send(request: HttpRequest, options?: RequestOptions): Promise<HttpAnswer>;
  /** Fetches an absolute URL without the API key or the client's headers. */
  download(url: string, options?: RequestOptions): Promise<HttpAnswer>;
  documentBody(document: unknown, fonts: readonly FontFile[] | undefined): Record<string, unknown>;
  htmlBody(html: string, settings: HtmlOptions): Record<string, unknown>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function documentId(id: string): string {
  if (!DOCUMENT_ID.test(id)) throw new RangeError("Invalid document ID");
  return id;
}

/** Reads one document from an answer. */
export function readDocument(value: unknown, requestId: string): StoredDocument {
  const wrong = (what: string): TypeError =>
    new TypeError(`Unexpected answer from Pressjet: ${what} (request ${requestId})`);
  if (!isRecord(value)) throw wrong("the document is not an object");
  const { id, bytes, sha256, pages, url, createdAt, expiresAt, metadata } = value;
  if (typeof id !== "string" || !DOCUMENT_ID.test(id)) throw wrong('"id" is not a document id');
  if (typeof bytes !== "number" || typeof pages !== "number") throw wrong("the sizes are not numbers");
  if (typeof sha256 !== "string" || typeof url !== "string" || typeof createdAt !== "string")
    throw wrong('"sha256", "url" or "createdAt" is not text');
  if (expiresAt !== null && typeof expiresAt !== "string") throw wrong('"expiresAt" is not text or null');
  if (!isRecord(metadata)) throw wrong('"metadata" is not an object');
  const labels: Record<string, string> = {};
  for (const [name, label] of Object.entries(metadata)) {
    if (typeof label !== "string") throw wrong('"metadata" holds a value that is not text');
    labels[name] = label;
  }
  return { id, bytes, sha256, pages, url, createdAt, expiresAt, metadata: labels };
}

/**
 * The saved-document calls (`pressjet.documents`). They need a secret key, and a server with
 * the durable jobs database; otherwise the server refuses with `storage_unavailable`.
 */
export class Documents {
  readonly #transport: DocumentsTransport;

  /** @internal Use `pressjet.documents`. */
  constructor(transport: DocumentsTransport) {
    this.#transport = transport;
  }

  async #store(path: string, body: Record<string, unknown>, options: StoreOptions): Promise<StoredDocument> {
    const { metadata, ...request } = options;
    const stored: Record<string, unknown> = { ...body, store: true };
    if (metadata !== undefined) stored.metadata = { ...metadata };
    // One key for the call, kept across its retries: a retry gets the same document.
    const headers = { "idempotency-key": newRequestId(), ...request.headers };
    return this.#read({ method: "POST", path, accept: JSON_TYPE, body: stored }, { ...request, headers });
  }

  async #read(request: HttpRequest, options?: RequestOptions): Promise<StoredDocument> {
    const answer = await this.#transport.send(request, options);
    return readDocument(parseJson(answer.body, answer.requestId), answer.requestId);
  }

  /** Renders a document and keeps the PDF (`POST /v1/generate` with `"store": true`). */
  generate(
    document: unknown,
    options: StoreOptions & { fonts?: readonly FontFile[] | undefined } = {},
  ): Promise<StoredDocument> {
    const { fonts, ...rest } = options;
    return this.#store("/v1/generate", this.#transport.documentBody(document, fonts), rest);
  }

  /** Prints HTML and keeps the PDF (`POST /v1/html` with `"store": true`). */
  html(html: string, settings: HtmlOptions = {}, options: StoreOptions = {}): Promise<StoredDocument> {
    return this.#store("/v1/html", this.#transport.htmlBody(html, settings), options);
  }

  /** Renders a server template and keeps the PDF (`POST /v1/templates/{id}/render` with `"store": true`). */
  renderTemplate(
    id: string,
    data: Record<string, unknown>,
    options: StoreOptions = {},
  ): Promise<StoredDocument> {
    if (!TEMPLATE_ID.test(id)) throw new RangeError("Invalid template ID");
    return this.#store(`/v1/templates/${id}/render`, { version: 1, data }, options);
  }

  /** A document of the key's project (`GET /v1/documents/{id}`); another project's is `not_found`. */
  get(id: string, options?: RequestOptions): Promise<StoredDocument> {
    return this.#read({ method: "GET", path: `/v1/documents/${documentId(id)}`, accept: JSON_TYPE }, options);
  }

  /**
   * The document's PDF (`GET /v1/documents/{id}/pdf`). A server that keeps PDFs in a bucket may
   * answer with a redirect to a presigned URL; it is followed without the API key or the client's
   * headers.
   */
  async pdf(id: string, options?: RequestOptions): Promise<Uint8Array> {
    const path = `/v1/documents/${documentId(id)}/pdf`;
    const answer = await this.#transport.send({ method: "GET", path, accept: PDF, redirects: true }, options);
    if (answer.status < 300) return answer.body;
    const location = answer.headers.get("location") ?? "";
    let url: URL;
    try {
      url = new URL(location);
    } catch {
      throw new TypeError(
        `Unexpected answer from Pressjet: a redirect to no URL (request ${answer.requestId})`,
      );
    }
    if (url.protocol !== "https:" && url.protocol !== "http:") {
      throw new TypeError(
        `Unexpected answer from Pressjet: a redirect to ${url.protocol} (request ${answer.requestId})`,
      );
    }
    const download = await this.#transport.download(url.href, {
      timeoutMs: options?.timeoutMs,
      signal: options?.signal,
    });
    return download.body;
  }

  /** Deletes the document and its PDF (`DELETE /v1/documents/{id}`). */
  async delete(id: string, options?: RequestOptions): Promise<void> {
    const path = `/v1/documents/${documentId(id)}`;
    await this.#transport.send({ method: "DELETE", path, accept: JSON_TYPE }, options);
  }

  /** One page of the project's documents, ordered by id (`GET /v1/documents`). */
  async list(options: ListDocumentsOptions = {}): Promise<DocumentList> {
    const { after, limit, ...request } = options;
    const query = new URLSearchParams();
    if (after !== undefined) query.set("after", documentId(after));
    if (limit !== undefined) {
      if (!Number.isInteger(limit) || limit < 1 || limit > 100) {
        throw new RangeError(`limit must be a whole number from 1 to 100, got ${limit}`);
      }
      query.set("limit", String(limit));
    }
    const search = query.toString();
    const path = search === "" ? "/v1/documents" : `/v1/documents?${search}`;
    const answer = await this.#transport.send({ method: "GET", path, accept: JSON_TYPE }, request);
    const value = parseJson(answer.body, answer.requestId);
    if (!isRecord(value) || !Array.isArray(value.documents)) {
      throw new TypeError(`Unexpected answer from Pressjet: no documents (request ${answer.requestId})`);
    }
    const next = value.next;
    if (next !== null && typeof next !== "string") {
      throw new TypeError(
        `Unexpected answer from Pressjet: "next" is not text or null (request ${answer.requestId})`,
      );
    }
    return {
      documents: value.documents.map((item: unknown) => readDocument(item, answer.requestId)),
      next,
    };
  }
}
