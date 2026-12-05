import { ErrorCode, Pressjet, PressjetError, type RenderTicket } from "pressjet";
import { afterEach, describe, expect, it } from "vitest";
import { type FakeServer, ok, problem, startFakeServer } from "./fake-server.js";

let server: FakeServer | undefined;

afterEach(async () => {
  await server?.close();
  server = undefined;
});

const PINNED = '{"version":1,"data":{"number":"604"}}';
const TICKET: RenderTicket = {
  ticket: "pj_tk_payload.mac",
  expiresAt: 1_800_000_000,
  method: "POST",
  path: "/v1/templates/invoice/render",
  body: PINNED,
};

describe("render tickets", () => {
  it("the backend asks for a ticket with its secret key", async () => {
    server = await startFakeServer(ok(TICKET));
    const backend = new Pressjet({ apiKey: "pj_sk_backend", baseUrl: server.url });
    const ticket = await backend.createTicket({
      operation: "template-render",
      template: "invoice",
      body: { version: 1, data: { number: "604" } },
      origin: "https://app.example.com",
      expiresIn: 120,
      singleUse: true,
    });
    expect(ticket).toEqual(TICKET);
    const [request] = server.requests;
    expect(request?.url).toBe("/v1/tickets");
    expect(request?.headers.authorization).toBe("Bearer pj_sk_backend");
    expect(JSON.parse(request?.body ?? "")).toEqual({
      version: 1,
      operation: "template-render",
      template: "invoice",
      body: { version: 1, data: { number: "604" } },
      origin: "https://app.example.com",
      expiresIn: 120,
      singleUse: true,
    });
  });

  it("refuses what no ticket carries before sending", async () => {
    server = await startFakeServer(ok(TICKET));
    const backend = new Pressjet({ apiKey: "pj_sk_backend", baseUrl: server.url });
    await expect(backend.createTicket({ operation: "sign" as never })).rejects.toThrow(RangeError);
    await expect(backend.createTicket({ operation: "generate", expiresIn: 3601 })).rejects.toThrow(
      RangeError,
    );
    expect(server.requests).toHaveLength(0);
  });

  it("the browser sends the pinned body verbatim with the ticket", async () => {
    server = await startFakeServer(ok("%PDF-1.7 fake"));
    const browser = new Pressjet({ baseUrl: server.url });
    const pdf = await browser.renderWithTicket(TICKET);
    expect(new TextDecoder().decode(pdf)).toBe("%PDF-1.7 fake");
    const [request] = server.requests;
    expect(request?.url).toBe(TICKET.path);
    expect(request?.body).toBe(PINNED);
    expect(request?.headers.authorization).toBe(`Bearer ${TICKET.ticket}`);
    expect(request?.headers["content-type"]).toBe("application/json");
  });

  it("an open ticket takes the body from the caller, a pinned one refuses another", async () => {
    server = await startFakeServer(ok("%PDF-1.7 fake"));
    const browser = new Pressjet({ baseUrl: server.url });
    const { body: _pinned, ...open } = { ...TICKET, path: "/v1/generate" };
    await browser.renderWithTicket(open, { body: { version: 1, layout: { type: "document" } } });
    expect(JSON.parse(server.requests[0]?.body ?? "")).toEqual({ version: 1, layout: { type: "document" } });
    await expect(browser.renderWithTicket(TICKET, { body: {} })).rejects.toThrow(TypeError);
    await expect(browser.renderWithTicket(open)).rejects.toThrow(TypeError);
  });

  it("a job ticket opens the stored PDF with GET and links resolve to full URLs", async () => {
    server = await startFakeServer(ok("%PDF-1.7 fake"));
    const browser = new Pressjet({ baseUrl: server.url });
    const job: RenderTicket = {
      ticket: "pj_tk_job.mac",
      expiresAt: 1,
      method: "GET",
      path: "/v1/jobs/abc/pdf",
      url: "/v1/jobs/abc/pdf?ticket=pj_tk_job.mac",
      singleUse: true,
    };
    await browser.renderWithTicket(job);
    const [request] = server.requests;
    expect(request?.method).toBe("GET");
    expect(request?.url).toBe("/v1/jobs/abc/pdf");
    expect(request?.body).toBe("");
    expect(request?.headers.authorization).toBe("Bearer pj_tk_job.mac");
    expect(browser.ticketUrl(job)).toBe(`${server.url}/v1/jobs/abc/pdf?ticket=pj_tk_job.mac`);
    expect(() => browser.ticketUrl(TICKET)).toThrow(TypeError);
    await expect(browser.renderWithTicket(job, { body: {} })).rejects.toThrow(TypeError);
  });

  it("an expired ticket is a typed error", async () => {
    server = await startFakeServer(problem(401, "ticket_expired"));
    const browser = new Pressjet({ baseUrl: server.url });
    const error = await browser.renderWithTicket(TICKET).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(PressjetError);
    expect((error as PressjetError).code).toBe(ErrorCode.TicketExpired);
  });
});
