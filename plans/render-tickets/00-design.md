# Render tickets: let a browser render what the backend approved

Status: requested by Tony 2026-12-05 ("genera esto justamente así") · Branch `feat/render-tickets`
· PR target `main`.

## 1. Goal

A web frontend should get PDFs straight from PressJet without the backend carrying the bytes and
without a credential that works for anything once copied from the page. It is the pattern
DocuSign's embedded signing uses, and PressJet already uses for signing (`panel-links`, invitation
tokens): the backend, which holds the secret key and knows the user, asks for a short-lived,
narrowly scoped credential and hands only that to the browser.

Today a browser has two options, both weaker:

- **Through the backend.** Safe, but every PDF passes through it.
- **A publishable key (`pj_pk_`).** Direct, but it is a standing credential: anyone who copies it
  from the page may render anything its operations allow, from an allowed origin, until it is
  disabled.

## 2. The ticket

A ticket is a bearer credential `pj_tk_<payload>.<mac>`:

- `payload`: base64url of compact JSON, readable by anyone (it holds no secret and no data):

  ```json
  {"v":1,"kid":"3f9a01c2","key":"<base64url SHA-256 of the issuing key>","op":"template-render",
   "template":"invoice","sha256":"<hex of the exact request body>","origin":"https://app.example.com",
   "exp":1796457600}
  ```

- `mac`: base64url HMAC-SHA256 of `"pressjet-ticket-v1\0" + payload` with the ticket key `kid`
  names.

It is stateless: any replica that has the ticket keys checks it, nothing is stored, and the
server needs no database.

**Scope, all checked on every use:**

| Field | Rule |
| --- | --- |
| `key` | The issuing key must still be in the key ring: disabling or rotating it revokes its tickets. |
| `op` | One of `generate`, `html`, `preview`, `check`, `template-render`, and the issuer must allow it. Tickets never sign, merge, redact or reach `/v1/signing/*`. |
| `template` | For `template-render`, the one template the ticket opens. |
| `sha256` | Optional. When present, the request body must be exactly the bytes the backend approved (a multipart body is refused). |
| `origin` | Optional. When present, the request's `Origin` must equal it, and only then the answer carries CORS headers. A browser needs it; a native app does not send `Origin`. |
| `exp` | Unix seconds; at most one hour after issue (default five minutes). |

**What the request runs as.** The issuing key's id (rate limit, admission share, in-flight byte
share and logs count against it) and its cache scope. Verification codes are signed for the
issuer's scope only when the body is pinned, because only then did the backend approve the content;
otherwise they are unsigned, as for a publishable key.

**Not single-use.** A ticket works until it expires, from any replica. A copied ticket gives
nothing beyond its own scope, and pinning the body removes the rest. Single-use would need shared
state; it can come later with the durable-jobs database.

## 3. API

`POST /v1/tickets`, with a secret key (publishable keys get `403 forbidden`):

```json
{
  "version": 1,
  "operation": "template-render",
  "template": "invoice",
  "body": {"version": 1, "data": {"number": "604"}},
  "origin": "https://app.example.com",
  "expiresIn": 300
}
```

`201`:

```json
{
  "ticket": "pj_tk_…",
  "expiresAt": 1796457600,
  "method": "POST",
  "path": "/v1/templates/invoice/render",
  "body": "{\"data\":{\"number\":\"604\"},\"version\":1}"
}
```

`body` in the answer is present only when the request pinned one: it is the exact text the browser
must send. The browser then calls `path` with `Authorization: Bearer <ticket>`.

Errors (`application/problem+json`): `400 invalid_request` for a malformed request, an operation a
ticket cannot carry, a template on another operation or none on `template-render`, an origin that
is not one, `expiresIn` outside 1 to 3600; `403 forbidden` when the issuer may not run the
operation or is publishable; `404 not_found` for an unknown template; `501
tickets_not_configured` without ticket keys. On use: `401 unauthorized` for a ticket whose MAC,
key id or issuer does not check out; `401 ticket_expired`; `403 origin_not_allowed`; `403
ticket_mismatch` for another operation, template or body than the ticket names.

## 4. Configuration

`PRESSJET_TICKET_KEYS`: one or more base64 secrets of 32 bytes, comma-separated. The first signs new
tickets; every one verifies them, so a key is rotated by putting the new one first and removing the
old one after an hour. `pressjet keys ticket` prints a new secret. Every replica needs the same
list. With `PRESSJET_AUTH=disabled` the setting stops the start: without keys there is nothing to
narrow. The ticket keys stay in the server process; workers never receive them.

## 5. Work

1. Server: `tickets.rs` (format, MAC, parsing, scope checks, unit tests); `POST /v1/tickets`; ticket
   authentication in `authenticate`; body, template and origin checks in `render`; access log field;
   `pressjet keys ticket`; integration tests in `tests/service.rs`.
2. SDKs: `tickets.create` (TypeScript, Python), `CreateTicket` (Go), `createTicket` (PHP), and the
   three new error codes.
3. Spec and docs: `spec/openapi.yaml`, `docs/errors.md`, a guide `docs/guides/render-tickets.md`
   with the browser snippet, `docs/guides/server-configuration.md`, `docs/self-hosting.md`,
   CHANGELOG.
4. Helm chart (after #138): a `tickets.keys` secret value.

## 6. Single use and links (2026-12-05)

Tony chose: single use remembered in the durable jobs database when configured, or in memory with
`PRESSJET_TICKET_SINGLE_USE=memory` for one replica, otherwise refused with 501; and both kinds
of link.

- `singleUse`: the claims carry a random `jti`. It is recorded in `pressjet_ticket_uses`
  (`INSERT … ON CONFLICT DO NOTHING`, cleaned with the jobs) or in a process map right before the
  render. It is given back when the request fails before its answer. A spent ticket gets
  `409 ticket_used`.
- `link`: the claims carry the pinned body (4 KiB at most, so the URL stays under 8 KiB proxy
  limits). `GET /v1/tickets/{ticket}` runs it as the browser would have, inline, with
  `no-store` and `no-referrer`. A link takes no `origin`.
- `job-pdf`: the claims name a job of the issuing project. `GET /v1/jobs/{id}/pdf` accepts the
  ticket in `?ticket=` or as the bearer, and no other job route accepts it.
