/**
 * Render tickets: your backend asks for one with its secret key and hands it to a browser, which
 * then renders exactly what the ticket names, straight from Pressjet.
 *
 * @module
 */

/** The operations a ticket may carry. */
export type TicketOperation = "generate" | "html" | "preview" | "check" | "template-render" | "job-pdf";

/** What a ticket allows (`POST /v1/tickets`). */
export interface TicketRequest {
  operation: TicketOperation;
  /** The template a `template-render` ticket opens; no other operation names one. */
  template?: string;
  /**
   * The exact request the browser will send, such as `{ version: 1, data }`. The ticket then
   * accepts that body only, and the answer carries it as the text to send.
   */
  body?: unknown;
  /** The browser origin, such as `https://app.example.com`. Browsers need it for CORS. */
  origin?: string;
  /** Seconds until the ticket expires: 1 to 3600, default 300. */
  expiresIn?: number;
  /**
   * Spent by its first successful answer. The server needs the durable jobs database, or
   * `PRESSJET_TICKET_SINGLE_USE=memory` on a single replica.
   */
  singleUse?: boolean;
  /**
   * The ticket carries its `body` (at most 4096 bytes) and opens as a plain URL, `url`, for an
   * `<iframe>`, a link or a download. Not with `origin`.
   */
  link?: boolean;
  /** The durable job a `job-pdf` ticket opens; its `url` is the job's PDF. */
  job?: string;
  /** The file name a link or job PDF suggests. */
  filename?: string;
}

/** A ticket and how to use it. Pass the whole object to the browser. */
export interface RenderTicket {
  /** The bearer credential, `pj_tk_…`. */
  ticket: string;
  /** Expiry, in Unix seconds. */
  expiresAt: number;
  /** `GET` for a `job-pdf` ticket. */
  method: "POST" | "GET";
  /** The route the ticket opens, such as `/v1/templates/invoice/render`. */
  path: string;
  /** The exact JSON text to send, when the ticket pinned a body (not for links). */
  body?: string;
  /** For a link or `job-pdf` ticket: the URL path to open, ticket included. */
  url?: string;
  /** Whether its first successful answer spends it. */
  singleUse?: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Reads a `POST /v1/tickets` answer. */
export function readTicket(value: unknown, requestId: string): RenderTicket {
  const wrong = (what: string): TypeError =>
    new TypeError(`Unexpected answer from Pressjet: ${what} (request ${requestId})`);
  if (!isRecord(value)) throw wrong("the ticket is not an object");
  const { ticket, expiresAt, method, path, body, url, singleUse } = value;
  if (typeof ticket !== "string" || !ticket.startsWith("pj_tk_")) throw wrong('"ticket" is not a ticket');
  if (typeof expiresAt !== "number") throw wrong('"expiresAt" is not a number');
  if (method !== "POST" && method !== "GET") throw wrong('"method" is not POST or GET');
  if (typeof path !== "string" || !path.startsWith("/v1/")) throw wrong('"path" is not a route');
  if (body !== undefined && typeof body !== "string") throw wrong('"body" is not text');
  if (url !== undefined && (typeof url !== "string" || !url.startsWith("/v1/")))
    throw wrong('"url" is not a route');
  const answer: RenderTicket = { ticket, expiresAt, method, path };
  if (body !== undefined) answer.body = body;
  if (url !== undefined) answer.url = url;
  if (singleUse === true) answer.singleUse = true;
  return answer;
}

/** The request body of a ticket request, without the fields left unset. */
export function ticketBody(request: TicketRequest): Record<string, unknown> {
  const operations: readonly string[] = [
    "generate",
    "html",
    "preview",
    "check",
    "template-render",
    "job-pdf",
  ];
  if (!operations.includes(request.operation)) {
    throw new RangeError(`A ticket carries one of ${operations.join(", ")}`);
  }
  if (
    request.expiresIn !== undefined &&
    !(Number.isInteger(request.expiresIn) && request.expiresIn >= 1 && request.expiresIn <= 3600)
  ) {
    throw new RangeError("expiresIn is 1 to 3600 seconds");
  }
  return Object.fromEntries(
    Object.entries({ version: 1, ...request }).filter(([, value]) => value !== undefined),
  );
}
