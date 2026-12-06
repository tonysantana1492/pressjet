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
  /** The render ticket has expired; ask your backend for a new one. */
  TicketExpired: "ticket_expired",
  /** The render ticket does not allow this route, template, body or origin. */
  TicketMismatch: "ticket_mismatch",
  /** A single-use render ticket already got its answer. */
  TicketUsed: "ticket_used",
  /** The server has no render ticket keys (`PRESSJET_TICKET_KEYS`). */
  TicketsNotConfigured: "tickets_not_configured",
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
  /** The organization used its monthly operations; `detail` carries nothing, the problem has `limit`, `used` and `resetsAt`. */
  QuotaExceeded: "quota_exceeded",
  /** Every worker is busy; retried automatically. */
  ServerBusy: "server_busy",
  /** The server has no database to keep documents in. */
  StorageUnavailable: "storage_unavailable",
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
  /** Signing: `clock_behind`; `detail` says more. */
  ClockBehind: "clock_behind",
  /** Signing: `consent_required`; `detail` says more. */
  ConsentRequired: "consent_required",
  /** Signing: `decision_already_recorded`; `detail` says more. */
  DecisionAlreadyRecorded: "decision_already_recorded",
  /** Signing: `decline_has_signature_values`; `detail` says more. */
  DeclineHasSignatureValues: "decline_has_signature_values",
  /** Signing: `distinct_recipients_required`; `detail` says more. */
  DistinctRecipientsRequired: "distinct_recipients_required",
  /** Signing: `envelope_closed`; `detail` says more. */
  EnvelopeClosed: "envelope_closed",
  /** Signing: `envelope_expired`; `detail` says more. */
  EnvelopeExpired: "envelope_expired",
  /** Signing: `envelope_seal_invalid`; `detail` says more. */
  EnvelopeSealInvalid: "envelope_seal_invalid",
  /** Signing: `envelope_version_unsupported`; `detail` says more. */
  EnvelopeVersionUnsupported: "envelope_version_unsupported",
  /** Signing: `event_chain_broken`; `detail` says more. */
  EventChainBroken: "event_chain_broken",
  /** Signing: `expiry_invalid`; `detail` says more. */
  ExpiryInvalid: "expiry_invalid",
  /** Signing: `incompatible_template`; `detail` says more. */
  IncompatibleTemplate: "incompatible_template",
  /** Signing: `invitation_invalid`; `detail` says more. */
  InvitationInvalid: "invitation_invalid",
  /** Signing: `layout_invalid`; `detail` says more. */
  LayoutInvalid: "layout_invalid",
  /** Signing: `prepared_pdf_too_large`; `detail` says more. */
  PreparedPdfTooLarge: "prepared_pdf_too_large",
  /** Signing: `prior_acceptance_changed`; `detail` says more. */
  PriorAcceptanceChanged: "prior_acceptance_changed",
  /** Signing: `recipient_count_mismatch`; `detail` says more. */
  RecipientCountMismatch: "recipient_count_mismatch",
  /** Signing: `revision_hash_mismatch`; `detail` says more. */
  RevisionHashMismatch: "revision_hash_mismatch",
  /** Signing: `signature_image_invalid`; `detail` says more. */
  SignatureImageInvalid: "signature_image_invalid",
  /** Signing: `signature_image_missing`; `detail` says more. */
  SignatureImageMissing: "signature_image_missing",
  /** Signing: `signature_initials_invalid`; `detail` says more. */
  SignatureInitialsInvalid: "signature_initials_invalid",
  /** Signing: `signature_name_invalid`; `detail` says more. */
  SignatureNameInvalid: "signature_name_invalid",
  /** Signing: `signer_count_invalid`; `detail` says more. */
  SignerCountInvalid: "signer_count_invalid",
  /** Signing: `signing_failed`; `detail` says more. */
  SigningFailed: "signing_failed",
  /** Signing: `signing_field_invalid`; `detail` says more. */
  SigningFieldInvalid: "signing_field_invalid",
  /** Signing: `signing_keys_not_configured`; `detail` says more. */
  SigningKeysNotConfigured: "signing_keys_not_configured",
  /** Signing: `template_changed`; `detail` says more. */
  TemplateChanged: "template_changed",
  /** Signing: `void_reason_invalid`; `detail` says more. */
  VoidReasonInvalid: "void_reason_invalid",
  /** Signing: `waiting_for_previous_signer`; `detail` says more. */
  WaitingForPreviousSigner: "waiting_for_previous_signer",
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
  /** The problem document's members beyond the standard ones, such as `max`, `expected`, `maxBytes`, `seq` or `diagnostics`. */
  extensions?: Readonly<Record<string, unknown>> | undefined;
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
  /**
   * The problem document's members other than `type`, `title`, `status`, `code`, `detail` and
   * `requestId`, as the server sent them: `max`, `expected`, `maxBytes`, `seq`, `diagnostics`.
   * Empty when there are none.
   */
  readonly extensions: Readonly<Record<string, unknown>>;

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
    this.extensions = fields.extensions ?? {};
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
