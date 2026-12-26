# HTTP API

The PressJet HTTP API renders JSON documents, HTML and stored templates to PDF, checks layouts, works with existing PDFs, signs and validates signatures, runs durable jobs and batches, keeps saved documents and runs Signing API agreements. The [API reference](api/reference.md) lists every route.

The PressJet API runs on your own deployment. For the examples below, use the local server from the [quickstart](quickstart.md) at `http://127.0.0.1:8080`.

For the 0.2.4 image, use the [0.2.4 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.2.4/spec/openapi.yaml). The table below describes the current source tree.

## Authentication and request bodies

Pass `Authorization: Bearer <key>` with requests to protected routes. Use `Content-Type: application/json` for JSON bodies. Rendering and PDF operation requests include `"version":1`. Use the route schema for signing envelopes, templates and other request types. The [OpenAPI contract](../spec/openapi.yaml) describes request fields, operations, response types, and authentication. See [API keys](self-hosting.md#api-keys) for permissions and rotation.

## Examples by operation

- [Render HTML or a native document, and get a PNG preview](api/render.md).
- [Check layout before rendering](api/check.md).
- [Merge, overlay, rasterize, or sign an existing PDF](api/operations.md).
- [Validate PDF signatures and encrypt unsigned PDFs](pdf-signatures.md).
- Integrate [PressJet Sign](signing-api.md), [PressJet Cloud](cloud.md) or the [Signing API](signing-library.md), which keeps agreements in your own database.

## Choose an endpoint

| Method and path | Use it to |
| --- | --- |
| `GET /health` | Check that the server is responding |
| `GET /v1/info` | Inspect available operations, fonts, and limits |
| `POST /v1/html` | Print populated [HTML and CSS](html.md) |
| `POST /v1/generate` | Render a [native document tree](document-format.md) |
| `POST /v1/check` | Inspect [layout diagnostics](layout-report.md) |
| `POST /v1/templates/{id}/render` | Render a [stored template](guides/template-registry.md) with data, optionally keeping the PDF |
| `POST /v1/templates/{id}/jobs` | Render a stored template in the background ([durable jobs](durable-jobs.md)) |
| `POST /v1/templates/{id}/batch`, `GET /v1/batches/{id}` | Render a stored template for up to 10,000 records ([batches](durable-jobs.md#batches)) |
| `POST /v1/jobs`, `GET /v1/jobs/{id}`, `GET /v1/jobs/{id}/pdf` | Render a document or HTML in the background ([durable jobs](durable-jobs.md)) |
| `POST /v1/tickets` | Issue a [render ticket](guides/render-tickets.md) a browser can use without an API key |
| `POST /v1/preview` | Preview document pages as PNG |
| `POST /v1/draw` | Render text that flows across pages |
| `POST /v1/merge` | Combine PDFs |
| `POST /v1/overlay` | Paint stamps, signature images or watermarks over PDF pages |
| `POST /v1/edit-text` | [Change text](edit-text.md) an unsigned PDF already shows |
| `POST /v1/read-text` | Read a PDF's text blocks with their place and font |
| `POST /v1/rasterize` | Render existing PDF pages as images |
| `POST /v1/sign` | Sign a PDF with a deployment certificate |
| `POST /v1/validate-signatures` | Validate supported PDF signatures with explicit trust anchors |
| `POST /v1/encrypt` | Encrypt an unsigned PDF with AES-256 |
| `POST /v1/signing/*` | Run an agreement with the [Signing API](signing-library.md), stored in your own database. Routes in [OpenAPI](../spec/openapi.yaml). |
| `POST /mcp` | Discover and invoke the authenticated tool routes. [Agent guide](agents/README.md) |
| `POST /v1/verify` | Verify a [PressJet page code](verification.md) |
| `GET /v1/documents`, `GET`/`DELETE /v1/documents/{id}`, `GET /v1/documents/{id}/pdf` | List, read, delete and download [saved documents](#saved-documents) |

PressJet Sign has its own [route reference](signing-api.md), and PressJet Cloud has the [Cloud API reference](cloud.md).
Stored templates, jobs and batches need their [server options](guides/server-configuration.md). The [admin API](guides/tenancy.md#the-admin-api) manages organizations, keys and template revisions in multi-tenancy mode.

## Handle responses

PDF endpoints such as `/v1/generate` and `/v1/html` return `application/pdf`. Save or stream those bytes directly. Check the HTTP status before treating the body as a file. Failed requests return a problem document with a stable `code`. Log its request ID and use the [error reference](errors.md) to decide whether to change the input or retry.

## Saved documents

Add `"store": true` to a `/v1/generate`, `/v1/html` or `/v1/templates/{id}/render` request to keep the PDF on the server instead of receiving it. The answer is `201 Created` with a `Location` header and the document:

```json
{
  "id": "doc_3f9a1c0e8b7d4a2f9c6e5b1d0a8f7e6c",
  "bytes": 48213,
  "sha256": "9f2c…",
  "pages": 2,
  "url": "/v1/documents/doc_3f9a1c0e8b7d4a2f9c6e5b1d0a8f7e6c/pdf",
  "createdAt": "2026-12-05T10:00:00Z",
  "expiresAt": "2026-12-12T10:00:00Z",
  "metadata": { "customer": "acme" }
}
```

- `metadata` is optional and only accepted with `"store": true`: an object of at most 16 keys of 1 to 64 characters, each with a string of at most 256 characters. It is kept and answered as given; PressJet does not read it.
- `GET /v1/documents/{id}` answers the document, `GET /v1/documents/{id}/pdf` the PDF (the bytes `sha256` names), and `DELETE /v1/documents/{id}` removes the PDF from the store and then the document (`204`).
- `GET /v1/documents?after=<id>&limit=<1-100>` lists the project's documents ordered by id, 20 by default. Pass the answer's `next` as `after` for the next page; `next` is `null` on the last one.
- Documents belong to the API key's project. Another project's document answers `404 not_found`, exactly as an id that does not exist.
- Saving needs a secret key (`403 forbidden` for a publishable key, `403 ticket_mismatch` for a render ticket) and the [durable jobs](durable-jobs.md) database, `PRESSJET_JOBS_DATABASE_URL`. Without it the server answers `409 storage_unavailable`; requests without `store` render as before.
- PDFs are kept in the [artifact store](durable-jobs.md#where-pdfs-are-kept) under `<project>/<yyyy>/<mm>/<document id>.pdf` and expire with `PRESSJET_ARTIFACT_RETENTION_DAYS` (7 days by default; `0` keeps them until they are deleted). An expired document answers `404` and is removed by the next cleanup.
- With `PRESSJET_ARTIFACT_REDIRECT=true`, `GET /v1/documents/{id}/pdf` answers `302` to a presigned URL valid for one hour, as job PDFs do.
- Send an `Idempotency-Key` header (1 to 128 letters, digits, `.`, `_` or `-`) to make a saving request safe to retry. A repeated request with the same key, path and body answers `200` with the document the first one made, without rendering again. The same key with another request, or for a document that has expired, is `409 idempotency_conflict`. Keys belong to the API key's project. The SDKs send a new key for every call and keep it across their retries.
- `metadata` keys and values cannot contain U+0000.
