# PressJet SDK and agent-tooling audit (branch `main`, read-only copy)

Scope: `sdks/{typescript,python,go,php,wasm}`, `crates/*/Cargo.toml` + crate READMEs, `crates/pressjet` facade surface, `skills/`, `plugins/claude-code`, `.claude-plugin/marketplace.json`, `server.json`, `examples/`, `docs/sdks.md`, `docs/sdk-design.md`, `docs/agents/`, `docs/guides/browser.md`, `docs/guides/rust.md`, `llms.txt`, `web/get-started.md`.
Method: source read plus grep counts over `docs/**/*.md` (excluding `product-delivery/`, `legal/`, `agents/plan.md`, `documentation-audit.md`, `roadmap.md`), `README.md`, `llms.txt`, `web/**/*.{html,md}`. Nothing was built or run. All paths are relative to the repo root. Registry state (what npm/PyPI/crates.io serve today) was not checked; only what the repo says.

Doc status legend (for the public site: `docs/` + `README.md` + `llms.txt` + `web/`):
- **DOCUMENTED**: explained with a usable example on a page that is in the site nav.
- **THIN**: named in passing, or only in `docs/sdk-design.md` (built but `not_in_nav`, `mkdocs.yml:93`), or only in a blog post.
- **MISSING**: no mention on the site. "README only" means it exists only in the SDK's own README (GitHub / registry page), which is not on pressjet.dev: `tools/docs/repository_links.py` rewrites those links to `github.com/.../blob/main/...`.

## 0. The three structural problems

1. **pressjet.dev has no SDK reference.** `docs/sdks.md` (the page `llms.txt:36` sends crawlers to) shows one call per language, `html()`, and nothing else (`docs/sdks.md:29-84`). Every method table lives in the SDK READMEs on GitHub. Site code samples for SDKs exist only in `quickstart.md`, `html.md`, `pdf-signatures.md:141-148`, `signing-library.md`, `guides/render-tickets.md`, `agents/templates.md`.
2. **Every package description says "PDF rendering service" / "renderer".** None mentions HTML-to-PDF, templates, merge, forms, PDF/A, PDF/UA, Factur-X, PAdES, e-signature envelopes, WASM or MCP. Keyword lists are 4-5 generic words. No package links to pressjet.dev except the `pressjet` crate and the Claude plugin.
3. **SDK READMEs lag the code.** Template rendering, render tickets, saved documents, batches, AcroForm `field` builders, Factur-X and associated files are implemented in all four HTTP SDKs and appear in no SDK README.

---

## Part A. Feature inventory

### A1. TypeScript / JavaScript (`sdks/typescript`, npm `pressjet`)

| Feature | Evidence | SDK README | Site docs |
| --- | --- | --- | --- |
| Entry points: `pressjet`, `pressjet/jsx-runtime`, `pressjet/jsx-dev-runtime`, `pressjet/template`, `pressjet/local`, `pressjet/templates/*.json`; ESM + CJS + types | `package.json:33-86` | Partly (`README.md:9-11`, 22, 73, 243) | THIN |
| Builders `document, page, view, text, image, barcode, svg, table, chart, pageNumber` | `src/index.ts:8-36`, `src/builders.ts:157-313` | Yes (`README.md:101-193`) | THIN (`docs/sdk-design.md:177-186` lists only 6; no site page shows builders) |
| Builder `field()` (AcroForm text / checkbox / radio widget) | `src/builders.ts:189-192`, `src/types.ts:611-626` | **No** | MISSING for SDK (format documented in `docs/document-format.md`) |
| JSX without React: `Document, Page, View, Text, Image, Barcode, Svg, Table, Chart, PageNumber`, fragments, function components | `src/components.ts:162-212`, `src/jsx-runtime.ts` | Yes, but component list omits `Table` and `Chart` (`README.md:274`) | THIN (`docs/migrations/react-pdf.md:16-18` only; "JSX" appears in 0 web pages) |
| Local render in Node, no server: `renderLocal`, `checkLocal`, `packagedBinary`; `binaryPath`, `PRESSJET_BINARY`, `timeoutMs`, `AbortSignal` | `src/local.ts:8-98` | `renderLocal` yes; `checkLocal` and `packagedBinary` **no** | THIN (`docs/sdk-design.md:31-37`, `docs/agents/templates.md:66-72`, 2 blog posts) |
| Platform renderer packages: `pressjet-linux-{x64,arm64}`, `pressjet-linux-{x64,arm64}-musl`, `pressjet-darwin-{x64,arm64}`; glibc 2.28 floor detection | `src/platform.ts:12-18`, `scripts/stage-renderer.mjs:36-54` | Yes (`README.md:34-59`) | DOCUMENTED (`docs/beta.md:57-68`) |
| Template helper `expandTemplate(template, data)`: v1 grammar, `["each",…]`, `["field",…]`, kinds document/page/view/text/image/barcode/chart, budgets (depth 32, 500k steps) | `src/template.ts:6-25, 704` | Yes (`README.md:65-95`) | DOCUMENTED (`docs/agents/templates.md`) |
| Bundled templates: **`dispatch-list`** (flowing label list), **`dispatch-slips`** (one A4 page per label), **`section-report`** (title, sections, paragraphs) | `templates/*.json`, `bin/pressjet-template.mjs:40` | **No** | DOCUMENTED (`docs/agents/templates.md:34-36, 113`; `docs/beta.md:67`) |
| CLI `pressjet-template check|render TEMPLATE DATA [OUT.pdf]` | `bin/pressjet-template.mjs` | **No** | DOCUMENTED (same pages) |
| CLI `pressjet` (launches the native binary, so `npx pressjet mcp`, `render`, `check`, `guide`, `redact`… all work from npm) | `bin/pressjet.mjs` | **No** | THIN (`docs/beta.md:65` shows `--version` only) |
| HTTP client `Pressjet`: `generate`, `html`, `htmlMultipart`, `preview`, `check`, `checkHtml`, `verify`, `draw`, `merge`, `overlay`, `rasterize`, `sign`, `validateSignatures`, `encrypt`, `info`, `health` | `src/client.ts:235-483` | Yes (table `README.md:212-226` omits `htmlMultipart`, `validateSignatures`, `encrypt`; they are in later sections) | THIN (`docs/sdk-design.md:63-77`; table there omits `verify`, `validateSignatures`, `encrypt`) |
| `renderTemplate(id, data)` (server template registry) | `src/client.ts:412-415` | **No** | MISSING (0 hits for the method in docs/web; only the raw route in `docs/templates.md:18`) |
| Render tickets: `createTicket`, `renderWithTicket`, `ticketUrl`; operations generate/html/preview/check/template-render/job-pdf; single-use, link, origin | `src/client.ts:421-465`, `src/tickets.ts` | **No** | DOCUMENTED (`docs/guides/render-tickets.md:51-184`) |
| Saved documents `pressjet.documents`: `generate`, `html`, `renderTemplate` (store), `get`, `pdf` (follows presigned redirect), `delete`, `list`; metadata; auto `Idempotency-Key` | `src/documents.ts:100-216` | **No** | THIN (`docs/sdk-design.md:118-143` only; `docs/http-api.md:39-66` documents routes, not SDK) |
| Batches `pressjet.batches`: `render(templateId, records≤10000, {output: files|merged, idempotencyKey, webhook})`, `get` | `src/batches.ts:147-197` | **No** | THIN (`docs/sdk-design.md:145-160`; routes in `docs/durable-jobs.md:52-68`) |
| Stateless e-signature envelopes `pressjet.signing`: `prepareTemplate`, `preparePdf`, `open`, `view`, `decide`, `revoke`, `seal`, `void`, `voidCopy`, `effects`, `verify` | `src/signing.ts:151-269` | Yes (`README.md:414-461`) | DOCUMENTED (`docs/signing-library.md`) |
| PAdES options on `sign`: level B-B…B-LTA, certify 1-3, field, visible, lock (FieldMDP), digest, rsaPadding, location | `src/types.ts:1373-1403` | Partly (example only; table row still says "PAdES B-B", `README.md:224`) | DOCUMENTED (`docs/pdf-signatures.md:146`) |
| AES-256 `encrypt` with 8 permissions | `src/types.ts:1452-1463` | Yes (`README.md:404-408`) | DOCUMENTED (`docs/pdf-signatures.md:146`) |
| PDF/A-2b/3b/4/4f, PDF/UA-1/2 via `conformance` / `profile` | `src/types.ts:69` | Yes | DOCUMENTED (`docs/standards.md`) |
| Factur-X `facturX`, `associatedFiles` on document and HTML | `src/types.ts:71-77, 368, 375, 1488-1489` | **No** | DOCUMENTED for HTTP (`docs/html.md:190-207`), not per SDK |
| `hyphenationExceptions` | `src/types.ts:370-374` | **No** | THIN (2 doc files) |
| Verification codes (document `verification`, `verify()`) | `src/client.ts:305-315` | Yes (`README.md:350-390`) | DOCUMENTED (`docs/verification.md`) |
| Request fonts (`fonts` on generate/preview/check/overlay/html) | `src/client.ts:88-91` | Yes | DOCUMENTED (`docs/guides/resources.md`) |
| Typed errors `PressjetError`, `PressjetConnectionError`, `PressjetTimeoutError`, `PressjetResponseTooLargeError`; `ErrorCode` (56 codes), `DiagnosticCode` (27 codes) | `src/errors.ts`, `src/types.ts:898-957` | Yes (`README.md:463-497`) | THIN (`docs/sdk-design.md:162-175`; class names appear on 0 nav pages) |
| Retries (429/502/503/504, `Retry-After`, backoff, jitter), whole-call timeout, `maxResponseBytes`, per-call `{timeoutMs, headers, signal}`, custom `fetch` | `src/client.ts:61-79`, `src/http.ts` | Yes (`README.md:494-509`) | THIN (`docs/sdk-design.md:43-59`; "retry" appears in 0 web pages) |
| Runtimes: Node 22+, Deno, Bun, browsers, edge (fetch only); publishable `pj_pk_` keys | `src/runtime.ts` | Yes (`README.md:10, 290-312`) | THIN (`docs/sdk-design.md:25`) |
| `inspectionPointer` + `Inspection*` types | `src/inspection.ts`, `src/types.ts:1051-1296` | **No** | THIN (`docs/layout-report.md:157`) |
| Examples: `examples/invoice.mjs`, `examples/invoice.tsx` | — | Yes | — |
| Streaming responses | none found | — | — |
| Jobs client (`/v1/jobs`, `/v1/templates/{id}/jobs`, `/v1/jobs/usage`) | **not implemented** (routes in `spec/openapi.yaml:1034-1112`) | — | — |
| Framework examples (Next.js, Express, etc.) | **none in repo** | — | — |

### A2. Python (`sdks/python`, PyPI `pressjet`)

| Feature | Evidence | SDK README | Site docs |
| --- | --- | --- | --- |
| Builders `document, page, view, text, image, barcode, svg, table, chart, page_number` | `src/pressjet/_builders.py:82-460` | Yes (`README.md:57-141`) | THIN |
| `field(kind="text"|"checkbox", …)` | `_builders.py:149-168` | **No** | MISSING |
| `document(factur_x=, associated_files=, hyphenation_exceptions=)` | `_builders.py:87-92` | **No** (signature at `README.md:65` omits all three) | MISSING per SDK |
| `Client` and `AsyncClient` (asyncio via `to_thread`), same methods | `_client.py:583, 951` | Yes (`README.md:217-237`) | THIN (`docs/capabilities.md:61`, `docs/signing-library.md:36`) |
| Methods: `generate, html, html_multipart, preview, check, check_html, verify, draw, merge, overlay, rasterize, sign, validate_signatures, encrypt, info, health` | `_client.py:640-934` | Yes (split across table and later sections) | THIN |
| `render_template(id, data)` | `_client.py:655` | **No** | MISSING |
| `create_ticket(...)` (no `render_with_ticket` / `ticket_url`) | `_client.py:881` | **No** | THIN (`docs/guides/render-tickets.md:74`, one line) |
| `client.documents` / `AsyncDocuments`: generate, html, render_template, get, pdf, delete, list | `_documents.py:220-381` | **No** | THIN (sdk-design only) |
| `client.batches` / `AsyncBatches`: render, get | `_batches.py:213-273` | **No** | THIN (sdk-design only) |
| `client.signing` / `AsyncSigning`: 11 methods | `_signing.py:169-565` | Yes (`README.md:263-339`) | DOCUMENTED |
| Errors `PressjetError, APIError, PressjetConnectionError, PressjetTimeoutError, ResponseTooLargeError`; `ErrorCode`, `DiagnosticCode` enums; `Check.errors` | `_errors.py`, `_client.py:154, 305` | Yes | THIN |
| Retries, timeout, `max_response_bytes`, per-call `timeout`/`headers`, proxy env vars, zero dependencies, `py.typed` | `_transport.py` | Yes (`README.md:368-391`) | THIN |
| Platform wheels (manylinux_2_28, musllinux_1_2, macosx_12_0) install the `pressjet` CLI, hence `pressjet mcp` | `scripts/package-python-wheel.py` | **No** (README install line is the universal wheel only, `README.md:19`) | DOCUMENTED (`docs/beta.md:70-82`) |
| Examples: `examples/invoice.py`, `examples/signatures.py` (`signature_field`, `signature_section`, `draft_watermark` are example helpers, not package API) | `examples/signatures.py:20-44` | Yes (`README.md:47-55`) | MISSING |
| Local render / template expansion in-process | **not implemented** | — | — |

### A3. Go (`sdks/go`, module `github.com/tonysantana1492/pressjet/sdks/go`)

| Feature | Evidence | SDK README | Site docs |
| --- | --- | --- | --- |
| Builders `Document, Page, View, Text, Image, Barcode, SVG, Table, Chart, PageNumber`; typed `Style`, `Pt/Num/Pct/Len`, `Weight`, `Bool`, `Float`, `PDF417Level` | `builders.go:626-800`, `style.go` | Yes (`README.md:101-190`) | THIN |
| `Field(FieldProps)` | `builders.go:430-440, 650` | **No** | MISSING |
| `DocumentProps.FacturX`, `AssociatedFiles`, `HyphenationExceptions` | `builders.go:442-459` | **No** | MISSING per SDK |
| Client methods `Generate, HTML, HTMLMultipart, Preview, Check, CheckHTML, Verify, Draw, Merge, Overlay, Rasterize, Sign, ValidateSignatures, Encrypt, Info, Health` | `client.go:454-850`, `signatures.go:85, 130` | Yes (`README.md:47-61`) | THIN |
| `RenderTemplate` | `client.go:820` | **No** | MISSING |
| `CreateTicket` (comment at `tickets.go:9-10` omits `job-pdf`, though `Job` field exists) | `tickets.go:57` | **No** | THIN |
| `Documents()`: Generate, HTML, RenderTemplate, Get, PDF, Delete, List | `documents.go:56-189` | **No** | THIN (sdk-design only) |
| `Batches()`: Render, Get; `Batch.Done()` | `batches.go:56-134` | **No** | THIN (sdk-design only) |
| `Signing()`: 11 methods + `VerifySeal`; opaque `Envelope/Revision/Event` with typed accessors | `signing.go:403-605` | Yes (`README.md:205-258`) | DOCUMENTED |
| Flow types, `FlowImageBytes` | `flow.go` | Yes | THIN |
| Options `WithAPIKey, WithBaseURL, WithTimeout, WithMaxRetries, WithMaxResponseBytes, WithHeader, WithHTTPClient`; `WithFonts`; `ContextWithHeaders`; context deadlines | `client.go:62-99, 143, 430` | Yes (`README.md:286-296`) | THIN |
| Errors `*Error`, `ConnectionError`, `TimeoutError`, `ErrorCode`, `HTTPCode`, `IsRetryable`, `Error.Retryable()`, `errors.Is` support | `errors.go` | Yes | THIN |
| Examples `examples/invoice/main.go`, 7 testable `Example*` funcs | `example_test.go:14-92` | Yes | — |

### A4. PHP (`sdks/php`, Composer `pressjet/pressjet`)

| Feature | Evidence | SDK README | Site docs |
| --- | --- | --- | --- |
| Builder functions `document, page, view, text, image, barcode, svg, table, chart, pageNumber` with PHPStan array shapes | `src/functions.php:58-1299` | Yes (`README.md:40-195`) | THIN |
| `field()` with the full kind set: text, multiline, checkbox, radio, dropdown, listbox, signature; options, tabIndex, appearance | `src/functions.php:163-194` | **No** | MISSING |
| `Client`: `generate, html, htmlMultipart, preview, check, checkHtml, verify, draw, merge, overlay, rasterize, sign, validateSignatures, encrypt, info, health` | `src/Client.php:172-684` | Yes | THIN (`docs/migrations/dompdf.md`) |
| `renderTemplate` | `src/Client.php:182` | **No** | MISSING |
| `createTicket` | `src/Client.php:639` | **No** | THIN |
| `documents()`: generate, html, renderTemplate, get, pdf, delete, list | `src/Documents.php:71-160` | **No** | THIN (sdk-design only) |
| `batches()`: render, get | `src/Batches.php:76-132` | **No** | THIN (sdk-design only) |
| `signing()`: 11 methods | `src/Signing.php:157-431` | Yes (`README.md:351-412`) | DOCUMENTED |
| `Flow` builder class (`Flow::text`, `Flow::pageBreak`) | `src/Flow.php` | Yes (`README.md:274`) | THIN |
| Pluggable `Http\Transport` interface, default `CurlTransport` | `src/Http/Transport.php`, `src/Client.php:138` | Yes (`README.md:330-337`) | MISSING |
| `RequestOptions(timeout, headers)` per call | `src/RequestOptions.php` | Yes | MISSING |
| Exceptions `PressjetException, ApiException (is(), errorCodeEnum(), extensions()), ConnectionException, TimeoutException, ResponseTooLargeException, UnexpectedResponseException`; `ErrorCode`, `DiagnosticCode` enums | `src/Exception/*`, `src/ErrorCode.php` | Yes | THIN |
| Example `examples/invoice.php` | — | Yes | — |
| Packagist install | README says path repository from a release ZIP (`README.md:14`) | — | `docs/beta.md:97-105` |

### A5. WASM (`sdks/wasm`, npm `@pressjet/wasm`)

| Feature | Evidence | SDK README | Site docs |
| --- | --- | --- | --- |
| `createRenderer(module, {maxInputBytes})`; reusable WASI instance; 4 MiB input cap | `renderer.js:31-35` | Yes (`maxInputBytes` not named) | DOCUMENTED (`docs/guides/browser.md:9-14`) |
| `renderHtml(html, {stylesheets, images, fonts, fontFamily, lang, profile, conformance, created, facturX, inspect, pages})` | `renderer.js:200-205`, `index.d.ts:3-18` | Partly (options not tabulated; `facturX`, `profile`, `fonts` unlisted) | DOCUMENTED (render only) |
| `renderDocument(layout, {inspect, pages})` (native JSON tree) | `renderer.js:196-199` | Named in the inspect section only; no example | THIN (1 doc file) |
| Layout inspection (`inspect: true`, page range, `inspectionPointer`) | `renderer.js:117-127`, `index.d.ts:299-330` | Yes (`README.md:40-80`) | DOCUMENTED (`docs/layout-report.md`) |
| `mergePdfs(pdfs)` and `inspectMergeInput(pdf)` (page count, hasForm); 16 MiB / 200 docs | `renderer.js:146-158` | Yes (`README.md:82-91`) | **MISSING** (0 hits for either name in docs; `docs/guides/browser.md:47` says "PDF mutation belong[s] to the server or native surfaces") |
| `assemblePages(pdfs, [{document, page, turns}])`: reorder, extract, duplicate, rotate pages | `renderer.js:159-182` | Yes (`README.md:93-99`) | **MISSING** (not in `docs/capabilities.md` either) |
| `visualRedaction(pdf, rectangles|null)` (optional `visual-redaction` reactor build) | `renderer.js:183-195`, `crates/pressjet-wasm/Cargo.toml:16` | Yes (`README.md:153-160`) | THIN (`docs/guides/redaction.md:20`; capability matrix lists redaction as "CLI, Rust" only, `docs/capabilities.md:30`) |
| Framework adapters `renderPdf` from `@pressjet/wasm/react`, `/preact`, `/vue`, `/svelte` | `frameworks/*.js`, `package.json:27-42` | Yes (`README.md:101-118`) | DOCUMENTED for React (`docs/guides/browser.md:28-38`); Preact/Vue/Svelte named, no import path or example (0 hits for `@pressjet/wasm/preact|vue|svelte`) |
| react-pdf adapter `@pressjet/wasm/react-pdf`: `renderPdf`, `toDocument` (Document, Page, View, Text, Link, Image) | `frameworks/react-pdf.js:83-95` | `renderPdf` yes; `toDocument` **no** | DOCUMENTED (`docs/migrations/react-pdf.md`); `toDocument` MISSING |
| `@pressjet/wasm/preview`: `mountPreview(container, render, {onResult})` live iframe + download link | `preview.js`, `package.json:43-46` | **No** (only a `cp preview.js` line in `examples/README.md:12`) | **MISSING** |
| `@pressjet/wasm/engine.wasm` export for edge bundlers | `package.json:26` | Yes | DOCUMENTED |
| Examples: `examples/edge.mjs`, `examples/worker.mjs`, `examples/index.html`, `examples/print.css` | — | Linked | DOCUMENTED |
| Signing, encrypt, rasterize, overlay, forms fill, verification codes | **not implemented in WASM** | — | — |

### A6. Rust facade (`crates/pressjet`)

| Feature | Evidence | Crate README | Site docs |
| --- | --- | --- | --- |
| `Renderer::new(Limits)`, `with_maximum_input_bytes`, `limits`, `with_redaction_options` | `src/lib.rs:141-170` | Partly | DOCUMENTED (`docs/guides/rust.md:27-43`) |
| `add_image`, `add_font` | `lib.rs:172-200` | Yes | DOCUMENTED |
| `render_document` (native JSON), `render_html` (`Html`, `Accessibility`), `render_template` | `lib.rs:203-250` | `render_template` **no** | `render_template` MISSING in `guides/rust.md` |
| `merge`, `overlay` | `lib.rs:251-272` | One line | DOCUMENTED (one line each) |
| Forms: `form_values`, `fill_form`, `flatten_form` | `lib.rs:275-290` | One clause ("form edits") | DOCUMENTED (`guides/rust.md:34-35`) |
| Redaction: `plan_redaction`, `preview_redaction`, `apply_redaction`, `RedactionPlanKey` | `lib.rs:340-357` | One clause | DOCUMENTED (`guides/redaction.md`) |
| Sequential approvals: `start_approvals`, `approve`, `ApprovalChain` | `lib.rs:359-384` | No | DOCUMENTED (`guides/rust.md:48-56`) |
| `sign(pdf, Signature, &Signer)` | `lib.rs:388` | One clause | THIN |
| `pressjet::signing` module + `prepare_signing_template`, `prepare_signing_pdf`, `seal_envelope`, `void_copy` | `lib.rs:24-26, 291-338` | Yes | DOCUMENTED |
| No `check`, `preview`, `rasterize`, `encrypt`, `validate` on the facade | — | — | — |

### A7. Agent tooling

| Feature | Evidence | Docs status |
| --- | --- | --- |
| Agent Skill `pressjet-pdf` (identical copy in the plugin) | `skills/pressjet-pdf/SKILL.md`, `plugins/claude-code/skills/pressjet-pdf/SKILL.md` | DOCUMENTED (`docs/agents/README.md:107-109`, `llms.txt:20`) |
| Claude Code plugin + marketplace (`/plugin install pressjet --marketplace tonysantana1492/pressjet`) | `plugins/claude-code/.claude-plugin/plugin.json`, `.claude-plugin/marketplace.json` | DOCUMENTED (`web/get-started.md:33`, `web/index.html:787`); not in `docs/agents/README.md` as a command |
| MCP stdio (`pressjet mcp --workspace`) and Streamable HTTP (`/mcp`) | `crates/pressjet-server/src/main.rs:111`, `spec/openapi.yaml:49` | DOCUMENTED (`docs/agents/README.md:26-97`) |
| MCP tools: `check_document`, `render_document`, `preview_pages`, `merge_pdfs`, `sign_pdf`, `authoring_guide` | `crates/pressjet-server/src/mcp/` | DOCUMENTED (`docs/agents/README.md:43-60`) |
| MCP registry manifest `dev.pressjet/pressjet` (npm + PyPI, arg `mcp`) | `server.json` | THIN (`docs/release-notes.md:16`) |
| CLI: `render` (operations generate/preview/draw/merge/overlay/rasterize/check/encrypt/validate-signatures), `check`, `inspect`, `template check|render`, `dev`, `redact plan|preview|apply|batch`, `form flatten`, `compile`, `guide`, `keys`, `verify`, `signatures validate|extend` | `crates/pressjet-server/src/main.rs:78-128` | Each documented somewhere in `docs/`; no single CLI reference page; 0 mentions in `llms.txt` |
| `install.sh` wires CLI + MCP + skill into Claude Code, Codex, Cursor | `web/install.sh`, `llms.txt:17` | DOCUMENTED |

### A8. Parity matrix

Y = implemented, n = not implemented, (p) = partial. Last column is the site doc status.

| Feature | TS | Python | Go | PHP | WASM | Rust facade | Site docs |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Native JSON document render | Y (HTTP + local) | Y (HTTP) | Y (HTTP) | Y (HTTP) | Y in-process | Y in-process | DOCUMENTED |
| HTML + print CSS render | Y (HTTP only; not `renderLocal`) | Y | Y | Y | Y | Y | DOCUMENTED |
| HTML multipart binary images | Y | Y | Y | Y | n | n | THIN |
| Typed builders | Y | Y | Y | Y | n | n | THIN |
| JSX authoring | Y | n | n | n | via React/Preact adapters | n | THIN |
| AcroForm field builder | Y (text, checkbox, radio) | Y (text, checkbox) | Y (free `Kind`) | Y (all 7 kinds) | via JSON/HTML | via JSON/HTML | MISSING per SDK |
| Form read / fill / flatten | n | n | n | n | n | Y | DOCUMENTED (Rust, CLI) |
| Table / chart / barcode / SVG nodes | Y | Y | Y | Y | via JSON | via JSON | DOCUMENTED (format) |
| Local template expansion | Y (`expandTemplate`) | n | n | n | n | Y (`render_template`) | DOCUMENTED (TS), MISSING (Rust) |
| Bundled starter templates + template CLI | Y (3) | n | n | n | n | n (native `pressjet template`) | DOCUMENTED |
| Server template render | Y | Y | Y | Y | n | n | MISSING |
| Layout check | Y (HTTP + local) | Y | Y | Y | (p) diagnostics + inspect | n | DOCUMENTED |
| Layout inspection | types + pointer only | n | n | n | Y | n (CLI `inspect`) | DOCUMENTED |
| Preview (PDF + PNG) / rasterize | Y | Y | Y | Y | n | n | THIN |
| Merge | Y | Y | Y | Y | Y | Y | DOCUMENTED (HTTP), MISSING (WASM) |
| Page assemble / rotate / duplicate | n | n | n | n | Y | n | MISSING |
| Overlay / stamp / watermark | Y | Y | Y | Y | n | Y | DOCUMENTED |
| Flow draw + append PDFs | Y | Y | Y | Y (`Flow` class) | n | n | THIN |
| PAdES sign (B-B…B-LTA, certify, visible, lock) | Y | Y | Y | Y | n | (p) basic `sign` + approvals | DOCUMENTED |
| Signature validation | Y | Y | Y | Y | n | n | DOCUMENTED |
| AES-256 encrypt | Y | Y | Y | Y | n | n | DOCUMENTED |
| Verification codes + verify | Y | Y | Y | Y | n | n | DOCUMENTED |
| Redaction | n | n | n | n | (p) visual, optional build | Y plan/preview/apply | DOCUMENTED (Rust/CLI), THIN (WASM) |
| PDF/A, PDF/UA conformance | Y | Y | Y | Y | Y | (p) `Accessibility` on HTML | DOCUMENTED |
| Factur-X, associated files | Y | Y | Y | Y | Y (`facturX`) | via JSON | DOCUMENTED (HTTP), MISSING per SDK |
| E-signature envelopes (own database) | Y | Y (+async) | Y (+`VerifySeal`) | Y | n | Y | DOCUMENTED |
| Saved documents | Y | Y (+async) | Y | Y | n | n | THIN |
| Batches | Y | Y (+async) | Y | Y | n | n | THIN |
| Durable jobs | n | n | n | n | n | n | DOCUMENTED (HTTP only) |
| Render tickets: create | Y | Y | Y | Y | n | n | DOCUMENTED |
| Render tickets: redeem / URL | Y | n | n | n | n | n | DOCUMENTED |
| Async client | Y (promises) | Y (`AsyncClient`) | context | n | Y | n | THIN |
| Retries, timeouts, size limit | Y | Y | Y | Y | n/a | limits | THIN |
| Typed errors + code enums | Y | Y | Y | Y | n (plain `Error`) | Y (`Error`, `ErrorKind`) | THIN |
| Custom HTTP transport | Y (`fetch`) | n (proxy env) | Y (`WithHTTPClient`) | Y (`Transport`) | n/a | n/a | MISSING |
| Framework adapters | n | n | n | n | React, Preact, Vue, Svelte, react-pdf | n | DOCUMENTED (React), THIN (others) |
| Live preview widget | n | n | n | n | Y (`mountPreview`) | n | MISSING |
| Edge / browser runtime | Y (HTTP client) | n | n | n | Y | wasm32-wasip1 target | DOCUMENTED |
| CLI shipped in package | Y (`pressjet`, `pressjet-template`) | Y (platform wheels) | n | n | n | n | DOCUMENTED |
| MCP server reachable from package | Y (`npx pressjet mcp`) | Y (platform wheel) | n | n | n | n | THIN |
| Streaming | n | n | n | n | n | n | — |
| Next.js / Express / Django / Laravel examples | n | n | n | n | n | n | — |

---

## Part B. Metadata audit

### B1. npm `pressjet` (`sdks/typescript/package.json`)

- name `pressjet`; `mcpName: dev.pressjet/pressjet`; version `0.1.0-beta.9`
- description: "Official TypeScript and JavaScript SDK for Pressjet, the open PDF rendering service." (`:5`)
- keywords: `pdf, pdf-generation, jsx, render, pressjet` (`:14-20`)
- homepage: `https://github.com/tonysantana1492/pressjet/tree/main/sdks/typescript#readme` (`:12`); repository GitHub; no docs URL
- README opening: "**Beta 9** · Install this SDK from the versioned GitHub release … The official TypeScript and JavaScript SDK for Pressjet, the open PDF rendering service. Build documents with plain functions or JSX, and render, preview, merge, rasterize and sign PDFs on a Pressjet server." then `npm install "$release/pressjet-0.1.0-beta.9.tgz"` (`README.md:1-18`)

Verdict: weak. Says nothing about HTML-to-PDF, local rendering without a server, templates, the two CLIs, MCP, PAdES levels, e-signature envelopes, PDF/A, Factur-X. "on a Pressjet server" in the first paragraph contradicts the local renderer described 15 lines later. Install-from-tarball as the first instruction reads as "not on npm". Five links in the README are relative (`../../docs/...`) and break on npmjs.com.

Proposed description: "Generate PDFs from JSON, JSX or HTML in Node.js, locally or over HTTP. Templates, merge, overlay, rasterize, PDF/A and PDF/UA, Factur-X, PAdES signing and e-signature workflows. Includes the pressjet CLI and MCP server."
Proposed keywords: `pdf, pdf-generation, html-to-pdf, pdf-templates, jsx, invoice, report, pdf-merge, pdf-a, pdf-ua, accessibility, factur-x, zugferd, pades, digital-signature, esignature, e-signature, pdf-forms, acroform, barcode, qr-code, charts, mcp, mcp-server, ai-agents, cli, typescript, nodejs, pressjet`
Proposed homepage: `https://pressjet.dev/docs/sdks/`.

### B2. npm platform packages (`sdks/typescript/scripts/stage-renderer.mjs:36-66`)

- names: `pressjet-linux-x64`, `pressjet-linux-arm64`, `pressjet-linux-x64-musl`, `pressjet-linux-arm64-musl`, `pressjet-darwin-x64`, `pressjet-darwin-arm64`
- descriptions: "Native Pressjet PDF renderer for Linux ${arch} with glibc 2.28 or later" / "Static native Pressjet PDF renderer for Linux ${arch} (musl, Alpine and older glibc)" / "Native Pressjet PDF renderer for macOS 12 or later on Apple silicon|Intel"
- keywords: none; homepage: none; README: none staged (only LICENSE, NOTICE, third-party notices); repository has no `directory`

Verdict: a registry page with no README, no homepage and no keywords. The binary is the full CLI (render, check, redact, forms, signatures, MCP), not only a renderer.

Proposed description: "Pressjet native binary for <platform>: PDF renderer, CLI and MCP server. Installed automatically by the `pressjet` package."
Proposed: add `homepage: https://pressjet.dev`, keywords `pressjet, pdf, pdf-generation, html-to-pdf, cli, mcp-server, native-binary`, and a 10-line README pointing to `pressjet` and pressjet.dev.

### B3. npm `@pressjet/wasm` (`sdks/wasm/package.json`)

- description: "In-process Pressjet renderer for browsers and edge workers, with framework adapters." (`:5`)
- keywords: **none**; homepage: **none**; bugs: none; repository GitHub
- license: "SEE LICENSE IN dist/licenses/engine.md"
- README opening: "# Pressjet for browsers and edge workers. This ESM package runs the Pressjet Rust renderer inside the application. It accepts a native document tree or HTML with print CSS. …" then "Choose the `pressjet-wasm-*.tgz` asset from GitHub Releases" and `cargo build` instructions (`README.md:1-13`)

Verdict: the word "PDF" is absent from the description. No keywords at all. The README leads with a build-from-source recipe and has a "Publish a tagged package" maintainer section (`README.md:141-151`) on the public page. Merge, page assembly, redaction, inspection, react-pdf compatibility and the preview widget are not in the description.

Proposed description: "HTML-to-PDF and JSON-to-PDF in the browser, Node.js and edge workers with WebAssembly. No server, no headless Chrome. React, Preact, Vue, Svelte and react-pdf adapters, PDF merge and page assembly, PDF/A and PDF/UA, Factur-X."
Proposed keywords: `pdf, pdf-generation, html-to-pdf, wasm, webassembly, browser, edge, cloudflare-workers, client-side-pdf, react, preact, vue, svelte, react-pdf, pdf-merge, pdf-a, pdf-ua, factur-x, invoice, redaction, pressjet`
Proposed homepage: `https://pressjet.dev/docs/guides/browser/`.

### B4. PyPI `pressjet` (`sdks/python/pyproject.toml`)

- description: "Official Python SDK for Pressjet, an open PDF rendering service." (`:8`)
- keywords: `pdf, pdf-generation, rendering, pressjet` (`:14`)
- classifiers: Development Status 4 - Beta; Intended Audience Developers; OS Independent; Python 3.11-3.15; `Topic :: Printing`; `Typing :: Typed` (`:15-28`)
- URLs: Homepage `github.com/tonysantana1492/pressjet`; Source GitHub; Documentation `github.com/.../blob/main/docs/sdk-design.md` (`:39-42`)
- README opening: "# Pressjet for Python … **Beta 9** · Install this SDK from the versioned GitHub release. The official Python SDK for Pressjet, an open PDF rendering service. Build a document tree with plain functions and render it to PDF, preview it as images, draw flows, merge, rasterize and sign PDFs." then `pip install https://github.com/.../pressjet-0.1.0b9-py3-none-any.whl` (`README.md:1-20`)

Verdict: weak. No HTML-to-PDF, async, e-signature, PDF/A, CLI or MCP in the description, though the platform wheels ship the CLI and are the registered MCP package (`server.json:27-39`). The Documentation URL points at an internal design contract, not a guide. Only one topic classifier. The README tells readers to install from a GitHub URL although `docs/release-notes.md:13` says `pip install pressjet==0.1.0b9` works.

Proposed description: "Generate PDFs from HTML or JSON in Python with sync and asyncio clients. Templates, merge, overlay, rasterize, PDF/A and PDF/UA, Factur-X, PAdES signing and e-signature workflows. Platform wheels include the pressjet CLI and MCP server."
Proposed keywords: `pdf, pdf-generation, html-to-pdf, pdf-templates, invoice, report, pdf-merge, pdf-a, pdf-ua, factur-x, zugferd, pades, digital-signature, esignature, asyncio, mcp, mcp-server, cli, pressjet`
Proposed classifiers to add: `Topic :: Office/Business`, `Topic :: Text Processing :: Markup :: HTML`, `Topic :: Multimedia :: Graphics :: Graphics Conversion`, `Topic :: Security :: Cryptography`, `Topic :: Software Development :: Libraries :: Python Modules`, `Framework :: AsyncIO`, `Environment :: Console`.
Proposed URLs: Homepage `https://pressjet.dev`, Documentation `https://pressjet.dev/docs/sdks/`, plus `Changelog` and `Issues`.

### B5. Go module (`sdks/go/go.mod`, `sdks/go/doc.go`)

- module `github.com/tonysantana1492/pressjet/sdks/go`; go 1.26
- pkg.go.dev synopsis (`doc.go:1`): "Package pressjet is the official Go SDK for Pressjet, an open PDF rendering service." Body lists builders `Document, Page, View, Text, Image, Barcode, Table, Chart, PageNumber` and "a Client" (`doc.go:3-13`)
- README opening: "# Pressjet Go SDK … The official Go client for Pressjet, an open PDF rendering service. Build a document tree with typed builders, send it to a Pressjet server, and get PDF bytes back. Standard library only; Go 1.26 or newer." (`README.md:1-13`)

Verdict: the package doc omits `SVG` and `Field` builders and every client group (HTML, signing, documents, batches, tickets, signatures, encrypt). Go has no keyword field, so the synopsis and first README paragraph carry all discovery.

Proposed synopsis: "Package pressjet generates PDFs from HTML or a typed document tree through a Pressjet server, and merges, overlays, rasterizes, encrypts and signs them (PAdES B-B to B-LTA), with PDF/A, PDF/UA and Factur-X output, stored documents, batches and e-signature envelopes."
Add a "Documentation: https://pressjet.dev/docs/sdks/" line to `doc.go`.

### B6. Composer `pressjet/pressjet` (`sdks/php/composer.json`)

- description: "Official PHP SDK for Pressjet, the open PDF rendering service: document builders and an HTTP client." (`:3`)
- keywords: `pdf, pressjet, pdf-generation, rendering, sdk` (`:6`)
- homepage: `https://github.com/tonysantana1492/pressjet` (`:7`); support: issues + source on GitHub; no `docs`
- README opening: "# Pressjet for PHP … The official PHP SDK for Pressjet, the open PDF rendering service. It gives you builders for document trees and a client for the Pressjet HTTP API." Install section: "Use the Composer path-repository instructions … with the PHP SDK archive." (`README.md:1-14`)

Verdict: weak, and the install section signals "not on Packagist". No HTML-to-PDF or Dompdf-migration wording, although `docs/migrations/dompdf.md` exists. All 14 doc links in the README are relative and break on packagist.org.

Proposed description: "Generate PDFs from HTML or JSON in PHP through a Pressjet server: templates, merge, overlay, PDF/A and PDF/UA, Factur-X, AcroForm fields, PAdES signing and e-signature workflows. A Dompdf and wkhtmltopdf alternative."
Proposed keywords: `pdf, pdf-generation, html-to-pdf, html2pdf, pdf-templates, invoice, pdf-merge, pdf-a, pdf-ua, factur-x, zugferd, pades, digital-signature, esignature, acroform, dompdf-alternative, laravel, symfony, pressjet`
Proposed: `homepage: https://pressjet.dev`, `support.docs: https://pressjet.dev/docs/sdks/`.

### B7. Crates

Workspace defaults (`Cargo.toml:5-14`): keywords `pdf, layout, flexbox, render, document`; categories `rendering, text-processing`; repository GitHub; `license-file`; `publish = false`.

| Crate | description | keywords / categories | homepage / documentation | readme |
| --- | --- | --- | --- | --- |
| `pressjet` | "In-process Rust SDK for rendering HTML, creating accessible PDF forms, and editing PDFs." (`crates/pressjet/Cargo.toml:3`) | workspace | `https://pressjet.dev` / `https://pressjet.dev/docs/guides/rust/` | own |
| `pressjet-engine` | "Pressjet's PDF engine: flexbox layout, pagination, flow drawing, rasterization, merging and PAdES signing." (`:3`) | workspace | none | own |
| `pressjet-html` | "Compiles print HTML and CSS into Pressjet's native document tree, so HTML renders with the same engine as JSON." (`:3`) | workspace | none | `../../README.md` (root) |
| `pressjet-pades` | "Pressjet's PDF signature engine: PAdES B-B to B-LTA, CMS, RFC 3161, OCSP/CRL, validation and pluggable signing providers." (`:3`) | `pdf, pades, signature, cms, x509` / `cryptography, text-processing` | none | own |
| `pressjet-server` | "The Pressjet server: PDF rendering over HTTP with API keys, rate limits and isolated worker processes." (`:3`) | workspace | none | `../../README.md` |
| `pressjet-wasm` | "WASI reactor used by the PressJet browser SDK and playground" (`:3`) | none (not inherited) | none | none; no `repository`, no `authors` |

README openings: `pressjet`: "Use one renderer in-process for print HTML and CSS, tagged PDFs, forms, signing, merging, and reviewed redaction. … No server or browser runtime is required." (`crates/pressjet/README.md:1-5`). `pressjet-engine`: "The rendering engine behind Pressjet: documents described as a tree of pages, views, text and images, laid out with flexbox, paginated and written as PDF. It also draws flowing text, rasterizes, merges and signs PDFs." (`:1-9`). `pressjet-pades`: "The PDF signature core of Pressjet: PAdES B-B, B-T, B-LT and B-LTA signing (ETSI EN 319 142-1), validation shaped after ETSI EN 319 102-1, and pluggable signing providers." (`:1-5`).

Verdict:
- `pressjet`: best of the set, the only package with pressjet.dev links. Description omits JSON documents, templates, merge, overlay, redaction, signing and e-signature envelopes. Workspace keywords (`layout, flexbox, render, document`) miss `html-to-pdf`, `signature`, `redaction`.
- `pressjet-engine`: omits forms, redaction, PDF/A-UA, Factur-X, encryption, barcodes, charts, templates, envelopes. No homepage/documentation.
- `pressjet-html`: accurate; no homepage; shows the root README on crates.io.
- `pressjet-pades`: accurate and specific. No homepage; README links to `../../plans/...` which break on crates.io (`README.md:28-30`).
- `pressjet-server`: omits HTML, signing, MCP, CLI, templates, jobs, tickets. The binary is named `pressjet`.
- `pressjet-wasm`: spells "PressJet" unlike the others; fine if never published.
- `categories`: `text-processing` is a poor fit; `rendering` is valid. Missing `web-programming`, `wasm`, `command-line-utilities`, `cryptography` where relevant. crates.io allows 5 keywords.

Proposed:

| Crate | description | keywords (max 5) | categories |
| --- | --- | --- | --- |
| `pressjet` | "Generate PDFs from HTML or JSON in-process, then merge, overlay, fill forms, redact and sign them. PDF/A, PDF/UA, Factur-X, PAdES. No browser, no server." | `pdf, html-to-pdf, pdf-generation, signature, redaction` | `rendering, web-programming, multimedia::encoding` |
| `pressjet-engine` | "PDF engine: flexbox and grid layout, pagination, PDF/A and PDF/UA, Factur-X, AcroForms, barcodes, charts, merge, overlay, rasterize, redaction, AES-256 and PAdES signing." | `pdf, pdf-generation, layout, pdf-a, acroform` | `rendering, rendering::engine` |
| `pressjet-html` | "HTML and print CSS to PDF without a browser: compiles HTML into Pressjet's native document tree." | `pdf, html-to-pdf, html, css, print` | `rendering, web-programming` |
| `pressjet-pades` | keep; append "for PDF digital signatures (eIDAS)". | `pdf, pades, signature, eidas, x509` | `cryptography, authentication` |
| `pressjet-server` | "Pressjet server and CLI: HTML and JSON to PDF over HTTP, templates, PDF operations, PAdES and e-signature workflows, durable jobs and an MCP server for AI agents." | `pdf, html-to-pdf, server, mcp, cli` | `command-line-utilities, web-programming::http-server, rendering` |

Add `homepage = "https://pressjet.dev"` and a `documentation` URL at workspace level so every crate inherits them.

### B8. MCP registry manifest (`server.json`)

- name `dev.pressjet/pressjet`; title "Pressjet"; description "Validate, render, preview, merge and sign PDFs with the native Pressjet engine." (`:5`); websiteUrl `https://pressjet.dev/`; repository GitHub; version `0.1.0-beta.9`; packages npm `pressjet@0.1.0-beta.9` and PyPI `pressjet@0.1.0b9`, stdio, arg `mcp`.

Verdict: accurate against the six tools. It does not say what the input is (JSON documents and templates with data), that it is local and offline, or name the document types. No `environmentVariables` or `--workspace` argument declared. `websiteUrl` should point to the agents page.

Proposed description (100-char registry limit applies; verify): "Create, check, preview, merge and sign PDFs locally from JSON documents or reusable templates."
Proposed `websiteUrl`: `https://pressjet.dev/docs/agents/`.

### B9. Claude Code plugin and marketplace

- `.claude-plugin/marketplace.json`: name `pressjet`; description "Pressjet tools for local PDF generation in Claude Code."; owner "Pressjet"; plugin description "Generate and check PDF invoices, reports and other documents with Pressjet." No `keywords`, `category`, `homepage` or `version` on the plugin entry.
- `plugins/claude-code/.claude-plugin/plugin.json`: name `pressjet`; **version `0.1.0-beta.7`**; description "Validate and generate local PDFs from native documents or reusable templates."; homepage `https://pressjet.dev/beta.html#mcp`; repository GitHub; MCP command `npx --yes --ignore-scripts --package=pressjet@0.1.0-beta.7 pressjet mcp`. No `keywords`.
- `plugins/claude-code/README.md:1-4`: "# Pressjet for Claude Code. Generate and check PDFs from native document JSON or reusable templates. Use Claude Code on Linux x86-64 or ARM64 with Node.js 22 or newer."

Verdict: descriptions omit preview, merge and sign, which the MCP server offers. The plugin is pinned two betas behind everything else in the repo, and its README limits it to Linux although Beta 9 ships macOS binaries (`sdks/typescript/src/platform.ts:14`). The bundled skill text is the Beta 9 skill (charts, `pressjet guide` topics) running against a Beta 7 binary. `npx … pressjet mcp` passes no `--workspace` (defaults to the launch directory).

Proposed plugin description: "Create, check, preview, merge and sign PDFs (invoices, reports, contracts, statements) from JSON documents or reusable templates. Local MCP server and skill, no network."
Proposed keywords: `pdf, pdf-generation, invoice, report, contract, template, mcp, merge, sign, pressjet`.

### B10. Skill frontmatter (`skills/pressjet-pdf/SKILL.md:1-5`)

- name `pressjet-pdf`; description "Make PDF files (invoices, reports, contracts, data sheets, letters, any paginated document) with Pressjet MCP tools or the `pressjet` command. Use it when a task asks for a PDF and Pressjet is available."; license Apache-2.0.

Verdict: good trigger for creation. It will not trigger for "merge these PDFs", "sign this PDF", "convert this HTML to PDF", "redact", "flatten this form", "validate the signature", all of which the same binary does. Proposed: "Make, check and process PDF files with Pressjet MCP tools or the `pressjet` command: create invoices, reports, contracts and letters from JSON, templates or HTML; preview pages; merge, redact, flatten forms, sign and validate signatures. Use it when a task involves a PDF and Pressjet is available."

---

## Part C. Agent discoverability

How an agent learns the product today: `llms.txt` → `get-started.md` (install) → `pressjet guide` / SKILL.md (authoring) → `docs/agents/README.md` (MCP). Each hop narrows to "write a JSON document, render, fix diagnostics".

| Source | What it tells an agent | What is not reachable from it |
| --- | --- | --- |
| `skills/pressjet-pdf/SKILL.md` | `pressjet render build.py -o out.pdf`, the node format, tables, charts, pagination rules, five `guide` topics (`:90-94`) | HTML input (`pressjet render x.html`), `pressjet template`, `inspect`, `--png` page images, merge / overlay / rasterize / encrypt via `render --operation`, `redact`, `form flatten`, `signatures validate|extend`, `verify`, MCP tools `preview_pages`, `merge_pdfs`, `sign_pdf`, the SDKs, any URL. Guide topics `app`, `rules`, `data` exist (`main.rs:578-587`) but the skill lists only five |
| `plugin.json` / marketplace | "Validate and generate local PDFs" | preview, merge, sign; version says Beta 7 |
| `server.json` | validate, render, preview, merge, sign | input formats; link to agent docs |
| `docs/agents/README.md` | Skill, plugin, MCP stdio + HTTP, six tools with arguments, the correction loop, benchmark results | The SDKs as an agent choice (`renderLocal`, `expandTemplate` are only on `agents/templates.md`); HTML rendering through MCP (there is none, and the page does not say so); CLI commands beyond render/check/inspect/guide; stdio section says "Build the current source with cargo build" (`:28`) instead of the installer or `npx pressjet mcp` |
| `web/get-started.md` | Install, plugin or skill, MCP config, first render, SDK pointer | Capability list; it links only `llms.txt`, agents, document format, layout report (`:92-95`) |
| `llms.txt` | 24 links: overview, capabilities, agents, format, HTML, typography, schemas, SDKs, PDF ops, standards, signatures, signing, architecture, performance | No link to: quickstart, install (`/docs/beta/`), templates (`/docs/templates/`, `/docs/agents/templates/`), HTTP API overview and the three `api/*` pages, error codes, redaction guide, render tickets, durable jobs / saved documents / batches, Rust guide, browser/WASM guide, signing-library, signing API, verification codes and barcodes, charts, pagination, fonts and images, PDF profiles guide, migration guides and comparison, self-hosting, security, compatibility, cloud. No SDK README links. No one-line capability list in the body. No `llms-full.txt`. The SKILL link is a `raw.githubusercontent.com` URL |

What is missing for an agent, in order of impact:

1. A flat capability list in `llms.txt` itself (one line per capability with the surfaces that expose it). `docs/capabilities.md` has it, but as a wide generated table whose useful content is the first two columns.
2. A CLI reference page. The help text in `crates/pressjet-server/src/main.rs:76-128` is the only complete list of commands.
3. An SDK reference on pressjet.dev (or at least the SDK READMEs published under `/docs/sdks/<lang>/` and linked from `llms.txt`).
4. A "more than rendering" section in SKILL.md: five lines naming HTML input, templates, merge, redact, form flatten, sign/validate, each with its command.
5. A statement of what MCP does not do (HTML, redaction, forms, encryption, validation) with the CLI or HTTP alternative.
6. `docs/agents/README.md` should lead the stdio section with the installed binary / `npx pressjet mcp` / plugin command rather than a cargo build.

---

## MISSING (implemented, no mention on pressjet.dev docs, README.md, llms.txt or web pages)

1. `renderTemplate` / `render_template` / `RenderTemplate` in all four HTTP SDKs (`sdks/typescript/src/client.ts:412`, `sdks/python/src/pressjet/_client.py:655`, `sdks/go/client.go:820`, `sdks/php/src/Client.php:182`). Also absent from all four SDK READMEs.
2. WASM `mergePdfs`, `inspectMergeInput` (`sdks/wasm/renderer.js:146-158`).
3. WASM `assemblePages`: reorder, extract, duplicate and rotate pages (`sdks/wasm/renderer.js:159-182`). Not in the capability matrix.
4. WASM `mountPreview` from `@pressjet/wasm/preview` (`sdks/wasm/preview.js`). Not in the WASM README either.
5. WASM `toDocument` from the react-pdf adapter (`sdks/wasm/frameworks/react-pdf.js:83`).
6. WASM `createRenderer` option `maxInputBytes` (`sdks/wasm/renderer.js:31`).
7. `field()` AcroForm builders as SDK API in TS, Python, Go, PHP (see A1-A4). Absent from all four READMEs.
8. Custom HTTP transports: PHP `Transport` interface, Go `WithHTTPClient`, TS `fetch` option; Go `ContextWithHeaders`, `IsRetryable`; PHP `RequestOptions`.
9. `htmlMultipart` / `checkHtml` by name on the site (README-only; `docs/sdk-design.md:85-89` is not in nav).
10. Rust `Renderer::render_template` (`crates/pressjet/src/lib.rs:244`) in `docs/guides/rust.md` and the crate README.
11. The npm `pressjet` bin as a way to run the full CLI and MCP server (`sdks/typescript/bin/pressjet.mjs`); `checkLocal` and `packagedBinary` in the TS README.
12. Python example helpers for signature blocks and draft watermarks (`sdks/python/examples/signatures.py`).
13. In SDK READMEs only (all four): render tickets, saved documents, batches, `facturX`, `associatedFiles`, `hyphenationExceptions`. Bundled templates and `pressjet-template` are missing from the TS README.

## THIN

1. `docs/sdks.md`: one `html()` snippet per language; no method list, no builders, no JSX, no local render, no error handling.
2. Saved documents and batches SDK groups: only `docs/sdk-design.md:118-160` (not in nav).
3. Builders: `docs/sdk-design.md:177-186` lists six of eleven (no barcode, svg, table, chart, field).
4. Client method table `docs/sdk-design.md:63-77`: no `verify`, `validateSignatures`, `encrypt`, `renderTemplate`, tickets, documents, batches rows.
5. JSX authoring: one migration page (`docs/migrations/react-pdf.md:16-18`); zero web pages.
6. Local Node rendering (`renderLocal`): sdk-design, one template page, two blog posts.
7. Typed errors, retries, timeouts, response-size limit: sdk-design only.
8. Python `AsyncClient`: two passing mentions.
9. Preact, Vue, Svelte adapters: named, no import path or example on the site.
10. WASM `renderDocument`: one doc file; WASM README has no example of it.
11. WASM visual redaction: one build flag line in `docs/guides/redaction.md:20`.
12. Render tickets outside TypeScript: one sentence (`docs/guides/render-tickets.md:74-75`).
13. Deno / Bun / edge support of the TS HTTP client: `docs/sdk-design.md:25` only.
14. `inspectionPointer`: one line in `docs/layout-report.md:157`.
15. MCP registry entry and `npx pressjet mcp` / `uvx`-style launch: release-notes table only.
16. `llms.txt`: 24 links, no capability list, about half the nav unlinked (see Part C).
17. `pressjet-template --help` lists kinds "document, page, view, text, image, barcode" and omits `chart`, which `src/template.ts:17` accepts.
18. Go `doc.go` builder list omits `SVG` and `Field`; mentions none of the client groups.

## Overclaims and inaccuracies

1. `docs/capabilities.md:29` "AcroForm creation, fill and flatten | HTTP, HTTP SDKs, CLI, Rust, WASM": the HTTP SDKs and WASM only create fields. Fill and read exist only on the Rust facade; flatten on Rust and CLI. No HTTP route for fill or flatten in `spec/openapi.yaml`.
2. `docs/capabilities.md:42` "Render tickets for browsers | HTTP SDKs": only TypeScript can redeem a ticket (`renderWithTicket`, `ticketUrl`); Python, Go and PHP create only.
3. `docs/capabilities.md:23` "Versioned templates … HTTP SDKs": local expansion is TypeScript only; the others call the server registry.
4. `docs/guides/browser.md:47` "Signing and PDF mutation belong to the server or native surfaces": an under-claim; the WASM SDK merges, assembles pages and redacts.
5. `docs/capabilities.md:30` redaction "CLI, Rust": omits the WASM visual redaction module (under-claim).
6. `sdks/typescript/README.md:5-7` "render, preview, merge, rasterize and sign PDFs on a Pressjet server" as the package summary, while the same README documents server-less local rendering.
7. `README.md:53` "HTTP SDK and local Linux renderer": the local renderer also runs on macOS (`sdks/typescript/src/platform.ts:14`).
8. Python field builder accepts only `text` and `checkbox` (`_builders.py:150`) and TS only text/checkbox/radio, while the schema has seven kinds (`spec/document.schema.json:772-780`) and PHP exposes all seven. `docs/sdk-design.md:3` says "Every Pressjet SDK offers the same".
9. `sdks/go/tickets.go:9-10` lists five ticket operations and omits `job-pdf`.

## Stale statements

1. Plugin pinned to Beta 7: `plugins/claude-code/.claude-plugin/plugin.json:3, 13` (`pressjet@0.1.0-beta.7`) while every other manifest is `0.1.0-beta.9`; plugin README says Linux only (`plugins/claude-code/README.md:4`).
2. Registry availability statements that must be checked against the live registries, and are mutually inconsistent in the repo: `llms.txt:6` and `README.md:59-60` ("npm has Beta 7 and crates.io Beta 8"), `docs/release-notes.md:11-16`, `crates/pressjet/README.md:7`, `crates/pressjet-engine/README.md:25`, `docs/guides/rust.md:3-4`; versus `server.json:16` which registers npm `pressjet@0.1.0-beta.9`. If Beta 9 is on npm and crates.io, all of these and every "install from the GitHub release tarball" instruction (`sdks/typescript/README.md:15-18, 37-38`, `sdks/wasm/README.md:5`, `docs/beta.md:61-66, 116-121`, `web/get-started.md:23-25`) are stale and actively tell AIs the packages are unpublished.
3. `crates/pressjet/README.md:11-19` shows a git-tag dependency and then `pressjet = "0.1.0-beta.9"` with no text between them, after saying crates.io stops at Beta 8.
4. `docs/release-notes.md:16` "MCP Registry | dev.pressjet/pressjet Beta 7" versus `server.json:11` Beta 9.
5. `sdks/python/README.md:19` installs the universal wheel from a GitHub URL although `docs/release-notes.md:13` states PyPI has `0.1.0b9`.
6. `sdks/typescript/README.md:224` operations table: "`sign(pdf, { name, reason, signingTime? })` … (PAdES B-B)"; the same README shows `level: "B-LTA"` at `:399`. Same in `sdks/python/README.md:157` and `docs/sdk-design.md:74`.
7. `sdks/typescript/README.md:274` component list omits `Table` and `Chart` (`src/components.ts:197-204`).
8. `sdks/python/README.md:87` "write a PDF/A-2b or PDF/UA-1 file" although six standards are supported (`:65`); `:65` builder signature omits `factur_x`, `associated_files`, `hyphenation_exceptions`.
9. `docs/sdks.md:8` "local Node.js renderer on Linux and macOS" versus `README.md:53` "local Linux renderer"; `docs/sdks.md:9` "Linux platform wheels also install the CLI" versus `docs/beta.md:70-72` (Linux and macOS).
10. `docs/sdks.md:18` "On main, the … SDKs can also run multi-signer agreements": Beta 9 already ships it per `docs/capabilities.md:38`.
11. `docs/agents/README.md:28` stdio setup starts with a cargo source build; `:125` "On main, `pressjet inspect`" although inspection is listed as Beta 9 (`docs/capabilities.md:24`).
12. `sdks/wasm/README.md:141-151` maintainer publishing notes on the public package page; it says prereleases use the `beta` dist-tag.
13. Relative links that break on registry pages: `sdks/php/README.md` (14), `sdks/go/README.md` (9), `sdks/typescript/README.md` (5), `sdks/python/README.md` (4), `sdks/wasm/README.md` (3), `crates/pressjet-pades/README.md:28-30` (to `plans/`).
14. Brand spelling varies between "Pressjet" (all SDK READMEs and descriptions) and "PressJet" (`mkdocs.yml:1`, `web/get-started.md`, `crates/pressjet-wasm/Cargo.toml:3`, signing sections of the same READMEs).
