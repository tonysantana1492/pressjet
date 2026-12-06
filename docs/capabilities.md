# Capability and runtime matrix

Every PressJet capability, what it does, where you can use it and the guide that explains it.
[Everything PressJet does](features.md) has the same list as prose. The
[machine-readable catalog](capabilities.json) adds source files, checks and OpenAPI paths, and
[release notes](release-notes.md) list package names and version pins.

**HTTP SDKs** means the JavaScript/TypeScript, Python, Go and PHP clients where listed.
**Rust** includes the facade and lower-level crates. **WASM** means the JavaScript renderer
unless a row explicitly identifies a crate target. **MCP** means the operations exposed by
PressJet's native tool server. **Web** means a browser tool on pressjet.dev. Generic HTTP calls can reach additional routes. A test link
identifies coverage to inspect. Third-party validators and profile evidence are listed in
the [standards matrix](standards.md).

<!-- BEGIN GENERATED CAPABILITIES -->

### Generate documents

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| Native JSON documents, Flexbox and pagination | Describe a document as a typed JSON tree of pages, views, text, images and tables, laid out with Flexbox and absolute positioning and paginated with repeated headers, footers, page numbers and keep-together rules. | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | [Guide](document-format.md) |
| HTML and print CSS to PDF | Render HTML with print CSS (paged media, @page, running headers, CSS Grid, Flexbox, tables with colspan and rowspan, custom properties and SVG) through a native compiler, without a headless browser. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](html.md) |
| Typography: OpenType shaping, bidi text and hyphenation | Shape text with OpenType features, lay out right-to-left and mixed-direction paragraphs, hyphenate by language and choose greedy, balanced or total-fit line breaking. | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | [Guide](typography.md) |
| Layout inspection and live preview | Inspect the laid-out box tree, source map, resolved fonts, page-break decisions and timings as JSON, and preview a document or template live while you edit it. | CLI, Rust, WASM | [Guide](layout-report.md#inspection-report) |
| SVG and vector graphics | Draw inline SVG, vector paths, gradients and shadows as resolution-independent PDF graphics. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](document-format.md#nodes) |
| Fixed-page drawing and append | Place text, images and shapes at exact coordinates on fixed pages, or append drawn pages to an existing layout, through POST /v1/draw. | HTTP, HTTP SDKs, CLI, Rust | [Guide](document-format.md) |
| Custom fonts and fallback | Embed and subset your own TrueType and OpenType fonts, register them per request or per server, and fall back automatically for characters a face lacks. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](guides/resources.md#choose-a-font-and-fallback) |
| Tables with repeated headers | Lay out native or HTML tables whose header rows repeat on every page, with column widths, colspan and rowspan, and tagged structure for screen readers. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](document-format.md#nodes) |
| Barcodes and QR codes | Draw QR, PDF417, Data Matrix and Code 128 codes as sharp vectors, with values bound to template data. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](verification.md#barcodes) |
| Charts | Draw bar, line, area, pie, donut and scatter charts from numbers in the document or template data, as vectors with selectable text. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](guides/charts.md) |
| Bookmarks, links and metadata | Generate PDF bookmarks from headings, internal links and named destinations, external links, and document title, author, language and dates. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](document-format.md#structure-standards-and-anchors) |
| Layout check with fix locations | Check a document before writing it and get findings (content past the page, missing glyphs, cramped lines, stranded headings, low-resolution images, barcodes too small to scan) located by JSON Pointer, so a program or an AI agent can fix the right node. | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | [Guide](layout-report.md) |

### Templates

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| Reusable templates with data binding | Save a layout once as a versioned template and render it with JSON data from the CLI, the SDKs, MCP or POST /v1/templates/{id}/render; text, images, barcodes and charts bind to data fields and lists repeat per record. | HTTP, HTTP SDKs, CLI, Rust, MCP, Web | [Guide](templates.md) · [Open](https://pressjet.dev/template-builder/) |
| Versioned template registry | Store templates on the server from a directory or, with tenancy, as per-project revisions that are validated on upload, previewed, activated and rolled back; callers render the active revision by ID. | HTTP | [Guide](guides/tenancy.md#stored-templates) |
| Starter templates | Start from bundled dispatch-slip, dispatch-list and section-report templates in the npm package, and from the invoice, statement and shipping-label examples in the template gallery. | CLI, HTTP SDKs | [Guide](examples/index.md) |
| Visual template builder | Compose a template from pages and blocks in the browser, bind blocks to sample data, and export it for the CLI, SDKs or server. | Web | [Guide](guides/visual-templates.md) · [Open](https://pressjet.dev/template-builder/) |

### PDF operations

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| Merge PDFs | Combine PDFs in order into one document, keeping tagged structure for accessible inputs and adding one bookmark per input. | HTTP, HTTP SDKs, CLI, Rust, WASM, MCP | [Guide](api/operations.md#merge-pdfs) |
| Stamps, watermarks and overlays on existing PDFs | Paint text, images, vector marks and barcodes over selected pages of an existing PDF (paid stamps, signature images, watermarks) without re-rendering it. | HTTP, HTTP SDKs, CLI, Rust | [Guide](api/operations.md#paint-marks-over-pdf-pages) |
| Rasterize PDFs and preview pages | Render pages of any PDF, or of a document before it is written, to PNG images at a chosen scale. | HTTP, HTTP SDKs, CLI, Rust, MCP | [Guide](api/operations.md#rasterize-an-existing-pdf) |
| Fillable PDF forms (AcroForm) | Create text fields, checkboxes, radio buttons, dropdowns and signature fields from JSON or HTML; in Rust, fill, export and flatten an existing form's values. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](document-format.md#fillable-fields) |
| Permanent redaction | Plan, preview and apply redaction of selected regions or text so the removed content is gone from the file, with batch runs and review reasons. | CLI, Rust, Web | [Guide](guides/redaction.md) · [Open](https://pressjet.dev/redact-pdf/) |
| PDF encryption and permissions | Protect a finished PDF with AES-256 user and owner passwords and set printing, copying and editing permissions. | HTTP, HTTP SDKs, CLI, Rust | [Guide](pdf-signatures.md#encrypt) |
| Reorder, rotate, split and extract pages | Reorder, duplicate, rotate, insert, extract and split pages of existing PDFs, in the browser packet builder or with the Rust and WebAssembly APIs. | Rust, WASM, Web | [Guide](pdf-operations.md) · [Open](https://pressjet.dev/packet-builder/) |

### Standards and e-invoicing

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| PDF/A and PDF/UA (accessible and archival PDFs) | Generate tagged, accessible PDF/UA-1 and PDF/UA-2 and archival PDF/A-2b, 3b, 4 and 4f, alone or combined, with embedded attachments; outputs are checked with veraPDF in CI. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](standards.md) |
| Factur-X and ZUGFeRD e-invoices | Embed CrossIndustryInvoice XML in a PDF/A-3b invoice for the MINIMUM, BASIC WL, BASIC, EN 16931 and EXTENDED profiles. | HTTP, HTTP SDKs, CLI, Rust, WASM | [Guide](guides/pdf-profiles.md#electronic-invoices) |
| Signed page verification codes | Stamp every page with a signed code that identifies the document and its source, and check any code later with POST /v1/verify. | HTTP, HTTP SDKs, CLI, Rust | [Guide](verification.md#verification-codes) |

### Digital signatures

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| Sign PDFs over HTTP, SDKs and MCP | Apply a PAdES signature with the server's certificate through POST /v1/sign, every SDK and the MCP sign_pdf tool, with an optional visible signature. | HTTP, HTTP SDKs, Rust, MCP | [Guide](pdf-signatures.md#sign-over-http) |
| PAdES B-T, B-LT, B-LTA, certification and validation | Add RFC 3161 timestamps, OCSP and CRL revocation data and archive timestamps (B-T, B-LT, B-LTA), certify documents with DocMDP, renew archives, and validate signed PDFs offline. | HTTP, HTTP SDKs, CLI, Rust | [Guide](pdf-signatures.md) |
| Sequential certificate approvals | Collect several certificate signatures on one PDF in order, each in its own declared approval field and incremental revision. | Rust | [Guide](guides/rust.md#collect-sequential-approvals) |
| Keys in an HSM or cloud KMS | Sign with keys held in a PKCS#11 HSM, AWS KMS, Azure Key Vault or Google Cloud KMS, or hand the digest to a remote signer and finish the signature later. | Rust | [Guide](pdf-signatures.md#algorithms-and-trust) |

### Electronic signing

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| PressJet Sign: signing server with sender and signer pages | Send an agreement to up to 32 signers in sequential or parallel stages from your own server, with a sender dashboard, signer pages, email invitations, recorded consent, and a sealed PDF with signed evidence. | HTTP, CLI | [Guide](signing.md) |
| PressJet Cloud: self-hosted e-signature platform | Run a full electronic signature platform on your infrastructure: multi-document envelopes, signer, approver, witness, reader and copy roles, visual field placement, reminders, delegation, access codes, embedded signing, webhooks, envelope templates, bulk send, public forms, teams with SSO and MFA, an audit chain, and qualified signatures through CSC and eID Easy. | HTTP | [Guide](cloud.md) |
| Signing API: agreements in your own database | Run multi-signer agreements without PressJet storing them: each call returns the sealed envelope state and the effects to perform, and your application keeps them in its own database (tested with PostgreSQL, MySQL, MongoDB and SQLite). | HTTP, HTTP SDKs, Rust | [Guide](signing-library.md) |
| Signed evidence and audit trail | Seal each completed agreement with CMS-signed evidence of who reviewed, consented and decided, verifiable offline with the bundled verifier. | HTTP, HTTP SDKs, Rust | [Guide](signing-workflows.md) |

### Deploy and scale

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| Durable jobs, batches and webhooks | Render asynchronously with jobs that survive restarts, batches of up to 10,000 records merged or one file each, idempotency keys and signed completion webhooks. | HTTP | [Guide](durable-jobs.md) |
| Saved documents | Keep a rendered PDF on the server with "store": true and fetch it later by ID, scoped to the caller's project. | HTTP, HTTP SDKs | [Guide](http-api.md#saved-documents) |
| Multi-tenancy, quotas and usage | Serve many organizations from one deployment: projects, hashed API keys, plans with monthly quotas, daily usage, and stored template revisions managed through an admin API. | HTTP | [Guide](guides/tenancy.md) |
| Render tickets for browsers | Let a web page render or download a PDF directly from your server with a short-lived, single-use ticket instead of an API key. | HTTP, HTTP SDKs, CLI | [Guide](guides/render-tickets.md) |
| PDF storage on S3, disk or PostgreSQL | Keep job, batch and saved-document PDFs in any S3-compatible bucket (AWS S3, MinIO), on the filesystem or in PostgreSQL, with presigned downloads. | HTTP | [Guide](durable-jobs.md#where-pdfs-are-kept) |
| Docker, Kubernetes, Helm and Vercel | Deploy one container image with Docker or Compose, on Kubernetes with a Helm chart (ingress, autoscaling, metrics, network policy), or on Vercel; scale API and worker processes separately. | HTTP | [Guide](self-hosting.md) |
| Metrics, health checks and limits | Expose Prometheus metrics, health and readiness probes, request IDs and Server-Timing, and bound every request by size, time, concurrency and per-key rate limits. | HTTP | [Guide](self-hosting.md#observability) |

### SDKs, browser and agents

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| react-pdf compatibility | Render existing react-pdf components with @pressjet/wasm/react-pdf, in the browser or Node, without rewriting them. | WASM | [Guide](migrations/react-pdf.md) |
| MCP server, Agent Skill and Claude Code plugin | Give coding agents PressJet tools over MCP (stdio or HTTP) to check, render, preview, merge and sign documents, plus an Agent Skill and a Claude Code plugin; one installer connects Claude Code, Codex and Cursor. | CLI, HTTP, MCP | [Guide](agents/README.md) |
| WebAssembly renderer with React, Preact, Vue and Svelte | Render PDFs in the browser, Node and edge workers with @pressjet/wasm, including components from React, Preact, Vue and Svelte. | WASM | [Guide](guides/browser.md) · [Open](https://pressjet.dev/playground/) |
| Command-line tool | Render, check, inspect, merge, redact, flatten forms, validate signatures, issue keys and run the server or MCP from one pressjet binary for Linux and macOS. | CLI | [Guide](beta.md) |
| SDKs for TypeScript, Python, Go and PHP | Call the HTTP API from TypeScript (with JSX components and a local renderer), Python (sync and async), Go and PHP with typed builders, typed errors, timeouts and retries. | HTTP SDKs | [Guide](sdks.md) |
| Rust SDK in your process | Render, sign, redact and fill forms inside a Rust process with the pressjet crate, without a server. | Rust | [Guide](guides/rust.md) |

### Tools

| Capability | What it does | Interfaces | Guide |
| --- | --- | --- | --- |
| Browser playground | Render JSON or HTML to PDF in the browser and compare both authoring paths, with no install. | Web | [Guide](quickstart.md) · [Open](https://pressjet.dev/playground/) |
| Local console | Manage keys, organizations, projects, template revisions with a preview, usage, saved documents and batches from a local web console. | Web | [Guide](self-hosting.md#try-the-local-console) |
| VS Code live preview | Preview a document or template live in VS Code as you save, and jump from a page to the source that produced it. | CLI | [Guide](sdks.md) |

<!-- END GENERATED CAPABILITIES -->

## Read the matrix by runtime

| Runtime | Execution and prerequisites |
| --- | --- |
| CLI | Binaries for Linux x86-64 and ARM64 as a glibc build (the default, glibc 2.28 or later) and a static musl build, and for macOS Apple silicon and Intel. [Install](beta.md) |
| Native Rust | Rust 1.100, edition 2024. Embedding gives callers control of isolation, limits and resources. Rust APIs vary by crate. [In-process SDK](guides/rust.md) |
| TypeScript and JavaScript | Node 22+ for the Node tooling. The local entry point spawns the CLI on supported Linux and macOS architectures, with matching renderer package or `PRESSJET_BINARY`. The HTTP entry point uses a configured server. [SDKs](sdks.md) |
| Python | Python 3.11+ with sync and async HTTP clients. The Linux and macOS platform wheels install the CLI. The universal wheel provides the HTTP client. [Install](beta.md#choose-an-sdk) |
| Go | Go 1.26+, tagged module or GitHub ZIP. [Install](beta.md#choose-an-sdk) |
| PHP | PHP 8.3+, Composer and ext-curl. [Install](beta.md#choose-an-sdk) |
| WASI and JavaScript | `wasm32-wasip1` engine with a JS in-memory WASI host. Node, browsers and compatible edge bundlers use the same renderer API. [WASM package](../sdks/wasm/README.md) |
| React, Preact, Vue, Svelte | The WASM adapters render framework components to static HTML before compiling it. Pass print CSS separately. Beta 9 also has a separate subset adapter for react-pdf components. [Framework options](guides/browser.md#render-framework-components) |
| HTTP and containers | Authenticated version 1 requests to a Linux server. OCI and Kubernetes run the worker pool. PostgreSQL is needed for the durable jobs and stateful signing options. [Deployment](self-hosting.md) |

## Evidence and availability

Each capability's published release, implementation and representative checks.

<!-- BEGIN GENERATED EVIDENCE -->

| Capability | Published | Scope and limits | Evidence |
| --- | --- | --- | --- |
| Native JSON documents, Flexbox and pagination | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | MCP can validate, preview or render within its tool scope. | [source](../crates/pressjet-engine/src/layout/engine.rs) · [source](../crates/pressjet-engine/src/layout/paginate.rs) · [source](../spec/document.schema.json) · [check](../crates/pressjet-engine/src/layout/paginate.rs) · [check](../crates/pressjet-server/tests/service.rs) · [check](../scripts/check-spec.py) |
| HTML and print CSS to PDF | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | The MCP tools accept native documents and templates. The optional WeasyPrint reference sidecar is HTTP-only. | [source](../crates/pressjet-html/src/lib.rs) · [source](../crates/pressjet-html/src/build.rs) · [source](../services/html/worker.py) · [check](../crates/pressjet-html/src/lib.rs) · [check](../bench/leases/check.py) |
| Typography: OpenType shaping, bidi text and hyphenation | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | HarfRust 0.16 shaping. No Arabic-specific justification. | [source](../crates/pressjet-engine/src/layout/text.rs) · [source](../crates/pressjet-engine/src/fonts.rs) · [check](../crates/pressjet-engine/src/layout/text.rs) · [check](../crates/pressjet-engine/src/fonts.rs) |
| Layout inspection and live preview | Beta 9 (CLI, Rust, WASM) | CLI inspect, local dev, lower-level Rust engine and WASM inspection. The HTTP service has check, not the full inspection endpoint. | [source](../crates/pressjet-engine/src/inspect/mod.rs) · [source](../crates/pressjet-server/src/inspect.rs) · [source](../sdks/wasm/renderer.js) · [source](../spec/inspection.schema.json) · [check](../crates/pressjet-engine/src/inspect/tests.rs) · [check](../scripts/check-spec.py) |
| SVG and vector graphics | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Beta 9 also has an explicit vector node and bounded basic inline SVG support. Verification keys are separate from ordinary barcode generation. | [source](../crates/pressjet-engine/src/layout/vector.rs) · [source](../crates/pressjet-html/src/svg.rs) · [source](../crates/pressjet-engine/src/barcode/mod.rs) · [check](../crates/pressjet-html/src/lib.rs) · [check](../tools/site/check-render.mjs) |
| Fixed-page drawing and append | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | Separate text and image flow uses a simpler paragraph wrapper. | [source](../crates/pressjet-engine/src/flow.rs) · [source](../spec/flow.schema.json) · [check](../crates/pressjet-engine/src/flow.rs) · [check](../scripts/check-spec.py) |
| Custom fonts and fallback | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | WASM accepts supported HTML request resources. The JavaScript renderDocument method accepts a layout without a separate fonts argument. | [source](../crates/pressjet-engine/src/fonts.rs) · [source](../crates/pressjet-server/src/fonts.rs) · [source](../crates/pressjet-html/src/lib.rs) · [check](../crates/pressjet-engine/src/fonts.rs) · [check](../crates/pressjet-engine/src/layout/mod.rs) |
| Tables with repeated headers | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Native table and tableColumns nodes; HTML tables compile to the same grid. | [source](../crates/pressjet-engine/src/layout/table.rs) · [source](../crates/pressjet-engine/src/layout/table_grid.rs) · [check](../crates/pressjet-engine/src/layout/table.rs) |
| Barcodes and QR codes | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Vector output; values validated per symbology. | [source](../crates/pressjet-engine/src/barcode/mod.rs) · [source](../crates/pressjet-engine/src/barcode/pdf417.rs) · [check](../crates/pressjet-engine/src/barcode/mod.rs) |
| Charts | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Chart builders exist in the TypeScript, Python and PHP SDKs; HTML has a chart element. | [source](../crates/pressjet-engine/src/layout/chart/mod.rs) · [source](../crates/pressjet-engine/src/layout/chart/bar.rs) · [check](../crates/pressjet-engine/src/layout/chart/mod.rs) |
| Bookmarks, links and metadata | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Links are profile-compatible in PDF/UA output. | [source](../crates/pressjet-engine/src/layout/paint.rs) · [check](../bench/pdf-profiles/check-native.py) |
| Layout check with fix locations | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | POST /v1/check, pressjet check and the MCP check_document tool return the same report. | [source](../crates/pressjet-engine/src/layout/check.rs) · [source](../spec/check.schema.json) · [check](../scripts/check-spec.py) |
| Reusable templates with data binding | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, MCP) | The hosted registry is configured separately. Node has local template tooling; WASM callers can expand templates before rendering. | [source](../crates/pressjet-engine/src/template.rs) · [source](../crates/pressjet-server/src/template_registry.rs) · [source](../spec/template.schema.json) · [check](../crates/pressjet-engine/src/template.rs) · [check](../scripts/check-local-delivery.py) |
| Versioned template registry | Beta 9 (HTTP) | A directory registry needs no database; revisions need PRESSJET_AUTH=postgres. Responses carry PressJet-Template-Digest. | [source](../crates/pressjet-server/src/template_registry.rs) · [source](../crates/pressjet-server/src/tenancy/admin.rs) · [check](../scripts/check-tenancy.py) · [check](../crates/pressjet-server/src/tenancy/tests.rs) |
| Starter templates | Beta 9 (CLI, HTTP SDKs) | The bundled starters ship with the TypeScript package; gallery examples are files in the docs. | [source](../sdks/typescript/templates/dispatch-slips.json) · [source](../sdks/typescript/templates/section-report.json) · [check](../sdks/typescript/test/native-template.test.ts) |
| Merge PDFs | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM, MCP) | Assemble unsigned PDFs. Tagged merge and signed-input refusals are behavior of Beta 9; check the deployed version. The current WASM module supports local packet preflight and merge. | [source](../crates/pressjet-engine/src/merge.rs) · [source](../crates/pressjet-engine/src/merge/tags.rs) · [source](../crates/pressjet-wasm/src/packet.rs) · [check](../crates/pressjet-engine/src/merge.rs) · [check](../crates/pressjet-server/tests/service.rs) · [check](../tools/site/check-render.mjs) |
| Stamps, watermarks and overlays on existing PDFs | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | Unsigned, unencrypted, unrestricted PDFs. The shared render dispatcher also accepts the overlay operation. | [source](../crates/pressjet-engine/src/overlay.rs) · [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet-engine/src/overlay.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| Rasterize PDFs and preview pages | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, MCP) | The WASM preview helper displays rendered PDFs; it is not a PDF-to-PNG engine. | [source](../crates/pressjet-engine/src/raster.rs) · [source](../crates/pressjet-engine/src/job.rs) · [check](../crates/pressjet-engine/src/raster.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| Fillable PDF forms (AcroForm) | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | HTTP, SDK and WASM rendering create fields from document input. Fill and extract are Rust operations; flatten is Rust and CLI. | [source](../crates/pressjet-engine/src/layout/fields.rs) · [source](../crates/pressjet-engine/src/acroform.rs) · [source](../crates/pressjet-engine/src/form_flatten.rs) · [check](../crates/pressjet/tests/pipeline.rs) · [check](../scripts/check-pdf-readers.py) |
| Permanent redaction | Beta 9 (CLI, Rust) | Beta 9 adds authenticated plans, review reasons, batch CLI and scoped budgets. Output is flattened into pixels. | [source](../crates/pressjet-engine/src/redact.rs) · [source](../crates/pressjet-server/src/redaction.rs) · [check](../crates/pressjet-engine/src/redact/tests.rs) · [check](../scripts/check-redaction.py) |
| PDF encryption and permissions | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | Engine operation, CLI render operation and server route. Supported unsigned inputs only. | [source](../crates/pressjet-engine/src/encrypt.rs) · [source](../crates/pressjet-engine/src/job.rs) · [check](../crates/pressjet-engine/src/encrypt.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| Reorder, rotate, split and extract pages | Beta 9 (Rust, WASM, Web) | Refuses signed or encrypted files and inputs with tags, forms, layers or embedded files. | [source](../crates/pressjet-engine/src/merge/pages.rs) · [source](../web/packet-builder/organizer.js) · [check](../crates/pressjet-engine/src/merge/pages.rs) |
| PDF/A and PDF/UA (accessible and archival PDFs) | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Available profile options depend on input path; the Rust facade HTML options are narrower than the full HTTP JSON contract. | [source](../crates/pressjet-engine/src/layout/paint.rs) · [source](../crates/pressjet-engine/src/layout/ua2.rs) · [source](../crates/pressjet-engine/src/layout/attachments.rs) · [check](../bench/pdf-profiles/check-native.py) · [check](../bench/leases/check.py) |
| Factur-X and ZUGFeRD e-invoices | Beta 9 (HTTP, HTTP SDKs, CLI, Rust, WASM) | Packaging binds supplied XML to a PDF/A-3b carrier. Confirm profile options in the chosen runtime and validate business data separately. | [source](../crates/pressjet-engine/src/layout/factur_x.rs) · [source](../crates/pressjet-engine/src/job.rs) · [check](../bench/pdf-profiles/check-factur-x.py) |
| Signed page verification codes | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | Beta 9 adds scope restrictions and legacy indicators. A page code authenticates its payload, not arbitrary PDF bytes. | [source](../crates/pressjet-engine/src/verification.rs) · [source](../crates/pressjet-server/src/keys.rs) · [check](../crates/pressjet-engine/src/verification.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| Sign PDFs over HTTP, SDKs and MCP | Beta 9 (HTTP, HTTP SDKs, Rust, MCP) | Deployment identity for HTTP and hosted MCP; local MCP requires an authorized identity before signing. Rust can use caller-supplied identities. | [source](../crates/pressjet-engine/src/sign.rs) · [source](../crates/pressjet-server/src/signatures.rs) · [check](../crates/pressjet/tests/pipeline.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| PAdES B-T, B-LT, B-LTA, certification and validation | Beta 9 (HTTP, HTTP SDKs, CLI, Rust) | HTTP signs with configured keys and TSA; CLI validates and extends. Full policy, external providers and deferred CMS are lower-level Rust surfaces. | [source](../crates/pressjet-pades/src/sign.rs) · [source](../crates/pressjet-pades/src/validate.rs) · [source](../crates/pressjet-server/src/signatures.rs) · [check](../crates/pressjet-pades/tests/signatures.rs) · [check](../scripts/check-pades-interop.py) |
| Sequential certificate approvals | Beta 9 (Rust) | Separate approval fields must be declared on the original document. Each approval appends a revision. | [source](../crates/pressjet-engine/src/sign.rs) · [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet/tests/pipeline.rs) |
| Keys in an HSM or cloud KMS | Beta 9 (Rust) | Rust only. Cloud KMS tests use stand-ins and token tests use SoftHSM. | [source](../crates/pressjet-pades/src/provider.rs) · [source](../crates/pressjet-pades/src/provider/remote.rs) · [source](../crates/pressjet-pades/src/provider/pkcs11.rs) · [check](../crates/pressjet-pades/tests/kms.rs) · [check](../scripts/check-pkcs11.sh) |
| PressJet Sign: signing server with sender and signer pages | Beta 9 (HTTP, CLI) | Up to 32 signers in sequential or parallel stages; PostgreSQL storage; SMTP invitations; sealed PDF and CMS evidence. Routes are documented in the PressJet Sign API guide. | [source](../crates/pressjet-server/src/signing/schema.sql) · [source](../crates/pressjet-server/src/signing/http/envelopes.rs) · [source](../crates/pressjet-server/src/signing/mail.rs) · [check](../scripts/check-native-signing.py) · [check](../scripts/check-pilot-scenarios.py) |
| PressJet Cloud: self-hosted e-signature platform | Beta 9 (HTTP) | Runs on the PressJet Sign server at /cloud/v1: multi-document envelopes, signer/approver/witness/reader/cc roles, visual field placement, reminders, delegation, email and access codes, embedded signing, signed webhooks, envelope templates, bulk send, public forms, workflows, teams, OIDC SSO, MFA, audit chain, CSC and eID Easy signatures, Stripe billing. Contract in spec/cloud.openapi.yaml. | [source](../crates/pressjet-server/src/signing/http/cloud.rs) · [source](../crates/pressjet-server/src/signing/http/cloud_templates.rs) · [source](../crates/pressjet-server/src/signing/http/embed.rs) · [source](../spec/cloud.openapi.yaml) · [check](../scripts/check-cloud-product.py) · [check](../scripts/check-cloud-signing.py) · [check](../scripts/check-cloud-webhooks.py) · [check](../scripts/check-cloud-roles.py) · [check](../scripts/check-cloud-oidc.py) |
| Signing API: agreements in your own database | Beta 9 (HTTP, HTTP SDKs, Rust) | PressJet returns sealed state and effects; the application stores them in any database with a version check (tested with PostgreSQL, MySQL, MongoDB and SQLite) and supplies identity, UI and notification delivery. Use signer-1 for one participant; the legacy cliente role needs empresa. | [source](../crates/pressjet-engine/src/envelope/job.rs) · [source](../crates/pressjet-engine/src/envelope/rules.rs) · [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet-engine/src/envelope/tests/seal.rs) · [check](../scripts/check-signing-library.py) · [check](../scripts/check-signing-recipes.py) |
| Signed evidence and audit trail | Beta 9 (HTTP, HTTP SDKs, Rust) | The PAdES crate exposes optional timestamped independent primitives. The agreement flows issue versioned CMS evidence. | [source](../crates/pressjet-pades/src/evidence.rs) · [source](../crates/pressjet-engine/src/envelope/documents.rs) · [check](../crates/pressjet-pades/tests/evidence.rs) · [check](../scripts/tests/test_verify_signing_agreement.py) |
| Durable jobs, batches and webhooks | Beta 9 (HTTP) | Optional job service. Distinct from signing persistence. | [source](../crates/pressjet-server/src/server/jobs.rs) · [source](../crates/pressjet-server/src/server/jobs/webhook.rs) · [check](../scripts/check-durable-jobs.py) |
| Saved documents | Beta 9 (HTTP, HTTP SDKs) | Needs the durable jobs database; PDFs in the artifact store, scoped to the key's project. | [source](../crates/pressjet-server/src/server/documents.rs) · [source](../crates/pressjet-server/src/server/documents/schema.sql) · [check](../crates/pressjet-server/tests/service.rs) |
| Multi-tenancy, quotas and usage | Beta 9 (HTTP) | Optional mode, PRESSJET_AUTH=postgres. Organizations, projects, hashed API keys, plans, monthly quotas, daily usage and stored template revisions in PostgreSQL, managed by an admin API opened only by an admin token file. Key-file authentication is unchanged. | [source](../crates/pressjet-server/src/tenancy/mod.rs) · [source](../crates/pressjet-server/src/tenancy/admin.rs) · [source](../crates/pressjet-server/src/tenancy/quota.rs) · [source](../crates/pressjet-server/src/tenancy/schema.sql) · [check](../scripts/check-tenancy.py) · [check](../crates/pressjet-server/src/tenancy/tests.rs) |
| Render tickets for browsers | Beta 9 (HTTP, HTTP SDKs, CLI) | Stateless HMAC tickets issued with a secret key; one operation, optionally one template, body and origin; single-use, links and durable job PDFs. The TypeScript SDK issues and redeems tickets; the other SDKs issue them. | [source](../crates/pressjet-server/src/tickets.rs) · [source](../crates/pressjet-server/src/server/ticket_http.rs) · [check](../crates/pressjet-server/tests/service.rs) · [check](../crates/pressjet-server/src/tickets.rs) |
| PDF storage on S3, disk or PostgreSQL | Beta 9 (HTTP) | Signing PDFs and evidence stay in the signing PostgreSQL database. | [source](../crates/pressjet-server/src/artifact/s3.rs) · [source](../crates/pressjet-server/src/artifact/file.rs) · [source](../crates/pressjet-server/src/artifact/postgres.rs) · [check](../scripts/check-artifact-store.py) |
| Docker, Kubernetes, Helm and Vercel | Beta 9 (HTTP) | Linux x86-64 and ARM64 images; PostgreSQL is needed only for jobs, tenancy and signing. | [source](../Dockerfile) · [source](../deploy/helm/pressjet/Chart.yaml) · [source](../deploy/kubernetes-scaled.yaml) · [check](../scripts/check-helm-chart.sh) |
| Metrics, health checks and limits | Beta 9 (HTTP) | Helm adds a ServiceMonitor; the scaled Kubernetes example has a KEDA trigger. | [source](../crates/pressjet-server/src/metrics.rs) · [source](../crates/pressjet-server/src/limiter.rs) · [check](../crates/pressjet-server/tests/service.rs) |
| react-pdf compatibility | Beta 9 (WASM) | Supported element/style subset and its documented exceptions. React DOM adapter is already published. | [source](../sdks/wasm/frameworks/react-pdf.js) · [check](../sdks/wasm/tests/consumer.mjs) |
| MCP server, Agent Skill and Claude Code plugin | Beta 9 (CLI, HTTP, MCP) | Tool list and path sandbox depend on transport and version. | [source](../crates/pressjet-server/src/mcp/tools.rs) · [source](../crates/pressjet-server/src/server/mcp_http.rs) · [source](../skills/pressjet-pdf/SKILL.md) · [check](../scripts/check-mcp-stdio.py) · [check](../scripts/check-mcp-http.py) |
| WebAssembly renderer with React, Preact, Vue and Svelte | Beta 9 (WASM) | Frameworks render to static HTML. Browser/edge execution requires a compatible WASI host. | [source](../sdks/wasm/package.json) · [source](../sdks/wasm/renderer.js) · [check](../sdks/wasm/tests/consumer.mjs) · [check](../sdks/wasm/tests/browser.mjs) |
| Command-line tool | Beta 9 (CLI) | glibc and static musl Linux builds; macOS Apple silicon and Intel. | [source](../crates/pressjet-server/src/main.rs) · [check](../scripts/check-installed-cli.py) |
| SDKs for TypeScript, Python, Go and PHP | Beta 9 (HTTP SDKs) | The TypeScript package can also run the native renderer locally on Linux and macOS. | [source](../sdks/typescript/src/client.ts) · [source](../sdks/python/src/pressjet/__init__.py) · [source](../sdks/go/client.go) · [source](../sdks/php/src/Client.php) · [check](../sdks/typescript/test/integration.test.ts) · [check](../sdks/go/client_test.go) |
| Rust SDK in your process | Beta 9 (Rust) | Lower-level crates: pressjet-engine, pressjet-html and pressjet-pades. | [source](../crates/pressjet/src/lib.rs) · [check](../crates/pressjet/tests/pipeline.rs) |
| Visual template builder | Beta 9 (Web) | Runs entirely in the browser with the WebAssembly renderer. | [source](../web/template-builder/editor.mjs) · [source](../web/template-builder/model.mjs) · [check](../tools/site/check-builder.mjs) |
| Browser playground | Beta 9 (Web) | Uses the WebAssembly renderer. | [source](../web/playground/index.html) · [source](../web/assets/render-worker.js) · [check](../tools/site/check-render.mjs) |
| Local console | Beta 9 (Web) | SQLite on its own, or a proxy to a tenancy server's admin API. | [source](../services/local-console/app.py) · [source](../services/local-console/admin.html) · [check](../services/local-console/test_app.py) |
| VS Code live preview | Beta 9 (CLI) | Runs pressjet dev locally. | [source](../tools/vscode/extension.cjs) · [source](../tools/vscode/source.cjs) · [check](../tools/vscode/source.test.cjs) · [check](../tools/vscode/host.test.cjs) |

<!-- END GENERATED EVIDENCE -->
