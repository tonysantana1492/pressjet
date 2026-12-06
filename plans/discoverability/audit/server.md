# PressJet server / CLI / signing / Cloud / deployment: capability inventory vs. public documentation

Source audited: read-only copy of `main` (no git history). Nothing was built or run; every row is from reading code.
Paths are relative to the repo root. `srv/` = `crates/pressjet-server/src/`.

Doc status legend:

- **DOCUMENTED**: clear and findable in a published docs page (named).
- **THIN**: only in passing, only in CHANGELOG/OpenAPI/CLI help, only on one deep page that nothing prominent links to, or hedged ("pilot", "development API", "local", "demo") so a reader discounts it.
- **MISSING**: not found in `docs/**`, `README.md`, `llms.txt`, `CHANGELOG.md` or `web/**/*.html`.

Coverage was checked by grep over `docs/` (excluding `docs/product-delivery`, `docs/legal`, `docs/agents/plan.md`, which mkdocs excludes), `README.md`, `llms.txt`, `CHANGELOG.md`, `web/**/*.html|md`.

Not verified: whether `/cloud/v1` shipped in the Beta 9 tag or only on `main` (no git). The Beta 9 image does contain `pressjet signing serve|worker` (the Vercel demo runs them from that image, `deploy/vercel-signing-demo/Dockerfile:1`, `start.sh:76-79`).

## 0. The headline finding

The code-to-docs gap is small. The **findability and framing gap is large**:

1. **`llms.txt` links to none of**: self-hosting, HTTP API, durable jobs, tenancy, render tickets, server configuration, templates/stored templates, signing-library (own database), signing API, Cloud. An AI that starts from `llms.txt` never sees them.
2. **The entire DocuSign-class layer (`/cloud/v1`, ~110 routes, 20 hosted pages) is documented on exactly one page**, `docs/cloud.md`, titled "PressJet Cloud **development** API". The terms reminders, delegation, reassign, email OTP, access codes, witness/approver/cc, envelope templates, bulk send, public forms, embedded signing, completion certificate, audit chain, SSO/OIDC, MFA, Stripe billing, CSC, eID Easy, privacy export, reports appear in **zero** other docs pages, **zero** README/llms.txt lines, **zero** CHANGELOG lines and (except "reminder" once) **zero** website pages.
3. Every prominent entry point calls stateful signing a **"pilot"**: README ("self-hosted signing pilot"), `docs/index.md` card ("PostgreSQL pilot"), `docs/signing.md` (front-matter `badge: Pilot`, "Local native signing pilot", "Use synthetic contracts and a test certificate"), `docs/capabilities.md` row "Stateful signing pilot and signer UI", `web/digital-signatures` ("local signing pilot… Build it from source"), `web/beta.html` ("runs from source"). Durable jobs carry the same badge ("Durable render API pilot").
4. `docs/capabilities.json` / `capabilities.md` (the page llms.txt calls the capability catalog) has **no Cloud entry at all** and no entries for stored-template registry, batches, artifact stores, Helm/Kubernetes/Vercel, local console, metrics.
5. The comparison tables in `docs/signing-workflows.md` and `docs/signing-library.md` describe the stateful service with its smallest feature set ("Registry template… Typed names and initials… Decline or revoke"), which contradicts what `/cloud/v1` implements (uploaded PDFs, drawn signatures, 11 field types, 5 roles, reminders, OTP, embedded, webhooks).

---

## 1. CLI (`pressjet` binary)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| `pressjet [serve]` HTTP server | `srv/main.rs:161` | DOCUMENTED | self-hosting.md, quickstart.md, README | |
| `pressjet worker [heap_mb]` (internal render child) | `srv/main.rs:162-166`, `srv/pool.rs:717` | DOCUMENTED (as architecture) | architecture.md, self-hosting.md "Security model" | Not a user command |
| `pressjet render <file>` with `-o/--output`, `--operation` (generate, preview, draw, merge, overlay, rasterize, check, encrypt, validate-signatures), `--png`, `--scale`, `--pages`, `--quiet` | `srv/main.rs:76-90,733-776` | DOCUMENTED | agents/README.md, beta.md, pdf-signatures.md (`--operation`) | |
| `render --text` (print page text) | `srv/main.rs:89,767` | THIN | CHANGELOG only | In `--help` |
| `render --embedded-images-only` | `srv/main.rs:90,776` | MISSING | `--help` only | |
| Render input may be `.py`/`.js`/`.mjs` script that prints the document; `-` = stdin; bare document or full request | `srv/main.rs:130-133,607-645` | DOCUMENTED | security.md, document-format.md | |
| Local image/font paths auto-attached; PDF/A auto-dated | `srv/main.rs:319-392,446-496` | DOCUMENTED | guides/resources.md, document-format.md | |
| `pressjet check <file> [--json]` (exit 1 on errors) | `srv/main.rs:171,839-848` | DOCUMENTED | layout-report.md, agents/README.md | |
| `pressjet inspect <file>` `--html [--css]`, `--json`, `--data`, `--pages`, `--json-report`, `-o` | `srv/inspect.rs:37-83` | DOCUMENTED | layout-report.md, agents/README.md | |
| `pressjet template check|render` | `srv/template.rs:69-70` | DOCUMENTED | templates.md, agents/templates.md | |
| `pressjet dev <source> --data|--html|--json [--css] [--root]` live local preview server (tokened loopback page, PDF, inspection JSON) | `srv/dev.rs:161-176,361-362`, `srv/dev.html` | THIN | one line each in agents/examples/README.md:13, layout-report.md:162; web/index.html | No page explains the preview server; `--root`, `--css`, `--html`, `--json` are MISSING |
| `pressjet redact plan|preview|apply|batch`, legacy `redact <in> <rects> <out>`, `--plan-key-file` | `srv/main.rs:102-108`, `srv/redaction.rs` | DOCUMENTED | guides/redaction.md | |
| `pressjet form flatten <in> <out>` | `srv/main.rs:193-198` | DOCUMENTED | document-format.md, guides/pdf-profiles.md | |
| `pressjet compile <file.html>` (print native document) | `srv/main.rs:199` | DOCUMENTED | html.md, document-format.md | |
| `pressjet mcp [--workspace <dir>]` stdio MCP server | `srv/main.rs:167-168`, `srv/mcp/mod.rs` | DOCUMENTED | agents/README.md | |
| `pressjet guide [topic]` (8 topics: app, document, rules, pagination, styles, structure, data, report) | `srv/main.rs:578-603` | DOCUMENTED | agents/README.md | Topic names not listed in docs (THIN detail) |
| `pressjet keys new [--id] [--publishable]` | `srv/main.rs:906-913` | DOCUMENTED | self-hosting.md "API keys" | |
| `pressjet keys verification` | `srv/main.rs:218` | DOCUMENTED | verification.md, self-hosting.md | |
| `pressjet keys ticket` | `srv/main.rs:219` | DOCUMENTED | guides/render-tickets.md | |
| `pressjet verify <code> [--document] [--key] [--key-scope]` | `srv/main.rs:876-895` | DOCUMENTED | verification.md | |
| `pressjet signatures validate` with `--trust` (repeatable), `--online`, `--json` | `srv/signatures.rs:17-29,72-118` | DOCUMENTED | pdf-signatures.md | |
| `signatures validate --time RFC3339`, `--revocation require|bestEffort|off` | `srv/signatures.rs:76-87` | MISSING | subcommand usage text only | |
| `pressjet signatures extend --level B-T|B-LT|B-LTA --tsa -o` (raise level with no key) | `srv/signatures.rs:121-135` | DOCUMENTED | pdf-signatures.md | |
| `pressjet signatures prepare` / `complete` (external/offline signing: digest out, raw signature in) | `srv/signatures.rs:197-265` | THIN | one sentence at cloud.md:833 | Absent from top-level `--help` (`srv/main.rs:122-126`) and from pdf-signatures.md; `signatures complete` string is in no doc |
| `pressjet signing serve|worker|mail` | `srv/main.rs:186`, `srv/signing.rs:325-554` | DOCUMENTED but hedged | signing.md ("pilot"), cloud.md | |
| `pressjet healthcheck` | `srv/main.rs:169` | DOCUMENTED | self-hosting.md "Run it" | |
| `--version`, `--help`; unknown flags refused | `srv/main.rs:231-242,271-295` | n/a | | Docs twice say "check `pressjet serve --help`" (self-hosting.md:12, server-configuration.md:5); `serve --help` is not a recognised form: it falls to the generic help on stderr with exit 2 and lists no settings |
| Local limits `PRESSJET_MAX_PIXELS`, `PRESSJET_REDACTION_TIMEOUT_MS/HEAP_MB/CPU_MS` | `srv/config.rs:225-237` | DOCUMENTED | self-hosting.md "Without Docker" | |

## 2. Core HTTP server routes (`pressjet serve`)

Auth unless noted: `Authorization: Bearer <pj_sk_/pj_pk_ key>`; render routes also accept a `pj_tk_` ticket. All failures are RFC 9457 problem documents (`srv/server.rs:302-327`).

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| `GET/HEAD /health` (no auth; `{"status","version"}`) | `srv/server.rs:1318` | DOCUMENTED | self-hosting.md, http-api.md | No separate readiness route exists |
| `GET /metrics` Prometheus text, bearer `PRESSJET_METRICS_TOKEN`, 404 when unset | `srv/server.rs:570-583`, `srv/metrics.rs` | DOCUMENTED | self-hosting.md "Observability", guides/scaling.md | Metric names `pressjet_requests_total`, `pressjet_request_seconds`, `pressjet_requests_admitted`, `pressjet_workers`, `pressjet_jobs_queued/active/completed_total`, `pressjet_cache_bytes`, `pressjet_cache_hits_total`, `pressjet_engine` are MISSING (only queue and cut metrics are named) |
| `GET /v1/info` (operations, fonts, verificationKey, pageSizes, limits; no auth) | `srv/server.rs:547-568,1361` | DOCUMENTED | http-api.md, self-hosting.md | |
| `POST /v1/generate`, `/v1/html`, `/v1/preview`, `/v1/check`, `/v1/draw`, `/v1/merge`, `/v1/overlay`, `/v1/rasterize`, `/v1/encrypt`, `/v1/verify` | `crates/pressjet-engine/src/operation.rs:58-71`, `srv/server.rs:787-1070` | DOCUMENTED | http-api.md, api/*.md, openapi.yaml | |
| `POST /v1/html` multipart/form-data upload (own admission slot) | `srv/server.rs:852-874`, `srv/html.rs` | DOCUMENTED | html.md, migrations/gotenberg.md | |
| `"engine":"reference"` routing to WeasyPrint sidecar over Unix socket; `x-pressjet-engine` header; 501 `html_not_configured` | `srv/server.rs:972-984,1063-1067` | DOCUMENTED | self-hosting.md "The optional reference service" | |
| `POST /v1/sign` PAdES B-B, plus B-T/B-LT/B-LTA finished server-side via TSA and revocation allowlist; `certify` | `srv/server.rs:956-965,1430-1541` | DOCUMENTED | pdf-signatures.md, self-hosting.md | self-hosting.md "Signing" section still describes B-B only (stale wording) |
| `POST /v1/validate-signatures` with server trust anchors default | `srv/server.rs:966-970,1416-1425` | DOCUMENTED | pdf-signatures.md | |
| `POST /v1/templates/{id}/render` stored template; `pressjet-template-digest` header | `srv/template_registry.rs:65-67`, `srv/server.rs:794-833,1043` | DOCUMENTED | self-hosting.md "Render a stored template", templates.md | Prominent pages never say "template registry"; README says only "reusable templates" |
| File template registry: `PRESSJET_TEMPLATE_DIR`, `<id>.template.json`, 128 files, 1 MiB each, 16 MiB total, symlinks refused, loaded at start | `srv/template_registry.rs:11-13,76-112` | DOCUMENTED | self-hosting.md, server-configuration.md | |
| Stateless envelope signing `POST /v1/signing/{prepare,open,view,decide,revoke,seal,void,void-copy,effects,verify}` | `operation.rs:25-36`, `srv/server.rs:805-846,1100-1151` | DOCUMENTED | signing-library.md, openapi.yaml, self-hosting.md "Envelope signing keys" | |
| Saved documents: `"store": true`, `metadata`, `Idempotency-Key`; `GET /v1/documents`, `GET/DELETE /v1/documents/{id}`, `GET /v1/documents/{id}/pdf` | `srv/server/documents.rs:28,139-147`, `srv/server.rs:920-946` | DOCUMENTED | http-api.md "Saved documents" | Not in README/llms/web |
| Durable jobs: `POST /v1/jobs`, `POST /v1/templates/{id}/jobs`, `GET /v1/jobs/{id}`, `GET /v1/jobs/{id}/pdf`, `GET /v1/jobs/usage` | `srv/server/jobs.rs:177-197` | DOCUMENTED but hedged | durable-jobs.md (`badge: Pilot`, "Durable render API pilot") | Idempotency, leases, 4 attempts (`jobs.rs:33`), 32 active / 1,000 daily per project (`jobs.rs:31-32`), 8 MiB output |
| Batches: `POST /v1/templates/{id}/batch` (1-10,000 records, `files` or `merged` output), `GET /v1/batches/{id}` | `srv/server/batches.rs:149-159` | DOCUMENTED | durable-jobs.md "Batches" | Under the "pilot" page |
| Job/batch completion webhooks, HMAC-SHA-256 over `<timestamp>.<body>`, `PressJet-Webhook-Signature`/`-Timestamp`, retry with backoff, circuit break | `srv/server/jobs/webhook.rs`, `srv/webhook_transport.rs` | DOCUMENTED | durable-jobs.md "Completion webhooks" | web/index.html mentions "signed webhooks" |
| Artifact stores: `postgres` (default), `file`, `s3` (SigV4, no SDK, path/virtual-host style, presigned 302 redirect) | `srv/artifact/{postgres,file,s3,sigv4}.rs`, `srv/config.rs:633-795` | DOCUMENTED | durable-jobs.md, server-configuration.md, self-hosting.md | Not in README/llms/capabilities |
| Render tickets: `POST /v1/tickets`, `GET /v1/tickets/{ticket}` links, `pj_tk_`, pin template/body/origin, `singleUse`, `job-pdf` | `srv/tickets.rs`, `srv/server/ticket_http.rs:23`, `srv/server.rs:700-776` | DOCUMENTED | guides/render-tickets.md | |
| MCP over Streamable HTTP: `POST /mcp`, `GET /mcp/artifacts/{id}`, `pressjet://artifacts/…` resources | `srv/server/mcp_http.rs`, `srv/server/artifacts.rs:11` | DOCUMENTED | agents/README.md | |
| MCP tools: `check_document`, `render_document`, `preview_pages`, `merge_pdfs`, `sign_pdf` (only with certificate), `authoring_guide` | `srv/mcp/tools.rs:32-105` | DOCUMENTED | agents/README.md | Two protocol revisions supported |
| CORS: uniform preflight, per-key `allowedOrigins`, exposed rate headers | `srv/server.rs:585-606,1198-1202` | DOCUMENTED | self-hosting.md "API keys" | |
| Response headers: `X-Request-Id` echo, `RateLimit-Limit/Remaining/Reset`, `Retry-After`, `x-pressjet-served`, opt-in `Server-Timing` | `srv/server.rs:47-53,1190-1226,1049-1061` | DOCUMENTED | self-hosting.md, errors.md | |
| JSON access log line per request | `srv/server.rs:1234-1249` | DOCUMENTED | self-hosting.md "Observability" | |
| Graceful stop on SIGTERM/Ctrl-C; `shutting_down` code | `srv/main.rs:998-1006` | THIN | errors.md lists the code only | |
| Tracing / OpenTelemetry | none in code | n/a | | Not implemented; docs do not claim it |
| TLS termination | none in code | DOCUMENTED (as absent) | self-hosting.md "TLS and reverse proxy" | |

## 3. Authentication, keys, limits, isolation

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Modes: single key, key file (hot reload every 5 s), disabled, PostgreSQL tenancy | `srv/config.rs:20-31,270-328`, `srv/main.rs:1008-1026` | DOCUMENTED | self-hosting.md, guides/tenancy.md | |
| Key file fields `id, hash, kind, operations, allowedOrigins, rateLimit, maxConcurrent, signVerificationCodes, disabled`; only SHA-256 stored | `srv/keys.rs:219-334` | DOCUMENTED | self-hosting.md table | |
| Secret vs publishable keys; `sign`/`signing` opt-in | `srv/keys.rs:152-166,274-283` | DOCUMENTED | self-hosting.md | |
| Per-key rate limit, per-key concurrency share, running share (fairness), in-flight byte budget | `srv/config.rs:409-446`, `srv/limiter.rs`, `srv/server.rs:1153-1187` | DOCUMENTED | server-configuration.md, self-hosting.md "Sizing" | |
| Connection limits, per-address cap (/64), proxy exemptions, first-byte/header/body/write timeouts, minimum write rate, slow-client cuts | `srv/listener.rs`, `srv/listener/write_timeout.rs`, `srv/config.rs:556-606` | DOCUMENTED | server-configuration.md "Connections and deadlines" | |
| Worker pool: process per job, env cleared, `RLIMIT_DATA` heap cap, `RLIMIT_CPU`, deadline kill, RSS recycle, short-job reserved worker | `srv/pool.rs:717`, `srv/worker.rs:169-185`, `srv/config.rs:527-531,614-615` | DOCUMENTED | architecture.md, self-hosting.md "Security model", server-configuration.md | |
| Signing key isolation: worker that held the certificate or key ring is retired | `srv/server.rs:208-209`, `srv/pool.rs` | DOCUMENTED | self-hosting.md, security.md | |
| Result cache per API key, shared in-flight dedup | `srv/pool.rs`, `srv/config.rs:616-619` | DOCUMENTED | self-hosting.md, server-configuration.md | |
| No network fetch while rendering; TSA/OCSP/CRL restricted to allowlisted hosts | `srv/server.rs:1455-1477` | DOCUMENTED | security.md, server-configuration.md | |
| `PRESSJET_FONTS_DIR` (64 fonts, embedding licence checked) | `srv/fonts.rs` | DOCUMENTED | server-configuration.md, typography.md | |
| Secrets only from files (`*_FILE`) for admin token and S3 key; env variants refused | `srv/config.rs:332-370,756-761` | DOCUMENTED | server-configuration.md | |
| Every `PRESSJET_*` server variable (about 95 read by code) | `srv/config.rs`, `srv/signing*.rs` | DOCUMENTED | guides/server-configuration.md | Checked name by name; only `PRESSJET_TEST_DATABASE_URL` (tests) is absent |

## 4. Tenancy and admin API (`PRESSJET_AUTH=postgres`)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Organizations, plans, projects, API keys, usage in PostgreSQL; schema auto-migrated under advisory lock | `srv/tenancy/mod.rs`, `srv/tenancy/schema.sql` | DOCUMENTED | guides/tenancy.md | Not in README/llms/web |
| Admin API (admin token only): `PUT/GET /admin/v1/plans[/{id}]`, `POST/GET /admin/v1/orgs`, `PUT /admin/v1/orgs/{id}/plan`, `POST/GET /admin/v1/projects`, `POST/GET /admin/v1/keys`, `DELETE /admin/v1/keys/{id}`, `GET /admin/v1/projects/{id}/usage` | `srv/tenancy/admin.rs:256-419` | DOCUMENTED | guides/tenancy.md, openapi.yaml | |
| Stored template revisions per project: store, activate, list, read revision, roll back | `srv/tenancy/admin.rs:357-405` | DOCUMENTED | guides/tenancy.md "Stored templates" | The best answer to "no templates"; reachable only via Deploy and operate > Tenancy |
| Draft template preview to PNG, not billed: `POST /admin/v1/projects/{id}/templates/preview` | `srv/server/admin_preview.rs`, `srv/tenancy/admin.rs:219-220` | DOCUMENTED | guides/tenancy.md | |
| Monthly operation quota (`429 quota_exceeded` with `limit/used/resetsAt`), plan request-size cap, usage metering by day/operation/pages/bytes | `srv/tenancy/quota.rs`, `srv/server.rs:320-324,517-529` | DOCUMENTED | guides/tenancy.md | |
| 5 s key cache, immediate revocation incl. tickets | `srv/tenancy/mod.rs` | DOCUMENTED | guides/tenancy.md | |
| Split roles `PRESSJET_ROLE=all|api|worker`, project-fair claiming, queue metrics | `srv/config.rs:36-57`, `srv/server/jobs.rs` | DOCUMENTED | guides/scaling.md | |

## 5. Stateful signing service: base routes (`pressjet signing serve`, `/v1/signing/*`)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Three processes: API (`serve`), sealing `worker`, `mail` worker, on one PostgreSQL | `srv/signing.rs:325-554` | DOCUMENTED, hedged "pilot" | signing.md, cloud.md | |
| Sender: `GET /v1/signing/templates`, `POST /v1/signing/revisions`, `GET …/revisions/{id}/pdf`, `POST /v1/signing/envelopes`, `GET …/envelopes/{id}`, `POST …/{id}/revoke`, `GET …/{id}/{pdf|evidence|…}` | `srv/signing/http.rs:561-567` | DOCUMENTED | signing-api.md | In no OpenAPI file (`capabilities.json` has `"openapi": []`) |
| Recipient: `GET/POST /v1/signing/invitation`, `GET /v1/signing/invitation/{original|pdf|evidence}` | `srv/signing/http.rs:499-508` | DOCUMENTED | signing-api.md | |
| Sequential and parallel stages (`signingStages`) | `srv/signing/http/envelopes.rs` | DOCUMENTED | signing-api.md "Signing stages" | |
| Panel sessions: `POST /v1/signing/panel-links`, `…/inspect`, `GET/POST/DELETE /v1/signing/panel-session` (one-time link, 8 h HttpOnly cookie) | `srv/signing/http.rs:707-714`, `http/sessions.rs` | DOCUMENTED | signing-api.md, signing-pages.md | |
| Hosted pages: sender dashboard `/`, signer page `/sign` | `srv/signing/http.rs:718-724`, `ui/sender.html`, `ui/sign.html` | DOCUMENTED | signing-pages.md | |
| `/firmar` alias of the signer page | `srv/signing/http.rs:724` | MISSING | | UI itself is English only (`lang="en"` in every `ui/*.html`) |
| Custom signer UI per project (`signerUi`), CORS bound to that origin | `srv/signing.rs:46,80-108` | DOCUMENTED | signing-pages.md | Example in `examples/signing/custom-ui` |
| Project grants `PRESSJET_SIGNING_PROJECTS` (`project`, `templates`, `signerUi`, `organization`, `embedOrigins`, `organizationAdmin`, `teamAdmin`, `stripeCustomerId`) | `srv/signing.rs:41-57` | DOCUMENTED | signing.md, cloud.md | No single reference table of the grant fields (THIN) |
| Receipt evidence: name, email, role, consent + version, document hash, DB-clock time, IP (trusted-proxy rules), user agent | `http/envelopes.rs` | DOCUMENTED | signing-api.md "Acceptance receipts" | |
| Rate limits per address and credential; trusted proxy with shared secret | `srv/signing.rs:167-217,451-459` | DOCUMENTED | signing-api.md "Limits" | |
| Service **binds to 127.0.0.1 only**; PostgreSQL must be loopback or Unix socket, no TLS | `srv/signing.rs:335-345,463` | DOCUMENTED | signing.md, cloud.md "Production rollout" | Real constraint, not a doc defect; same for jobs DB (`jobs.rs:93-106`) and tenancy DB |
| Auth for the signing service: `PRESSJET_API_KEY` or key file only (tenancy DB keys refused) | `srv/signing.rs:286-294` | THIN | implied in signing.md | Not stated that `PRESSJET_AUTH=postgres` cannot back the signing service |

## 6. PressJet Cloud layer (`/cloud/v1`, same binary and process as section 5)

All rows: **documented only in `docs/cloud.md`** (and `spec/cloud.openapi.yaml`) unless noted. That page is in the mkdocs nav (Signing > PressJet Cloud) but nothing in README, llms.txt, docs/index.md, capabilities, CHANGELOG or the website links or names it; signing.md links it once. Treat every row as THIN-by-placement even where the prose is thorough.

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Upload any PDF with field layout; re-layout to new revision; page images | `http/cloud.rs:54,142,175`; routes `http.rs:576-580` | THIN-by-placement | cloud.md "Prepare the documents and send" | |
| Render document from registered template (`documents:render`) | `http.rs:577` | same | cloud.md | |
| Multi-document envelopes: 16 PDFs, 24 MiB each, 32 MiB total, 128 recipients, 256 fields | `http/cloud.rs:23-26` | same | cloud.md:150 | capabilities.md says "up to 32 ordered recipients" |
| Recipient roles: signer, approver, witness, reader, cc | `http/cloud.rs:308-322` | same | cloud.md table | |
| Sequential/parallel stages incl. reader and witness placement | `http/cloud.rs:336` | same | cloud.md | |
| Field types: signature, initials, signer name, signing date, date, text, number, email, checkbox, dropdown, radio | `crates/pressjet-engine/src/envelope/cloud_fields.rs:72-91` | same | cloud.md:131 | |
| Typed or **drawn** signatures (vector strokes) in hosted UI | `http/envelopes.rs:711` | same | cloud.md:230 | signing-workflows.md says the service does "Typed names and initials" |
| Visual field editor in sender panel (drag, keyboard placement) | `ui/sender.html`, `ui/signing.js` | same | cloud.md:109-113 | |
| Drafts: create, edit with version check, send; duplicate envelope to draft | `http/cloud_drafts.rs:13-180` | same | cloud.md | |
| Envelope list/search with filters and cursor | `http/cloud.rs:824` | same | cloud.md "Find sent agreements" | |
| Expiration: `expiresInDays` 1-90 (default 7), `PATCH …/deadline`, `expired` event | `http/cloud.rs:1492`, `signing.rs:385` | same | cloud.md:87-92 | |
| Reminders: manual `…/remind`, automatic `reminderAfterMinutes` / `reminderEveryMinutes` | `http/cloud.rs:424,1437`, `mail.rs:434-470` | same | cloud.md:78-85 | web/signing mentions "reminder" once |
| Decline (with reason for approvals), revoke by sender | `http/envelopes.rs`, `http.rs:609` | same | cloud.md, signing-api.md | No "void after completion" in the stateful service (only in the stateless library) |
| Reassign recipient; recipient-initiated delegation | `http/cloud.rs:1279,1378` | same | cloud.md:74,102 | |
| Recipient auth: link, email OTP (8-digit, HMAC-derived), external access code (`accessCodeSha256`), eID Easy | `http/cloud.rs:386-400`, `otp.rs:14-18`, `http/cloud_access.rs:122-196` | same | cloud.md | No SMS/phone OTP in code |
| Custom consent text with versioning; consent frozen per envelope | `http/agreement_policy.rs:13-63` | same | cloud.md:46-50 | |
| Email delivery: SMTP relay (STARTTLS/implicit, auth, private CA) or local test sink; durable outbox, 8 attempts, stable Message-ID | `mail.rs:16-17,20-24` (lettre) | same + signing.md | cloud.md "Deliver email with an SMTP relay" | Plain-text English emails only; no provider API adapters (no SES/SendGrid/Resend code) |
| Email kinds: invitation (role-specific), reminder, OTP code, completion, team invitation, email sign-in link | `mail.rs:280-300,486-515` | same | cloud.md | |
| Events: sent, viewed, accepted, declined, revoked, reminded, reassigned, delegated, deadline_changed, identity_verified, expired, published; JSON feed and SSE stream with `Last-Event-ID` | `http/cloud.rs:989,1002`; `database::cloud_event` callers | same | cloud.md "Events and reporting" | |
| Envelope webhooks `envelope.<event>`: per-workspace destinations file, HMAC-SHA-256 `v1=`, 5 attempts, delivery log and manual retry API | `webhooks.rs:16-60,219`, `http/cloud_webhooks.rs` | same | cloud.md:288-372 | |
| Artifacts: sealed PDFs (each certified), CMS evidence, completion certificate PDF, per-document downloads for sender and recipient | `http/envelopes.rs:997-1005`, `http/cloud.rs:874-960` | same | cloud.md | |
| Seal level B-B/B-T/B-LT/B-LTA for Cloud envelopes | `signing.rs:138-165,373` | same | cloud.md "Timestamped Cloud seals" | |
| One-call generate-and-send with idempotency, durable operation, `sendAt` scheduling | `http/cloud_commands.rs:76-315` | same | cloud.md:193-201 | |
| Envelope templates: versioned publish, get, list, preview; text templates with `{{variables}}` and saved-PDF templates | `http/cloud_templates.rs:163-337` | same | cloud.md "Workspace templates…" | |
| Bulk send: JSON or CSV batches, preview (200 rows), per-row status and retry | `http/cloud_commands.rs:553-701` | same | cloud.md:265-269 | |
| Conditional workflows: versioned graph of condition/send/finish steps, runs | `http/cloud_workflows.rs:52-284` | same | cloud.md:271-274 | |
| Public agreement forms (hosted `/forms/{id}`, max submissions, expiry) | `http/public_forms.rs:71-341` | same | cloud.md "Public agreement forms" | |
| Embedded signing: `embed-sessions` (≤600 s), `/embed/sign/{id}`, postMessage `ready/signed/declined`, origin allowlist | `http/embed.rs:14-170` | same | cloud.md "Embedded signing" | guides/render-tickets.md says tickets work like "DocuSign's embedded signing" but does not link this |
| Branding: signing name, PNG logo, accent (orange/blue/green/violet), name on emails | `http/workspace_settings.rs:20-76` | same | cloud.md:241-243 | Accent is a fixed set of four |
| Public verification page `/verify` (browser hashes PDF, exact match) | `http.rs:676,683`, `workspace_settings.rs:154` | same | cloud.md:245-249 | |
| Signed-file retention policy (7 days to 10 years) | `workspace_settings.rs:62`, `signing.rs:384` | same | cloud.md:251-256 | |
| Thumbnails | `http/cloud.rs:231` | same | cloud.md:278 | |
| Reports with CSV/JSON export | `http/cloud.rs:1064`, `ui/reports.html` | same | cloud.md "Exportable agreement reports" | |
| Team: members, roles (administrator/sender/viewer), invitations, access history, member panel links | `http/cloud_team.rs`, `http/team_invites.rs`, `http/sessions.rs` | same | cloud.md "Workspace members and permissions" | |
| Workspace SSO via OIDC (auth code + PKCE, RS256), Google and Microsoft presets, public company registration `/register` | `signing/oidc.rs`, `http/oidc.rs`, `http/registration.rs`, routes `http.rs:709-710` | same | cloud.md | |
| Passwordless email sign-in (`PRESSJET_CLOUD_EMAIL_ACCESS`) and workspace switcher | `signing/email_access.rs`, `http/email_access.rs`, `http/sessions.rs` | same | cloud.md "Email sign-in" | |
| MFA: TOTP authenticator, 10 recovery codes, mandatory-MFA policy, re-verification at decision | `http/mfa.rs:84-309` | same | cloud.md "Workspace security and privacy" | |
| Workspace integration keys `pj_ws_read_` / `pj_ws_send_`, time-limited, revocable | `http/integration_keys.rs:15-190` | same | cloud.md:37-44 | Key prefixes not stated in docs |
| Organizations, monthly document plans (`usage_limit_reached`), usage ledger | `signing/plans.rs`, `http/cloud_billing.rs` | same | cloud.md "Organization administration" | |
| Stripe: Checkout, signed billing webhook, usage-invoice drafts | `signing/billing.rs`, `signing/invoicing.rs`, `http/usage_invoices.rs`, `http.rs:717` | same | cloud.md | |
| Individual certificate signatures (signer's own RSA key, digest out / signature in) up to 128 signers | `http/personal.rs` | same | cloud.md "Individual certificate signatures" | |
| Remote signing via CSC `signHash`, with hosted OAuth authorization | `signing/certificate_providers.rs`, `http/csc_authorization.rs` | same | cloud.md | |
| eID Easy: hosted identity check, hosted advanced/qualified signatures, ID-card widget | `http/eid_identity.rs`, `http/hosted_signature.rs` | same | cloud.md | |
| Advanced/qualified policy checks (ETSI QC statements), personal archive level | `http/assurance.rs:40-80`, `signing.rs:374` | same | cloud.md | |
| Regulated records (21 CFR Part 11 style: confirmed signer, signature meaning, re-auth) | `http/regulated.rs:19-292` | same + cloud-validation.md | cloud.md "Regulated records" | |
| Hash-linked audit log per workspace, reader keys, SIEM export script | `http/audit.rs:18-35`, `signing.rs:395-402` | same | cloud.md "Audit chain and SIEM export" | |
| Privacy: subject export, retention hold, scheduled erasure with cancel window | `http/privacy.rs:27-171` | same | cloud.md | |
| Installed-version and latest-release check (calls api.github.com) | `http/release_status.rs:23-54` | THIN | one sentence cloud.md:34 | Outbound call to GitHub is not disclosed as such |
| 20 hosted workspace pages (`/workspace`, `/workspace/{signing,templates,workflows,team,reports,settings,security,privacy,administration,organization}`, `/register`, `/verify`, `/forms/{id}`, `/embed/sign/{id}`, `/email-access`, `/team-invitation`) | `http.rs:675-706`, `ui/*.html` | same | cloud.md, signing-pages.md | No screenshots or page list anywhere |
| "PressJet Cloud" as a hosted SaaS operated by the vendor | none in repo | n/a | | "Cloud" is self-hosted software served by `pressjet signing serve`; docs never say this in one sentence, which invites both under- and over-reading |

## 7. Storage-neutral signing library surface (server side)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Ten stateless routes, sealed envelope, event chain, effects for the integrator to dispatch | `srv/server.rs:1100-1151` | DOCUMENTED | signing-library.md | |
| Key ring with rotation (`PRESSJET_SIGNING_KEYS[_FILE]`) | `srv/config.rs:451-491` | DOCUMENTED | self-hosting.md "Envelope signing keys" | |
| Own PDFs with boxes, typed or drawn PNG signature, expiry up to 365 days, void + VOIDED copy | engine (out of scope); routes above | DOCUMENTED | signing-library.md | |
| Independent offline verifier `scripts/verify_signing_agreement.py` | script | DOCUMENTED | signing-workflows.md, cloud.md | |

## 8. Deployment surface

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| OCI image: distroless, non-root, no shell, `HEALTHCHECK`, amd64 + arm64 | `Dockerfile` | DOCUMENTED | self-hosting.md | |
| `deploy/docker-compose.yml` (read-only, cap_drop ALL, no-new-privileges) + `keys.example.json` | files | DOCUMENTED | self-hosting.md | |
| `deploy/jobs.compose.yml` (durable jobs, `--profile split` workers) | file | DOCUMENTED | durable-jobs.md, guides/scaling.md | |
| `deploy/storage.compose.yml` (PostgreSQL + MinIO) | file | DOCUMENTED | self-hosting.md | |
| `deploy/templates.compose.yml` | file | DOCUMENTED | self-hosting.md | |
| `deploy/html.compose.yml` + `services/html` (WeasyPrint reference sidecar, PDF/UA) | files | DOCUMENTED | self-hosting.md | |
| `deploy/console.compose.yml` + `services/local-console` (local SQLite mode; **admin mode** = web UI for tenancy: orgs, projects, keys, template editor with preview, usage, documents, batches) | `services/local-console/app.py`, `admin.html`, README | THIN | one sentence in self-hosting.md "Try the local console"; CHANGELOG | The only GUI for templates/tenancy; the detail lives in a repo README outside the docs site |
| `deploy/local.compose.yml` (local API + website) | file | DOCUMENTED | self-hosting.md "Local API and website" | |
| `deploy/kubernetes.yaml` (probes via `pressjet healthcheck`) | file | DOCUMENTED | self-hosting.md | |
| `deploy/kubernetes-scaled.yaml` (API + worker Deployments, KEDA ScaledObject, PDBs, DB proxy sidecar) | file | DOCUMENTED | guides/scaling.md | |
| Helm chart `deploy/helm/pressjet` (keys Secret, config, jobs bundled/external, templates, fonts, tickets, signing, reference HTML, ingress, HPA, PDB, ServiceMonitor, NetworkPolicy, `helm test`) | chart, README | THIN | one sentence in self-hosting.md:32 linking to the chart README | Chart README is not a docs-site page; external DB proxies (pgbouncer, cloud-sql-proxy, alloydb-auth-proxy) named only there |
| Vercel: root `vercel.json` container deploy | file | DOCUMENTED | self-hosting.md "Deploy to Vercel", web/beta.html | |
| Vercel signing demo (nginx + ephemeral PostgreSQL + signing serve/worker + API) | `deploy/vercel-signing-demo/*` | DOCUMENTED | self-hosting.md | Ephemeral by design; framed as "demo" |
| Encrypted backups: systemd unit + timer, `scripts/pressjet-cloud-backup`, `scripts/pressjet-cloud-db` | `deploy/cloud-backup/*` | THIN-by-placement | cloud.md "Scheduled encrypted backups" | Scripts themselves not opened in this audit |
| Guided Cloud install `scripts/setup-signing-cloud.py` | referenced | THIN-by-placement | cloud.md "Guided self-hosted installation" | Script not opened |
| MCP Registry manifest `server.json` (npm + PyPI, stdio) | file | DOCUMENTED | agents/README.md, release-notes.md | |
| Installer `web/install.sh`: SHA-256 check, `~/.local` install, registers MCP + Agent Skill for Claude Code, Codex, Cursor | `web/install.sh:1-160` | DOCUMENTED | llms.txt, web/get-started.md | Env vars `PRESSJET_VERSION`, `PRESSJET_BIN_DIR`, `PRESSJET_NO_AGENTS` are MISSING (script comments only) |
| Release binaries glibc/musl Linux, macOS | n/a here | DOCUMENTED | beta.md, self-hosting.md | |

## 9. Tools and examples (user-facing)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| VS Code extension "PressJet Preview" (local preview, go to preview anchor) | `tools/vscode` | THIN | one line in sdks.md:25; web/features | |
| `tools/document-workspace` (protect+sign, signature review HTML report, OCR review) | README | THIN | not linked from docs nav (pdf-operations.md mentions "workspace") | Described as "pilots" |
| `examples/signing/own-database` (runnable SQLite app + signer page) | files | DOCUMENTED | signing-library.md, signing-workflows.md | |
| `examples/signing/custom-ui` | files | DOCUMENTED | signing-pages.md | |
| `examples/signing/multi-page-template.py`, `servicio.template.json` | files | DOCUMENTED | signing.md | |
| `examples/forms/intake.html`, `examples/in-process/wasm_invoice.py`, `examples/migration/render.mjs` | files | not checked in depth | | Outside server scope |

---

## (1) MISSING list

1. `/firmar` signer-page alias (`srv/signing/http.rs:724`).
2. `pressjet render --embedded-images-only` (help text only).
3. `pressjet signatures validate --time` and `--revocation require|bestEffort|off`.
4. `pressjet dev` options `--root`, `--css`, `--html`, `--json`, and any description of the live preview server.
5. `pressjet signatures complete` by name; `prepare`/`complete` are also absent from the top-level `--help`.
6. Prometheus metric names other than the queue and cut metrics.
7. Installer variables `PRESSJET_VERSION`, `PRESSJET_BIN_DIR`, `PRESSJET_NO_AGENTS`.
8. Integration key prefixes `pj_ws_read_` / `pj_ws_send_`; embed session prefix `pje_`.
9. A one-sentence definition of what "PressJet Cloud" is (self-hosted workspace layer of `pressjet signing serve`, not a vendor SaaS).
10. Any CHANGELOG entry for the Cloud layer (`## Unreleased` is empty; "Cloud", "OIDC", "reminder", "embedded signing" have zero hits).
11. Any `capabilities.json` / `capabilities.md` entry for: Cloud, stored-template registry and revisions, batches, artifact stores (S3/file), Helm/Kubernetes/Vercel targets, local console, metrics.
12. `llms.txt` links to: self-hosting, http-api, server-configuration, durable-jobs, tenancy, scaling, render-tickets, templates, signing-library, signing-api, signing-pages, cloud, `spec/cloud.openapi.yaml`.
13. OpenAPI for the base stateful routes (`/v1/signing/templates|revisions|envelopes|invitation|panel-*|oidc`); they exist only as a table in signing-api.md.
14. Statement that the signing service cannot use `PRESSJET_AUTH=postgres` keys (`srv/signing.rs:290-292`).

## (2) THIN list

1. **Whole Cloud layer**: one page (`docs/cloud.md`), titled "development API", unreferenced from README, llms.txt, index.md, capabilities, CHANGELOG, website.
2. **Stateful signing** everywhere labelled "pilot" / "local" / "synthetic contracts and a test certificate" (README, index.md, signing.md, signing-workflows.md, capabilities, web/digital-signatures, web/beta.html), although cloud.md documents SMTP relay, HTTPS origin, production rollout, backups and recovery for the same service.
3. **Durable jobs, batches, webhooks**: complete page, but `badge: Pilot` and title "Durable render API pilot"; error text in code also says "jobs pilot" (`jobs.rs:105`).
4. **Stored templates**: file registry in self-hosting.md; revisions/activation/preview only under "Tenancy"; README says only "reusable templates"; the Templates nav section covers authoring, not server storage.
5. **Local console admin mode** (the template/tenancy GUI): one sentence in docs.
6. **Helm chart**: one sentence in docs; detail in the chart README.
7. **Storage adapters (S3/MinIO/file/PostgreSQL)**: documented under durable jobs only; absent from README, llms.txt, capabilities.
8. `pressjet dev`, `signatures prepare`, `render --text`, VS Code extension, document-workspace tools.
9. Grant fields of `PRESSJET_SIGNING_PROJECTS` have no reference table.
10. Graceful shutdown behaviour.
11. Release check calling api.github.com.
12. README mentions deployment only as "self-hosted Docker or Kubernetes" in one table cell; no mention of jobs, webhooks, tenancy, tickets, S3, Helm, Vercel, MCP HTTP.

## (3) Signing platform vs a DocuSign-style checklist

"Docs" = docs pages; "Site" = `web/**/*.html`, README, llms.txt.

| Capability | Implemented? | Evidence | Docs say so? | Site/README/llms say so? |
| --- | --- | --- | --- | --- |
| Envelopes with lifecycle and status API | Yes | `http/envelopes.rs`, `http/cloud.rs:441-824` | Yes (signing-api.md, cloud.md) | Partly (web/signing: "open an envelope") |
| Multiple documents per envelope | Yes (16) | `http/cloud.rs:23` | cloud.md only | No |
| Upload arbitrary PDF + place fields | Yes | `http/cloud.rs:54-175` | cloud.md only | No |
| Visual field placement UI | Yes | `ui/sender.html`, `ui/signing.js` | cloud.md only | No |
| Recipient roles (signer, approver, witness, reader, cc) | Yes | `http/cloud.rs:308-322` | cloud.md only | No |
| Sequential and parallel routing | Yes | `http/cloud.rs:336`, signing-api stages | Yes | Partly ("ordered signers") |
| Field types (signature, initials, name, sign date, date, text, number, email, checkbox, dropdown, radio) | Yes (11) | `cloud_fields.rs:72-91` | cloud.md only | No |
| Formula/conditional fields, attachments from signer, payments | No | not found | not claimed | not claimed |
| Typed and drawn signatures | Yes | `http/envelopes.rs:711` | cloud.md, signing-library.md | Partly (web mentions drawn for the library) |
| Hosted sender UI | Yes | `ui/sender.html`, `/workspace/*` | signing-pages.md, cloud.md | Yes (web/signing "built-in sender and signer pages") |
| Hosted signer UI | Yes | `ui/sign.html` | Yes | Yes |
| Embedded signing (iframe + events) | Yes | `http/embed.rs` | cloud.md only | No |
| Embedded sending (open panel from your app) | Yes | `http/sessions.rs`, panel-links | signing-pages.md | No |
| Email delivery | Yes, SMTP only | `mail.rs` (lettre) | cloud.md, signing.md | Partly ("Add PostgreSQL and mail") |
| Provider mail APIs (SES, SendGrid, Resend…) | No | no code | not claimed | not claimed |
| SMS delivery / SMS OTP | No | no code | not claimed | not claimed |
| Reminders (manual + scheduled recurring) | Yes | `mail.rs:434-470`, `cloud.rs:424,1437` | cloud.md only | One mention (web/signing) |
| Expiration and deadline change | Yes | `cloud.rs:1492` | cloud.md | No |
| Decline | Yes | `http/envelopes.rs` | Yes | No |
| Sender revoke of open envelope | Yes | `http.rs:566,609` | Yes | No |
| Void after completion + VOIDED copy | Partial: stateless library only | `operation.rs:32-33` | signing-library.md | No |
| Reassign / delegate | Yes | `cloud.rs:1279,1378` | cloud.md only | No |
| Access code | Yes (`external_code`) | `http/cloud_access.rs:18` | cloud.md only | No |
| Email OTP | Yes | `otp.rs`, `cloud_access.rs:122-196` | cloud.md only | No |
| ID verification | Partial: eID Easy only | `http/eid_identity.rs` | cloud.md only | No |
| Knowledge-based auth, phone auth | No | no code | not claimed | not claimed |
| Consent capture with versioned text, custom consent | Yes | `agreement_policy.rs` | Yes | Yes ("records consent") |
| Audit trail / evidence (CMS-signed manifest, receipts, IP, UA) | Yes | `http/envelopes.rs`, engine | Yes | Yes ("signed evidence") |
| Tamper-evident audit log + SIEM export | Yes | `http/audit.rs` | cloud.md only | No |
| Certificate of completion | Yes | `http/envelopes.rs:1005` | cloud.md only | No |
| PAdES seal of final PDF, B-B to B-LTA | Yes | `signing.rs:138-165` | cloud.md, pdf-signatures.md | Yes (sealed PDF) |
| Signer's own certificate / remote QES (CSC, eID Easy) | Yes | `http/personal.rs`, `csc_authorization.rs`, `hosted_signature.rs` | cloud.md only | No |
| Public verification page | Yes (hash match) | `workspace_settings.rs:154` | cloud.md only | No |
| Offline independent verifier | Yes | `scripts/verify_signing_agreement.py` | Yes | Partly |
| Webhooks (Connect equivalent) with delivery log and retry | Yes | `webhooks.rs`, `cloud_webhooks.rs` | cloud.md only | No (site's "signed webhooks" refers to render jobs) |
| Event feed / SSE | Yes | `cloud.rs:989-1002` | cloud.md only | No |
| Envelope templates (versioned) | Yes | `cloud_templates.rs` | cloud.md only | No |
| Bulk send (CSV/JSON) | Yes | `cloud_commands.rs:553-701` | cloud.md only | No |
| Web forms / PowerForms equivalent | Yes | `public_forms.rs` | cloud.md only | No |
| Conditional workflows | Yes (bounded graph) | `cloud_workflows.rs` | cloud.md only | No |
| Scheduled sending | Yes (`sendAt`) | `cloud_commands.rs` | cloud.md only | No |
| Branding | Partial: name, PNG logo, 4 accent colors; plain-text emails | `workspace_settings.rs:20-76`, `mail.rs` | cloud.md only | No |
| i18n / multiple languages | No: UI, emails and consent are English only (`/firmar` is just a path alias) | `ui/*.html`, `cloud.rs:27-31` | not claimed | not claimed |
| Teams, roles, permissions | Yes | `cloud_team.rs` | cloud.md only | No |
| SSO (OIDC), Google/Microsoft, email magic link | Yes | `signing/oidc.rs`, `email_access.rs` | cloud.md only | No |
| SAML | No | no code | not claimed | not claimed |
| MFA (TOTP + recovery codes) | Yes | `http/mfa.rs` | cloud.md only | No |
| Scoped API/integration keys | Yes | `integration_keys.rs` | cloud.md only | No |
| Reports/analytics export | Yes | `cloud.rs:1064` | cloud.md only | No |
| Retention policy, legal hold, subject export/erasure | Yes | `workspace_settings.rs:62`, `privacy.rs` | cloud.md only | No |
| Usage plans, Stripe checkout and invoicing | Yes | `plans.rs`, `billing.rs`, `invoicing.rs` | cloud.md only | No |
| Regulated records (Part 11 style) | Yes (controls; operator must validate) | `http/regulated.rs` | cloud.md, cloud-validation.md | No |
| OpenAPI for the platform | Yes | `spec/cloud.openapi.yaml` (2,125 lines) | linked from cloud.md only | No (llms.txt lists only `openapi.yaml`) |
| Official SDK methods for `/cloud/v1` | Not checked (sdks/ out of scope) | | | |
| Mobile apps, in-person signing, notary | No | no code | not claimed | not claimed |
| Managed multi-region SaaS | No (self-hosted; loopback-bound listener, loopback/Unix-socket PostgreSQL) | `signing.rs:335-345,463` | stated | stated |

Net: of roughly 45 platform capabilities, about 35 are implemented; the public site and README communicate about 6 of them, and `docs/comparison.md` describes PressJet against DocuSign in one sentence about "the PostgreSQL signing pilot" with sender and recipient screens.

## (4) Adapters and integrations

| Kind | What exists | Evidence | Where documented |
| --- | --- | --- | --- |
| DB, stateful signing | PostgreSQL only (loopback or Unix socket, no TLS in-process) | `srv/signing.rs:331-353`, `signing/schema.sql` | signing.md, cloud.md |
| DB, durable jobs/documents/batches | PostgreSQL only (same constraint) | `srv/server/jobs.rs:83-112` | durable-jobs.md |
| DB, tenancy | PostgreSQL only | `srv/tenancy/mod.rs` | guides/tenancy.md |
| DB, local console | SQLite | `services/local-console/app.py` | console README |
| DB, storage-neutral signing | **Recipes, not adapters**: Python snippets for PostgreSQL, MySQL, MongoDB in the doc, checked by `scripts/check-signing-recipes.py`; one runnable SQLite example | docs/signing-library.md:233-410, `examples/signing/own-database` | signing-library.md, signing-workflows.md; web/index.html ("PostgreSQL, MySQL or MongoDB") |
| DB proxies for Kubernetes | pgbouncer / cloud-sql-proxy / alloydb-auth-proxy sidecar pattern | Helm `jobs.external.proxy`, `kubernetes-scaled.yaml` | Helm README, guides/scaling.md |
| Object storage | S3-compatible (AWS S3, MinIO; own SigV4, presigned redirect), filesystem, PostgreSQL table | `srv/artifact/*.rs` | durable-jobs.md, server-configuration.md, self-hosting.md |
| Object storage for signing artifacts | None: signing PDFs and evidence live in PostgreSQL | `signing/schema.sql` | signing-api.md:269 |
| Vercel Blob, GCS, Azure Blob native | None (S3-compatible endpoints only) | | not claimed |
| Mail | SMTP via lettre (STARTTLS/implicit TLS, auth, private CA); `local` loopback sink mode | `signing/mail.rs` | cloud.md, signing.md |
| Mail provider APIs | None | | not claimed |
| Identity (panel) | Generic OIDC, Google, Microsoft presets, email magic link, TOTP | `signing/oidc.rs`, `http/mfa.rs` | cloud.md |
| Identity (signer) | Link, email OTP, external code, eID Easy | `http/cloud.rs:386-400` | cloud.md |
| Signing keys | PKCS#12 from env for the service seal | `srv/config.rs:374-401` | self-hosting.md |
| Remote signing | CSC `signHash` (service token + SAD, or hosted OAuth); eID Easy hosted and ID-card widget; signer-supplied detached RSA signature | `signing/certificate_providers.rs`, `http/personal.rs`, `http/hosted_signature.rs` | cloud.md |
| KMS / PKCS#11 / HSM for the server's own seal | Not wired into `pressjet serve` or the signing worker (PKCS#12 only); provider crates exist in `pressjet-pades` (Rust only, out of scope) | `srv/config.rs:374` | capabilities.md says "Rust only" (accurate) |
| Time-stamping / revocation | RFC 3161 TSA with optional Authorization header; OCSP/CRL host allowlist | `srv/config.rs:142-180` | server-configuration.md, pdf-signatures.md |
| Billing | Stripe Checkout, webhook, usage invoice drafts | `signing/billing.rs`, `invoicing.rs` | cloud.md |
| Webhooks out | Render jobs/batches; envelope events | `jobs/webhook.rs`, `signing/webhooks.rs` | durable-jobs.md, cloud.md |
| Metrics | Prometheus text, ServiceMonitor, KEDA trigger | `srv/metrics.rs`, Helm, `kubernetes-scaled.yaml` | self-hosting.md, guides/scaling.md |
| Deploy | Docker image, 7 Compose files, 2 Kubernetes manifests, Helm chart, Vercel (API and signing demo), systemd backup units | `deploy/` | self-hosting.md, scaling.md, cloud.md |
| Agents | MCP stdio, MCP Streamable HTTP, MCP Registry manifest, installer for Claude Code/Codex/Cursor, VS Code extension | `srv/mcp`, `server.json`, `web/install.sh`, `tools/vscode` | agents/README.md, web/get-started.md |

## (5) Overclaims (docs say X, code does not)

No material overclaim found in the audited surface. Minor ones:

1. "check `pressjet serve --help`" for the installed server's operations and limits (self-hosting.md:12, server-configuration.md:5): there is no serve-specific help; the generic help lists no settings (`srv/main.rs:235-242`).
2. self-hosting.md "Security model": "Nothing is read from disk while rendering; fonts are compiled in" — `PRESSJET_FONTS_DIR` loads operator fonts from disk at start (`srv/main.rs:152`). True at render time, misleading as written.
3. web/index.html "Signing state lives in your PostgreSQL, MySQL or MongoDB": true for the storage-neutral API through doc recipes; there are no shipped MySQL/MongoDB adapters, and the hosted signing service is PostgreSQL only.
4. signing-workflows.md lists "Verification | CMS v1 evidence (v3 for staged)" etc. Not checked against engine (out of scope).

## (6) Stale or contradictory statements

1. **"Pilot" vs production guidance.** signing.md: "Use synthetic contracts and a test certificate… the email worker uses a loopback SMTP test server." cloud.md (same service): SMTP relay, HTTPS origin, "Production rollout and recovery", backups, Part 11 controls.
2. **"Build from source" vs shipped image.** signing.md ("Build the current workspace with cargo build"), web/digital-signatures ("Build it from source"), web/beta.html ("runs from source") — but the Beta 9 image runs `pressjet signing serve|worker` (`deploy/vercel-signing-demo`), and self-hosting.md documents that demo.
3. **Feature tables understate the stateful service.** signing-workflows.md and signing-library.md: stateful = "Registry template", "Typed names and initials", "Decline or revoke", "up to 32 signers"; `/cloud/v1` does uploaded PDFs, drawn signatures, 11 field types, 128 recipients, 16 documents. capabilities.md: "up to 32 ordered recipients".
4. **Sign levels.** self-hosting.md "Signing": "`/v1/sign` adds a PAdES B-B signature"; code and server-configuration.md support B-T/B-LT/B-LTA via `PRESSJET_TSA_URL`.
5. **Two things called "signing API".** signing-api.md covers only the base routes; `http-api.md` sends `/v1/signing/*` readers to OpenAPI, which covers only the stateless ten; the Cloud spec is a third file. No page maps the three.
6. **Three things called "batch"/"template"/"webhook"** (render batches vs Cloud bulk send; render templates vs envelope templates; job webhooks vs envelope webhooks) with no disambiguation page.
7. **CHANGELOG `## Unreleased` is empty** while `main` contains the Cloud layer and docs describe "main"-only behaviour elsewhere.
8. **Release notes** summarise Beta 9 signing as "ordered signing with up to 32 participants"; no line about Cloud, tenancy GUI or Helm.
9. `capabilities.json` signing-pilot entry: `"openapi": []` and note "pilot routes are documented in the signing API guide", while `spec/cloud.openapi.yaml` exists and is unlisted.
10. docs/comparison.md positions PressJet against SignuDoc (listing its webhooks, embedded signing, access/email codes, verification page) and DocuSign without stating PressJet has the same items.
