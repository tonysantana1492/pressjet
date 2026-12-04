# HTTP API

The PressJet API runs on your own deployment. For the examples below, use the local server from the [quickstart](quickstart.md) at `http://127.0.0.1:8080`.

For the published Beta 7 image, use the [Beta 7 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/spec/openapi.yaml). The table below describes the current source tree and marks candidate-only routes.

## Authentication and request bodies

Pass `Authorization: Bearer <key>` with requests to protected routes. Use `Content-Type: application/json` for JSON bodies. Rendering and PDF operation requests include `"version":1`. Use the route schema for signing envelopes, templates and other request types. The [OpenAPI contract](../spec/openapi.yaml) describes request fields, operations, response types, and authentication. See [API keys](self-hosting.md#api-keys) for permissions and rotation.

## Examples by operation

- [Render HTML or a native document, and get a PNG preview](api/render.md).
- [Check layout before rendering](api/check.md).
- [Merge, overlay, rasterize, or sign an existing PDF](api/operations.md).
- [Validate PDF signatures and encrypt unsigned PDFs](pdf-signatures.md).
- [Integrate the signing pilot](signing-api.md) or [persist your own signing state](signing-library.md).

## Choose an endpoint

| Method and path | Use it to |
| --- | --- |
| `GET /health` | Check that the server is responding |
| `GET /v1/info` | Inspect available operations, fonts, and limits |
| `POST /v1/html` | Print populated [HTML and CSS](html.md) |
| `POST /v1/generate` | Render a [native document tree](document-format.md) |
| `POST /v1/check` | Inspect [layout diagnostics](layout-report.md) |
| `POST /v1/preview` | Preview document pages as PNG |
| `POST /v1/draw` | Render text that flows across pages |
| `POST /v1/merge` | Combine PDFs |
| `POST /v1/overlay` | Paint stamps, signature images or watermarks over PDF pages (Beta 9 RC) |
| `POST /v1/rasterize` | Render existing PDF pages as images |
| `POST /v1/sign` | Sign a PDF with a deployment certificate |
| `POST /v1/validate-signatures` | Validate supported PDF signatures with explicit trust anchors (development) |
| `POST /v1/encrypt` | Encrypt an unsigned PDF with AES-256 (development) |
| `POST /v1/signing/*` | Prepare and advance a storage-neutral agreement (development). See the exact routes in [OpenAPI](../spec/openapi.yaml). |
| `POST /mcp` | Discover and invoke the authenticated tool routes. [Agent guide](agents/README.md) |
| `POST /v1/verify` | Verify a [PressJet page code](verification.md) |

The separate PostgreSQL signing pilot has its own [route reference](signing-api.md).
See [stored templates](self-hosting.md#render-a-stored-template) and [durable jobs](durable-jobs.md) for deployment-specific routes.

## Handle responses

PDF endpoints such as `/v1/generate` and `/v1/html` return `application/pdf`. Save or stream those bytes directly. Check the HTTP status before treating the body as a file. Failed requests return a problem document with a stable `code`. Log its request ID and use the [error reference](errors.md) to decide whether to change the input or retry.
