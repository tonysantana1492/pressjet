/**
 * Render tickets: your backend asks for one with its secret key and hands it to a browser, which
 * then renders exactly what the ticket names, straight from Pressjet.
 *
 * @module
 */

/** The operations a ticket may carry. */
export type TicketOperation = "generate" | "html" | "preview" | "check" | "template-render";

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
}

/** A ticket and how to use it. Pass the whole object to the browser. */
export interface RenderTicket {
  /** The bearer credential, `pj_tk_…`. */
  ticket: string;
  /** Expiry, in Unix seconds. */
  expiresAt: number;
  method: "POST";
  /** The route the ticket opens, such as `/v1/templates/invoice/render`. */
  path: string;
  /** The exact JSON text to send, when the ticket pinned a body. */
  body?: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Reads a `POST /v1/tickets` answer. */
export function readTicket(value: unknown, requestId: string): RenderTicket {
  const wrong = (what: string): TypeError =>
    new TypeError(`Unexpected answer from Pressjet: ${what} (request ${requestId})`);
  if (!isRecord(value)) throw wrong("the ticket is not an object");
  const { ticket, expiresAt, method, path, body } = value;
  if (typeof ticket !== "string" || !ticket.startsWith("pj_tk_")) throw wrong('"ticket" is not a ticket');
  if (typeof expiresAt !== "number") throw wrong('"expiresAt" is not a number');
  if (method !== "POST") throw wrong('"method" is not POST');
  if (typeof path !== "string" || !path.startsWith("/v1/")) throw wrong('"path" is not a route');
  if (body !== undefined && typeof body !== "string") throw wrong('"body" is not text');
  return body === undefined ? { ticket, expiresAt, method, path } : { ticket, expiresAt, method, path, body };
}

/** The request body of a ticket request, without the fields left unset. */
export function ticketBody(request: TicketRequest): Record<string, unknown> {
  const operations: readonly string[] = ["generate", "html", "preview", "check", "template-render"];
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
