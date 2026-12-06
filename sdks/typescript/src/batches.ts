/**
 * Batch rendering: one stored template rendered for many records, in the background.
 *
 * @module
 */

import { parseJson } from "./answers.js";
import type { HttpAnswer, HttpRequest, RequestOptions } from "./http.js";
import { newRequestId } from "./runtime.js";

const JSON_TYPE = "application/json";
const BATCH_ID = /^bat_[0-9a-f]{32}$/;
const DOCUMENT_ID = /^doc_[0-9a-f]{32}$/;
const TEMPLATE_ID = /^[a-z0-9][a-z0-9-]{0,63}$/;
/** The most records one batch holds. */
const MAXIMUM_RECORDS = 10_000;

/** Where a batch is. `running` becomes one of the other three once every record has finished. */
export type BatchState = "running" | "succeeded" | "partial" | "failed";

/** What a batch keeps of its records: one saved document each, or one joined document. */
export type BatchOutput = "files" | "merged";

/** A batch that was queued, as `POST /v1/templates/{id}/batch` answers. */
export interface QueuedBatch {
  /** `bat_` and 32 hexadecimal digits. */
  id: string;
  state: BatchState;
  /** The number of records. */
  total: number;
  output: BatchOutput;
  /** The batch's path on the server, `/v1/batches/{id}`. */
  url: string;
}

/** A record that failed, or (with a null `index`) a merge that did. */
export interface BatchError {
  /** The record's position in the request, from zero. */
  index: number | null;
  code: string | null;
  /** The server's reason. */
  detail: string | null;
}

/** A batch's progress and outcome, as `GET /v1/batches/{id}` answers. */
export interface Batch extends QueuedBatch {
  succeeded: number;
  failed: number;
  /** Up to 1,000 failed records. */
  errors: BatchError[];
  /** With `files`, the ids of the records' documents that succeeded, in record order. */
  documents?: string[] | undefined;
  /** With `merged`, the id of the joined document once the batch has finished. */
  merged?: string | undefined;
  /** RFC 3339, UTC. */
  createdAt: string;
  /** RFC 3339, UTC; null while the batch runs. */
  finishedAt: string | null;
}

/** Per-call options of {@link Batches.render}. */
export interface BatchOptions extends RequestOptions {
  /** `files` (the default) keeps each record's PDF as a document; `merged` joins them into one. */
  output?: BatchOutput | undefined;
  /**
   * Names the request: the same key with the same records answers the same batch. A call without one
   * sends a new random key and keeps it across its retries.
   */
  idempotencyKey?: string | undefined;
  /** Asks for a notice when the batch finishes, if the server has a receiver for the project. */
  webhook?: boolean | undefined;
}

/** What the client lends the group: its transport. */
export interface BatchesTransport {
  send(request: HttpRequest, options?: RequestOptions): Promise<HttpAnswer>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const STATES: readonly unknown[] = ["running", "succeeded", "partial", "failed"];

function readQueued(value: unknown, requestId: string): QueuedBatch {
  const wrong = (what: string): TypeError =>
    new TypeError(`Unexpected answer from Pressjet: ${what} (request ${requestId})`);
  if (!isRecord(value)) throw wrong("the batch is not an object");
  const { id, state, total, output, url } = value;
  if (typeof id !== "string" || !BATCH_ID.test(id)) throw wrong('"id" is not a batch id');
  if (!STATES.includes(state)) throw wrong('"state" is not a batch state');
  if (typeof total !== "number") throw wrong('"total" is not a number');
  if (output !== "files" && output !== "merged") throw wrong('"output" is not files or merged');
  if (typeof url !== "string") throw wrong('"url" is not text');
  return { id, state: state as BatchState, total, output, url };
}

function readBatch(value: unknown, requestId: string): Batch {
  const wrong = (what: string): TypeError =>
    new TypeError(`Unexpected answer from Pressjet: ${what} (request ${requestId})`);
  const queued = readQueued(value, requestId);
  const { succeeded, failed, errors, documents, merged, createdAt, finishedAt } = value as Record<
    string,
    unknown
  >;
  if (typeof succeeded !== "number" || typeof failed !== "number") throw wrong("the counts are not numbers");
  if (!Array.isArray(errors)) throw wrong('"errors" is not a list');
  if (typeof createdAt !== "string") throw wrong('"createdAt" is not text');
  if (finishedAt !== null && typeof finishedAt !== "string") throw wrong('"finishedAt" is not text or null');
  const batch: Batch = {
    ...queued,
    succeeded,
    failed,
    errors: errors.map((item: unknown) => {
      if (!isRecord(item)) throw wrong("an error is not an object");
      const { index, code, detail } = item;
      if (index !== null && typeof index !== "number")
        throw wrong('an error\'s "index" is not a number or null');
      return {
        index,
        code: typeof code === "string" ? code : null,
        detail: typeof detail === "string" ? detail : null,
      };
    }),
    createdAt,
    finishedAt,
  };
  if (documents !== undefined) {
    if (
      !Array.isArray(documents) ||
      documents.some((id) => typeof id !== "string" || !DOCUMENT_ID.test(id))
    ) {
      throw wrong('"documents" is not a list of document ids');
    }
    batch.documents = documents as string[];
  }
  if (merged !== undefined) {
    if (typeof merged !== "string" || !DOCUMENT_ID.test(merged)) throw wrong('"merged" is not a document id');
    batch.merged = merged;
  }
  return batch;
}

/**
 * The batch calls (`pressjet.batches`). They need a secret key, a stored template and a server
 * with the durable jobs database; otherwise the server refuses with `storage_unavailable`.
 */
export class Batches {
  readonly #transport: BatchesTransport;

  /** @internal Use `pressjet.batches`. */
  constructor(transport: BatchesTransport) {
    this.#transport = transport;
  }

  /**
   * Renders the stored template `templateId` for each of `records` (up to 10,000), each the `data` of
   * a template render (`POST /v1/templates/{id}/batch`). The batch runs in the background: poll
   * {@link Batches.get} until its `state` is not `running`.
   */
  async render(
    templateId: string,
    records: readonly Record<string, unknown>[],
    options: BatchOptions = {},
  ): Promise<QueuedBatch> {
    if (!TEMPLATE_ID.test(templateId)) throw new RangeError("Invalid template ID");
    if (records.length < 1 || records.length > MAXIMUM_RECORDS) {
      throw new RangeError(`A batch holds 1 to ${MAXIMUM_RECORDS} records, got ${records.length}`);
    }
    const { output, idempotencyKey, webhook, ...request } = options;
    if (output !== undefined && output !== "files" && output !== "merged") {
      throw new RangeError('output is "files" or "merged"');
    }
    // One key for the call, kept across its retries: a retry gets the same batch. It is also sent as
    // a header, which marks the request as safe to retry.
    const key = idempotencyKey ?? newRequestId();
    const body: Record<string, unknown> = { records, idempotencyKey: key };
    if (output !== undefined) body.output = output;
    if (webhook === true) body.webhook = true;
    const headers = { "idempotency-key": key, ...request.headers };
    const answer = await this.#transport.send(
      { method: "POST", path: `/v1/templates/${templateId}/batch`, accept: JSON_TYPE, body },
      { ...request, headers },
    );
    return readQueued(parseJson(answer.body, answer.requestId), answer.requestId);
  }

  /** A batch of the key's project (`GET /v1/batches/{id}`); another project's is `not_found`. */
  async get(id: string, options?: RequestOptions): Promise<Batch> {
    if (!BATCH_ID.test(id)) throw new RangeError("Invalid batch ID");
    const answer = await this.#transport.send(
      { method: "GET", path: `/v1/batches/${id}`, accept: JSON_TYPE },
      options,
    );
    return readBatch(parseJson(answer.body, answer.requestId), answer.requestId);
  }
}
