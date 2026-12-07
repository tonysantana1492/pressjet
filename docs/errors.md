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
`invalid_request`, `invalid_document`, `limit_exceeded` and a few signing codes) says what is wrong and, for documents,
where, as a [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901) into the `layout`. Details describe
structure only; they repeat no document content beyond key names the caller wrote, shortened.

The `/v1/signing` routes put their details in members of the problem document itself: `max`, `expected`,
`maxBytes`, `seq` and, for `layout_invalid`, a `diagnostics` array. Their answers are never cached.

The SDKs raise these as typed errors with the same fields, and retry the ones marked *retried*.

With HTTP/1.1, clients can send `Expect: 100-continue` and a `Content-Length` when uploading
large render requests. The server can then return `413` for a declared size above the limit,
or refuse an overloaded request, before the client sends the body. For uploads already in
progress, the server bounds the time and bytes it discards before returning the refusal.

| Code | Status | Meaning | What to do |
| --- | --- | --- | --- |
| <a id="unauthorized"></a>`unauthorized` | 401 | No `Authorization: Bearer` key, or one the server does not know. | Check the key and that it is not disabled. |
| <a id="forbidden"></a>`forbidden` | 403 | The key may not call this operation. | Add the operation to the key's `operations`. |
| <a id="origin-not-allowed"></a>`origin_not_allowed` | 403 | A publishable key was used without an allowed `Origin`, or a render ticket from another origin than the one it names. | Add the origin to the key's `allowedOrigins`, or call from your server with a secret key. For a ticket, issue it with the page's `origin`. |
| <a id="ticket-expired"></a>`ticket_expired` | 401 | The render ticket's `expiresAt` has passed. | Ask your backend for a new ticket. |
| <a id="ticket-mismatch"></a>`ticket_mismatch` | 403 | The render ticket names another operation, template or body than the request: a pinned body must be sent byte for byte as issued. | Send the ticket's `body` unchanged to its `path`, or issue a ticket for this request. See [Render tickets](guides/render-tickets.md). |
| <a id="ticket-used"></a>`ticket_used` | 409 | The single-use render ticket already got its answer. | Ask your backend for a new ticket. |
| <a id="tickets-not-configured"></a>`tickets_not_configured` | 501 | The server has no render ticket keys, or a single-use ticket was asked for where nothing can remember spent tickets. | Set `PRESSJET_TICKET_KEYS` (`pressjet keys ticket` makes one). For single use, configure the durable jobs database, or `PRESSJET_TICKET_SINGLE_USE=memory` on a single replica. |
| <a id="not-found"></a>`not_found` | 404 | No such endpoint. | See [spec/openapi.yaml](../spec/openapi.yaml). |
| <a id="method-not-allowed"></a>`method_not_allowed` | 405 | The route does not take this method. The `Allow` header names the ones it does; rendering and PDF operations take `POST`. | Use a method from `Allow`. |
| <a id="unsupported-media-type"></a>`unsupported_media_type` | 415 | The body is not `application/json`. | Set `Content-Type: application/json`. |
| <a id="payload-too-large"></a>`payload_too_large` | 413 | The body exceeds `PRESSJET_MAX_REQUEST_BYTES`. | Shrink images, or raise the limit on your server. |
| <a id="request-timeout"></a>`request_timeout` | 408 | The body took longer than the deadline to arrive. | |
| <a id="rate-limited"></a>`rate_limited` | 429 | The key spent its rate limit (`RateLimit-*` headers show the budget), already has its share of requests in progress, or already has its share of the in-flight response bytes (`PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY`) held by answers its clients have not yet taken (`detail` says which). `Retry-After` says when to try again. | Retried. Slow down, or raise the key's `rateLimit` or `maxConcurrent`. |
| <a id="invalid-idempotency-key"></a>`invalid_idempotency_key` | 400 | The `Idempotency-Key` header is not 1 to 128 letters, digits, `.`, `_` or `-`. | Send a key in that form. See [saved documents](http-api.md#saved-documents). |
| <a id="idempotency-conflict"></a>`idempotency_conflict` | 409 | The same `Idempotency-Key` was used for another request, or for a document that has expired. | Use a new key for a different request. See [saved documents](http-api.md#saved-documents). |
| <a id="job-quota"></a>`job_quota` | 429 | The project has reached its asynchronous rendering quota (queued jobs or batch records). | Wait for queued work to finish. See [Durable jobs](durable-jobs.md). |
| <a id="quota-exceeded"></a>`quota_exceeded` | 429 | The organization has used the `monthlyOperations` of its plan for this month, or a batch would take it past the limit. The problem document adds `limit`, `used` and `resetsAt` (the start of next month, UTC). No `Retry-After`: waiting does not help until then. | Change the organization's plan (`PUT /admin/v1/orgs/{id}/plan`), or wait until `resetsAt`. See [Tenancy](guides/tenancy.md#quotas-and-usage). |
| <a id="invalid-template"></a>`invalid_template` | 422 | The admin API refused a template revision: it is not UTF-8 JSON, or it does not compile. `detail` names the failing place. Nothing was stored, so the active revision still renders. | Fix the template named in `detail`. See [Tenancy](guides/tenancy.md#stored-templates). |
| <a id="server-busy"></a>`server_busy` | 503 | Every worker is busy and the queue is full, or a finished answer waited for room in the in-flight response byte budget (`PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES`) until its job's deadline and found none. `Retry-After: 1`. | Retried. Add workers or instances, or raise the response byte budget. |
| <a id="shutting-down"></a>`shutting_down` | 503 | The server is stopping. | Retried. |
| <a id="storage-unavailable"></a>`storage_unavailable` | 409 | `"store": true` or a `/v1/documents` route on a server without the durable jobs database. | Configure `PRESSJET_JOBS_DATABASE_URL`, or render without `store`. See [saved documents](http-api.md#saved-documents). |
| <a id="html-not-configured"></a>`html_not_configured` | 501 | The HTML service is disabled. | Enable the HTML Compose overlay. |
| <a id="signing-not-configured"></a>`signing_not_configured` | 501 | The server has no signing certificate. | Configure `PRESSJET_SIGNING_P12_BASE64`. |
| <a id="timestamp-authority-not-configured"></a>`timestamp_authority_not_configured` | 501 | A `/v1/sign` request asks for a `level` above B-B and the server has no time-stamp authority. | Configure `PRESSJET_TSA_URL`, or sign at B-B. |
| <a id="timestamp-failed"></a>`timestamp_failed` | 502 | The server signed, but time-stamping the signature failed. | Check the time-stamp authority and retry. |
| <a id="revocation-failed"></a>`revocation_failed` | 502 | The server signed, but collecting revocation data for B-LT or B-LTA failed. | Check that the revocation hosts are reachable and retry. |
| <a id="signature-completion-failed"></a>`signature_completion_failed` | 502 | The server signed, but finishing the signature at the requested level failed. | Retry; report it with the `requestId` if it persists. |
| <a id="invalid-json"></a>`invalid_json` | 400 | `/v1/validate-signatures` with `PRESSJET_TRUST_ANCHORS` set got a body that is not JSON. | Send a JSON body. |
| <a id="signing-keys-not-configured"></a>`signing_keys_not_configured` | 501 | The server has no envelope key ring, the one it has no longer reads, or it lacks a key an envelope still names (for example a removed `tokenKid`). | Configure `PRESSJET_SIGNING_KEYS` or `PRESSJET_SIGNING_KEYS_FILE`; see [Self-hosting](self-hosting.md#envelope-signing-keys). |
| <a id="envelope-seal-invalid"></a>`envelope_seal_invalid` | 422 | The envelope or the revision was changed outside PressJet, was sealed with a key this server does not hold, or is not an envelope. | Pass the stored envelope back with every value unchanged; key order and whitespace may differ. Never edit it. If you rotated keys, keep the old key id in the ring. See [what you may do with the stored envelope](signing-library.md#what-you-may-do-with-the-stored-envelope). |
| <a id="envelope-version-unsupported"></a>`envelope_version_unsupported` | 422 | The envelope's `schemaVersion` is not one this server reads. | Upgrade the server. |
| <a id="invitation-invalid"></a>`invitation_invalid` | 404 | The invitation token does not belong to this envelope, or is not a token at all. | Send the token from the `invite` effect of this envelope, unchanged. |
| <a id="signing-field-invalid"></a>`signing_field_invalid` | 422 | A signature position fails the checks: unknown role, page out of range, outside the page, too small (at least 100 by 20 points, initials 44 by 20), duplicated or overlapping. `detail` says which. | Fix the field named in `detail`. |
| <a id="signature-image-invalid"></a>`signature_image_invalid` | 422 | A drawn signature or initials image is not a PNG within the limits (128 KiB, 1,000,000 pixels). | Send a smaller PNG. |
| <a id="signature-image-missing"></a>`signature_image_missing` | 422 | `seal` did not get a drawn image whose hash a receipt records. | Send every drawn PNG the signers sent to `decide` in `images`. |
| <a id="expiry-invalid"></a>`expiry_invalid` | 422 | `expiresAt` is not in the future, or is more than 365 days away. | Choose an instant within the next year. |
| <a id="void-reason-invalid"></a>`void_reason_invalid` | 422 | The void reason is empty, has leading or trailing space, is over 256 characters or has control characters. | Send a plain-text reason. |
| <a id="event-chain-broken"></a>`event_chain_broken` | 422 | The stored events do not match the envelope. `seq` is the first event that does not verify. | Restore the events from the transaction log; do not edit them. |
| <a id="clock-behind"></a>`clock_behind` | 409 | The server's clock, or the replica that answered, is earlier than an instant the envelope already records. | Fix the server's clock (run NTP on every replica; skew between replicas causes this too), then repeat the request. It is transient. |
| <a id="signing-failed"></a>`signing_failed` | 500 | Certifying the PDF or signing the evidence failed. | Retry; report it with the `requestId` if it persists. |
| <a id="signer-count-invalid"></a>`signer_count_invalid` | 422 | An envelope needs 1 to 32 signers. `max` is the limit. | Open it with fewer recipients. |
| <a id="distinct-recipients-required"></a>`distinct_recipients_required` | 400 | A recipient is not a valid email address, or two signers share one. | Give each signer their own address. |
| <a id="recipient-count-mismatch"></a>`recipient_count_mismatch` | 422 | The recipients do not match the signing roles. `expected` is how many roles there are. | Send one recipient per role. |
| <a id="revision-hash-mismatch"></a>`revision_hash_mismatch` | 409 | The PDF, or the decision's `pdfSha256`, is not the one of this envelope. | Send the PDF the revision was made from. |
| <a id="envelope-closed"></a>`envelope_closed` | 409 | The envelope's status does not allow this operation. | Check the status in the envelope or its view. |
| <a id="envelope-expired"></a>`envelope_expired` | 409 | The envelope is open but past its expiry. | Prepare and open a new one. |
| <a id="decision-already-recorded"></a>`decision_already_recorded` | 409 | This signer already decided, and this is a different decision. | Nothing; the first decision stands. |
| <a id="waiting-for-previous-signer"></a>`waiting_for_previous_signer` | 409 | An earlier signer has not decided yet. | Wait for the `invite` effect. |
| <a id="prior-acceptance-changed"></a>`prior_acceptance_changed` | 409 | The earlier acceptance the signer saw is no longer the current one. | Show the signer a fresh `view`. |
| <a id="signature-name-invalid"></a>`signature_name_invalid` | 422 | The typed name is empty, over 64 characters or has control characters. | Ask for the name again. |
| <a id="signature-initials-invalid"></a>`signature_initials_invalid` | 422 | The initials are not valid, or are over 12 characters. | Ask for the initials again. |
| <a id="consent-required"></a>`consent_required` | 422 | The decision lacks `consent: true` or the current `consentVersion`. | Show the consent text of the `view` and send its version. |
| <a id="decline-has-signature-values"></a>`decline_has_signature_values` | 400 | A declined decision carries a name, initials or an image. | Send the decline without them. |
| <a id="template-changed"></a>`template_changed` | 409 | The template no longer has the `templateSha256` the request named. | Read the template again and confirm. |
| <a id="incompatible-template"></a>`incompatible_template` | 422 | The template cannot be used for signing. `detail` says why. | Fix the template. |
| <a id="layout-invalid"></a>`layout_invalid` | 422 | The template has layout errors. `diagnostics` lists them. | Fix the template. |
| <a id="prepared-pdf-too-large"></a>`prepared_pdf_too_large` | 422 | The prepared PDF is over `maxBytes`. | Shorten the document. |
| <a id="invalid-template-sha256"></a>`invalid_template_sha256` | 400 | `templateSha256` is not 64 lowercase hexadecimal characters. | Send the digest as `PressJet-Template-Digest` gave it. |
| <a id="pdf-already-signed"></a>`pdf_already_signed` | 422 | The PDF carries a signature, a timestamp or a permissions dictionary; editing it would invalidate it. | Prepare the envelope from an unsigned PDF. |
| <a id="pdf-has-form-fields"></a>`pdf_has_form_fields` | 422 | The signing flow requires a PDF without interactive form fields. | Flatten the form before preparing the envelope. |
| <a id="invalid-request"></a>`invalid_request` | 400 | The body is not JSON, lacks `"version": 1` (`/v1/signing/*` takes no `version`), or has an unknown field or a member of the wrong type. `detail` never repeats a value you sent. | Read `detail`. |
| <a id="invalid-document"></a>`invalid_document` | 422 | The document, flow, PDF or options cannot be rendered: an unknown style, a misplaced node, a corrupt image or PDF. | Read `detail`; validate against [the schema](../spec/document.schema.json). |
| <a id="limit-exceeded"></a>`limit_exceeded` | 422 | The request is valid but exceeds a server limit: pages, nodes, pixels or output size, or an MCP artifact (or group) over 16 MiB or 32 files. | Split the document or raise the limit on your server. |
| <a id="render-timeout"></a>`render_timeout` | 504 | Rendering (with its wait in the queue) passed `PRESSJET_TIMEOUT_MS`. The worker was replaced. | Retried. Simplify the document or raise the deadline. |
| <a id="render-failed"></a>`render_failed` | 502 | The worker stopped, usually by hitting its memory cap. | Retried. Raise `PRESSJET_WORKER_HEAP_MB` or shrink images. |
| <a id="internal-error"></a>`internal_error` | 500 | A bug. | Report it with the `requestId`. |

HTML that nests elements more than 512 levels deep (`<html>` counts as the first) is refused as
`invalid_document` (422), and its `detail` names the diagnostic `html_too_deep`. So is HTML that
makes the parser create far more elements than its size explains (`html_too_many_elements`; see
[HTML](html.md)). `/v1/check` returns either as a diagnostic of that code. Flatten the markup.
HTML with more elements and comments, styles or layout nodes than a document within the server's
node limit can hold (`html_too_large`; see [HTML](html.md)) is refused as `limit_exceeded` (422),
with `detail` naming the diagnostic, and `/v1/check` reports it as that diagnostic. Split the
document into several renders, set fewer properties on each element, or raise `PRESSJET_MAX_NODES`
together with a proportionally larger `PRESSJET_WORKER_HEAP_MB`. JSON documents are read to 128
levels of nesting; deeper ones are refused as `invalid_request` (400).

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
