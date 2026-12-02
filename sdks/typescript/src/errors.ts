/**
 * Errors thrown by the client.
 *
 * @module
 */

/** Every stable `code` a Pressjet problem answer can carry (`spec/openapi.yaml`). */
export const ErrorCode = {
  /** The API key is missing or wrong. */
  Unauthorized: "unauthorized",
  /** The key may not perform this operation. */
  Forbidden: "forbidden",
  /** A publishable key was used from an origin it does not list. */
  OriginNotAllowed: "origin_not_allowed",
  /** No such route. */
  NotFound: "not_found",
  /** The route does not accept this method. */
  MethodNotAllowed: "method_not_allowed",
  /** The body is not JSON. */
  UnsupportedMediaType: "unsupported_media_type",
  /** The body is larger than the server accepts. */
  PayloadTooLarge: "payload_too_large",
  /** The request took too long to arrive. */
  RequestTimeout: "request_timeout",
  /** Too many requests; retried automatically. */
  RateLimited: "rate_limited",
  /** Every worker is busy; retried automatically. */
  ServerBusy: "server_busy",
  /** The server is stopping. */
  ShuttingDown: "shutting_down",
  /** The server has no HTML compiler. */
  HtmlNotConfigured: "html_not_configured",
  /** The server has no signing certificate. */
  SigningNotConfigured: "signing_not_configured",
  /** The PDF is already signed, and stamping it would break the signature. */
  PdfAlreadySigned: "pdf_already_signed",
  /** The PDF has form fields, which stamping would not keep intact. */
  PdfHasFormFields: "pdf_has_form_fields",
  /** The request body is wrong; `detail` says where. */
  InvalidRequest: "invalid_request",
  /** The document is wrong; `detail` names a JSON Pointer. */
  InvalidDocument: "invalid_document",
  /** The document exceeds a server limit. */
  LimitExceeded: "limit_exceeded",
  /** Rendering took longer than the server allows. */
  RenderTimeout: "render_timeout",
  /** Rendering failed. */
  RenderFailed: "render_failed",
  /** An unexpected server failure. */
  InternalError: "internal_error",
} as const;

/** A stable code from a Pressjet problem answer. */
export type ErrorCode = (typeof ErrorCode)[keyof typeof ErrorCode];

/** The code of an answer that was not a problem document, such as `http_502` from a proxy. */
export type HttpErrorCode = `http_${number}`;

/**
 * The code on a {@link PressjetError}: a known code, `http_<status>`, or a code added by a newer
 * server.
 */
export type PressjetErrorCode = ErrorCode | HttpErrorCode | (string & {});

/** What a {@link PressjetError} is made of. */
export interface PressjetErrorFields {
  /** The HTTP status. */
  status: number;
  /** The stable code. */
  code: PressjetErrorCode;
  /** A short summary. */
  title: string;
  /** What is wrong and where, when the server says. */
  detail?: string | undefined;
  /** The request id, for the server logs. */
  requestId: string;
  /** Seconds the server asked to wait, from `Retry-After`. */
  retryAfter?: number | undefined;
}

/** A refusal from the server: every non-2xx answer. */
export class PressjetError extends Error {
  /** The HTTP status. */
  readonly status: number;
  /** The stable code; `http_<status>` when the answer was not a problem document. */
  readonly code: PressjetErrorCode;
  /** A short summary. */
  readonly title: string;
  /** What is wrong and where (a JSON Pointer for invalid documents), when the server says. */
  readonly detail: string | undefined;
  /** The request id, for the server logs. */
  readonly requestId: string;
  /** Seconds the server asked to wait, from `Retry-After`. */
  readonly retryAfter: number | undefined;

  /** Creates the error; the message reads `"<title>: <detail> (<code>, request <requestId>)"`. */
  constructor(fields: PressjetErrorFields) {
    const summary = fields.detail ? `${fields.title}: ${fields.detail}` : fields.title;
    super(`${summary} (${fields.code}, request ${fields.requestId})`);
    this.name = "PressjetError";
    this.status = fields.status;
    this.code = fields.code;
    this.title = fields.title;
    this.detail = fields.detail;
    this.requestId = fields.requestId;
    this.retryAfter = fields.retryAfter;
  }
}

/** The server could not be reached, or the connection failed before a full answer arrived. */
export class PressjetConnectionError extends Error {
  /** Creates the error, keeping the underlying failure as `cause`. */
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = "PressjetConnectionError";
  }
}

/** The answer was larger than `maxResponseBytes`; it was not read further. */
export class PressjetResponseTooLargeError extends PressjetConnectionError {
  /** The configured limit in bytes. */
  readonly maxResponseBytes: number;

  /** Creates the error for the given limit. */
  constructor(maxResponseBytes: number) {
    super(`The answer is larger than maxResponseBytes (${maxResponseBytes} bytes)`);
    this.name = "PressjetResponseTooLargeError";
    this.maxResponseBytes = maxResponseBytes;
  }
}

/** The request, including retries, took longer than the timeout. */
export class PressjetTimeoutError extends Error {
  /** The timeout that elapsed, in milliseconds. */
  readonly timeoutMs: number;

  /** Creates the error, keeping the underlying failure as `cause`. */
  constructor(timeoutMs: number, options?: { cause?: unknown }) {
    super(`The request did not finish within ${timeoutMs} ms`, options);
    this.name = "PressjetTimeoutError";
    this.timeoutMs = timeoutMs;
  }
}
