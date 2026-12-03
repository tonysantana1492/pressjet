# Errors

Every refusal is an [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) problem document with the
content type `application/problem+json`:

```json
{
  "type": "https://github.com/tonysantana1492/pressjet/blob/main/docs/errors.md#invalid-document",
  "title": "The document cannot be rendered",
  "status": 422,
  "code": "invalid_document",
  "detail": "Invalid visual layout: unknown font family at /children/0/children/2/properties/style/fontFamily",
  "requestId": "4f1c0e2a9b7d3c5e8f6a1b2c"
}
```

Switch on `code`; it never changes meaning. `title` is for people, `detail` (present for
`invalid_request`, `invalid_document` and `limit_exceeded`) says what is wrong and, for documents,
where, as a [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901) into the `layout`. Details describe
structure only; they repeat no document content beyond key names the caller wrote, shortened.

The SDKs raise these as typed errors with the same fields, and retry the ones marked *retried*.

| Code | Status | Meaning | What to do |
| --- | --- | --- | --- |
| <a id="unauthorized"></a>`unauthorized` | 401 | No `Authorization: Bearer` key, or one the server does not know. | Check the key and that it is not disabled. |
| <a id="forbidden"></a>`forbidden` | 403 | The key may not call this operation. | Add the operation to the key's `operations`. |
| <a id="origin-not-allowed"></a>`origin_not_allowed` | 403 | A publishable key was used without an allowed `Origin`. | Add the origin to the key's `allowedOrigins`, or call from your server with a secret key. |
| <a id="not-found"></a>`not_found` | 404 | No such endpoint. | See [spec/openapi.yaml](../spec/openapi.yaml). |
| <a id="method-not-allowed"></a>`method_not_allowed` | 405 | Operations take `POST`. | |
| <a id="unsupported-media-type"></a>`unsupported_media_type` | 415 | The body is not `application/json`. | Set `Content-Type: application/json`. |
| <a id="payload-too-large"></a>`payload_too_large` | 413 | The body exceeds `PRESSJET_MAX_REQUEST_BYTES`. | Shrink images, or raise the limit on your server. |
| <a id="request-timeout"></a>`request_timeout` | 408 | The body took longer than the deadline to arrive. | |
| <a id="rate-limited"></a>`rate_limited` | 429 | The key spent its rate limit (`RateLimit-*` headers show the budget), or already has its share of requests in progress (`detail` says so). `Retry-After` says when to try again. | Retried. Slow down, or raise the key's `rateLimit` or `maxConcurrent`. |
| <a id="server-busy"></a>`server_busy` | 503 | Every worker is busy and the queue is full. `Retry-After: 1`. | Retried. Add workers or instances. |
| <a id="shutting-down"></a>`shutting_down` | 503 | The server is stopping. | Retried. |
| <a id="html-not-configured"></a>`html_not_configured` | 501 | The HTML service is disabled. | Enable the HTML Compose overlay. |
| <a id="signing-not-configured"></a>`signing_not_configured` | 501 | The server has no signing certificate. | Configure `PRESSJET_SIGNING_P12_BASE64`. |
| <a id="invalid-request"></a>`invalid_request` | 400 | The body is not JSON, lacks `"version": 1`, or has an unknown field. | Read `detail`. |
| <a id="invalid-document"></a>`invalid_document` | 422 | The document, flow, PDF or options cannot be rendered: an unknown style, a misplaced node, a corrupt image or PDF. | Read `detail`; validate against [the schema](../spec/document.schema.json). |
| <a id="limit-exceeded"></a>`limit_exceeded` | 422 | The request is valid but exceeds a server limit: pages, nodes, pixels or output size, or an MCP artifact (or group) over 16 MiB or 32 files. | Split the document or raise the limit on your server. |
| <a id="render-timeout"></a>`render_timeout` | 504 | Rendering (with its wait in the queue) passed `PRESSJET_TIMEOUT_MS`. The worker was replaced. | Retried. Simplify the document or raise the deadline. |
| <a id="render-failed"></a>`render_failed` | 502 | The worker stopped, usually by hitting its memory cap. | Retried. Raise `PRESSJET_WORKER_HEAP_MB` or shrink images. |
| <a id="internal-error"></a>`internal_error` | 500 | A bug. | Report it with the `requestId`. |

HTML that nests elements more than 512 levels deep (`<html>` counts as the first) is refused as
`invalid_document` (422), and its `detail` names the diagnostic `html_too_deep`. So is HTML that
makes the parser create far more elements than its size explains (`html_too_many_elements`; see
[HTML](html.md)). `/v1/check` returns either as a diagnostic of that code. Flatten the markup, or
close formatting elements such as `<b>` before starting new blocks. HTML with more elements and
comments, styles or layout nodes than a document within the server's node limit can hold
(`html_too_large`; see [HTML](html.md)) is refused as `limit_exceeded` (422), with `detail` naming
the diagnostic, and `/v1/check` reports it as that diagnostic. Split the document into several
renders, set fewer properties on each element, or raise `PRESSJET_MAX_NODES` together with a
proportionally larger `PRESSJET_WORKER_HEAP_MB`. JSON
documents are read to 128 levels of nesting; deeper ones are refused as `invalid_request` (400).

## Local redaction

`pressjet redact` and the engine's redaction functions refuse with a message rather than a problem
document. These are the refusals that name a key, a deadline or a path:

| Message or code | Meaning | What to do |
| --- | --- | --- |
| "Invalid redaction plan or policy version, or a plan issued under another plan key; build a new plan" | The plan was edited, made by an earlier version, or issued under another plan key (by default, another process). | Plan again with the key you preview and apply with (`--plan-key-file`, or `RedactionOptions::plan_key`). |
| "HOME is not set: pass --plan-key-file <file> …" | Without `HOME` or `XDG_CONFIG_HOME` there is no per-user plan key, so `plan`, `preview`, `apply` and `batch` need the key file that issues and checks plans. | Make one with `head -c 32 /dev/urandom > plan.key` and pass it to every command. |
| "… belongs to another user; pass --plan-key-file …", "… can be accessed by other users; run chmod 600 on it …" or "… can be changed by other users; run chmod 700 on it …" | The per-user key (`~/.config/pressjet/redaction-plan.key`) or its folder is owned by another user, others can access the key, or others can change the folder. A key that is a symbolic link is refused too. Nothing was read. | Run `chmod 600` on your own key and `chmod 700` on its folder, or pass `--plan-key-file`. An explicit key file that others can access is used with a warning. |
| "A redaction plan key needs 32 to 1024 bytes" | `RedactionPlanKey::new` got a secret of another length (the CLI says "a plan key file holds 32 to 1024 bytes"). | Use 32 or more random bytes. |
| "The system random number generator could not make a redaction plan key" | No key was supplied and the operating system's random number generator failed (`RedactionError::PlanKeyUnavailable`). | Supply a key (`RedactionOptions::with_plan_key`, `--plan-key-file`), or fix the system's random source. |
| "Redaction time budget exceeded" | Planning, previewing or applying took longer than `PRESSJET_REDACTION_TIMEOUT_MS` (`RedactionOptions::maximum_millis`, default 30 000). Nothing was written. | Redact fewer pages at a time, or raise the budget. |
| "The PDF has content redaction cannot bound before rendering, …" | A Type 3 font's glyph looks up resources (forms, patterns, graphics states, fonts, shadings or properties) while neither the glyph nor the font has resources of its own, so its cost depends on where the text is shown (`RedactionError::UnsupportedContent`). | Redact a version of the PDF without that font, for example one printed to PDF again. |
| "Redaction budget exceeded" | A page, region, text, operator, drawing-work or image-size limit was passed (see [Redaction](guides/redaction.md#limits-and-compatibility)). | Split the document, or redact a version with smaller images. |
| `redaction_resources_exceeded` | The child process that interprets and renders the PDF passed its memory (`PRESSJET_REDACTION_HEAP_MB`), processor (`PRESSJET_REDACTION_CPU_MS`) or time (`PRESSJET_REDACTION_TIMEOUT_MS`) limit, or ended abnormally. Nothing was written. | Raise the limit for a document you trust, or redact fewer or simpler pages. |
| `redaction_output_too_large` | The redacted PDF is larger than the response limit (256 MiB for local commands). Nothing was written. | Redact fewer pages at a time. |
| `invalid_path` (batch job) | A manifest path is absolute, contains `..`, or leads outside the manifest's folder through a symbolic link. The job wrote nothing. | Put the files in the manifest's folder and name them relatively. |
