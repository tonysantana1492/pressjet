/**
 * One HTTP exchange with retries, an overall timeout and a response size limit.
 *
 * @module
 */

import {
  PressjetConnectionError,
  PressjetError,
  PressjetResponseTooLargeError,
  PressjetTimeoutError,
} from "./errors.js";
import { newRequestId } from "./runtime.js";

/** The `fetch` signature the client needs; inject one to use a custom HTTP stack. */
export type FetchLike = (input: string, init: RequestInit) => Promise<Response>;

/** Per-call options accepted by every client method. */
export interface RequestOptions {
  /** Overrides the client timeout for this call, in milliseconds, retries included. */
  timeoutMs?: number | undefined;
  /** Extra headers for this call. */
  headers?: Record<string, string> | undefined;
  /** Cancels the call; the signal's reason is thrown. */
  signal?: AbortSignal | undefined;
}

/** The resolved client configuration the transport uses. */
export interface TransportConfig {
  baseUrl: string;
  apiKey: string | undefined;
  timeoutMs: number;
  maxRetries: number;
  maxResponseBytes: number;
  headers: Record<string, string>;
  fetch: FetchLike;
  userAgent: string | undefined;
}

/** What to send. */
export interface HttpRequest {
  method: "GET" | "POST" | "DELETE";
  path: string;
  accept: string;
  body?: unknown;
  /** JSON text sent exactly as given, such as the body a render ticket pinned. */
  raw?: string;
  form?: FormData;
  /** Answer a redirect (301, 302, 303, 307, 308) with a `Location` instead of failing on it. */
  redirects?: boolean;
}

const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308]);

/** A successful answer. */
export interface HttpAnswer {
  status: number;
  headers: Headers;
  body: Uint8Array;
  requestId: string;
}

const RETRYABLE_STATUSES = new Set([429, 502, 503, 504]);
const BASE_DELAY_MS = 500;
const MAX_DELAY_MS = 8000;

/** The wait before retry number `attempt` (from 0): 0.5 s × 2^attempt, ±25% jitter, capped at 8 s. */
export function backoffDelayMs(attempt: number, random: () => number = Math.random): number {
  const jitter = 0.75 + random() * 0.5;
  return Math.min(MAX_DELAY_MS, BASE_DELAY_MS * 2 ** attempt * jitter);
}

/** Reads `Retry-After` as seconds: an integer, or an HTTP date turned into the time left. */
export function parseRetryAfter(value: string | null, now: number = Date.now()): number | undefined {
  if (value === null || value.trim() === "") {
    return undefined;
  }
  const trimmed = value.trim();
  if (/^\d+$/.test(trimmed)) {
    return Number(trimmed);
  }
  const date = Date.parse(trimmed);
  return Number.isNaN(date) ? undefined : Math.max(0, Math.ceil((date - now) / 1000));
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const STANDARD_PROBLEM_MEMBERS = new Set(["type", "title", "status", "code", "detail", "requestId"]);

/** Turns a non-2xx answer into a {@link PressjetError}, whether or not it is a problem document. */
export function problemFromAnswer(
  status: number,
  statusText: string,
  headers: Headers,
  body: Uint8Array,
  sentRequestId: string,
): PressjetError {
  let parsed: unknown;
  try {
    parsed = JSON.parse(new TextDecoder().decode(body));
  } catch {
    parsed = undefined;
  }
  const retryAfter = parseRetryAfter(headers.get("retry-after"));
  const headerRequestId = headers.get("x-request-id") ?? sentRequestId;
  if (isRecord(parsed) && typeof parsed.code === "string" && typeof parsed.title === "string") {
    return new PressjetError({
      status,
      code: parsed.code,
      title: parsed.title,
      detail: typeof parsed.detail === "string" ? parsed.detail : undefined,
      requestId: typeof parsed.requestId === "string" ? parsed.requestId : headerRequestId,
      retryAfter,
      extensions: Object.fromEntries(
        Object.entries(parsed).filter(([key]) => !STANDARD_PROBLEM_MEMBERS.has(key)),
      ),
    });
  }
  return new PressjetError({
    status,
    code: `http_${status}`,
    title: statusText.trim() || `HTTP ${status}`,
    requestId: headerRequestId,
    retryAfter,
  });
}

async function readLimited(response: Response, limit: number): Promise<Uint8Array> {
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > limit) {
    await response.body?.cancel().catch(() => undefined);
    throw new PressjetResponseTooLargeError(limit);
  }
  if (!response.body) {
    return new Uint8Array();
  }
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) {
      break;
    }
    total += value.byteLength;
    if (total > limit) {
      await reader.cancel().catch(() => undefined);
      throw new PressjetResponseTooLargeError(limit);
    }
    chunks.push(value);
  }
  if (chunks.length === 1 && chunks[0]) {
    return chunks[0];
  }
  const joined = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    joined.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return joined;
}

function sleep(milliseconds: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const onAbort = (): void => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, milliseconds);
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

function buildHeaders(config: TransportConfig, request: HttpRequest, options: RequestOptions): Headers {
  try {
    const headers = new Headers({ accept: request.accept });
    if (request.body !== undefined || request.raw !== undefined)
      headers.set("content-type", "application/json");
    if (config.apiKey) headers.set("authorization", `Bearer ${config.apiKey}`);
    if (config.userAgent) headers.set("user-agent", config.userAgent);
    for (const [name, value] of Object.entries(config.headers)) headers.set(name, value);
    for (const [name, value] of Object.entries(options.headers ?? {})) headers.set(name, value);
    if (request.form !== undefined) headers.delete("content-type");
    return headers;
  } catch {
    // Implementations may include the full header value in their TypeError.
    throw new TypeError("Invalid request header");
  }
}

type Attempt =
  | { kind: "answer"; response: Response; body: Uint8Array; requestId: string }
  | { kind: "failure"; error: unknown };

/** Sends a request, retrying when that is safe, and returns the 2xx answer or throws. */
export async function send(
  config: TransportConfig,
  request: HttpRequest,
  options: RequestOptions = {},
): Promise<HttpAnswer> {
  const timeoutMs = options.timeoutMs ?? config.timeoutMs;
  if (!Number.isFinite(timeoutMs) || timeoutMs <= 0) {
    throw new RangeError(`timeoutMs must be a positive number, got ${timeoutMs}`);
  }
  const deadline = Date.now() + timeoutMs;
  const userSignal = options.signal;
  userSignal?.throwIfAborted();

  const body =
    request.form ?? request.raw ?? (request.body === undefined ? undefined : JSON.stringify(request.body));
  const url = `${config.baseUrl}${request.path}`;
  const baseHeaders = buildHeaders(config, request, options);

  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, timeoutMs);
  const forwardAbort = (): void => controller.abort(userSignal?.reason);
  userSignal?.addEventListener("abort", forwardAbort, { once: true });

  const stopped = (cause: unknown): unknown =>
    timedOut ? new PressjetTimeoutError(timeoutMs, { cause }) : (userSignal?.reason ?? cause);

  const attemptOnce = async (): Promise<Attempt> => {
    const headers = new Headers(baseHeaders);
    const requestId = headers.get("x-request-id") ?? newRequestId();
    headers.set("x-request-id", requestId);
    try {
      const init: RequestInit = {
        method: request.method,
        redirect: "manual",
        headers,
        signal: controller.signal,
      };
      if (body !== undefined) init.body = body;
      const response = await config.fetch(url, init);
      const answerBody = await readLimited(response, config.maxResponseBytes);
      return { kind: "answer", response, body: answerBody, requestId };
    } catch (error) {
      return { kind: "failure", error };
    }
  };

  try {
    for (let attempt = 0; ; attempt += 1) {
      const outcome = await attemptOnce();
      let failure: unknown;
      let retryAfterSeconds: number | undefined;
      if (outcome.kind === "failure") {
        if (controller.signal.aborted) throw stopped(outcome.error);
        if (outcome.error instanceof PressjetResponseTooLargeError) throw outcome.error;
        failure = new PressjetConnectionError(`Could not reach Pressjet at ${config.baseUrl}`, {
          cause: outcome.error,
        });
      } else {
        const { response, requestId } = outcome;
        const redirected =
          request.redirects === true &&
          REDIRECT_STATUSES.has(response.status) &&
          response.headers.has("location");
        if (response.ok || redirected) {
          return { status: response.status, headers: response.headers, body: outcome.body, requestId };
        }
        const problem = problemFromAnswer(
          response.status,
          response.statusText,
          response.headers,
          outcome.body,
          requestId,
        );
        if (!RETRYABLE_STATUSES.has(response.status)) throw problem;
        failure = problem;
        retryAfterSeconds = problem.retryAfter;
      }
      if (attempt >= config.maxRetries) throw failure;
      const delay = retryAfterSeconds === undefined ? backoffDelayMs(attempt) : retryAfterSeconds * 1000;
      if (Date.now() + delay >= deadline) throw failure;
      try {
        await sleep(delay, controller.signal);
      } catch (cause) {
        throw stopped(cause);
      }
    }
  } finally {
    clearTimeout(timer);
    userSignal?.removeEventListener("abort", forwardAbort);
  }
}
