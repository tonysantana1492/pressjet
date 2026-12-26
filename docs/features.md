# Everything PressJet does

PressJet is self-hosted PDF infrastructure written in Rust. It renders PDFs from JSON or HTML
with print CSS, fills reusable templates with data, edits and secures existing PDFs, produces
accessible, archival and e-invoice PDFs, signs them with PAdES certificates, and runs
multi-signer electronic signature workflows. It runs as a CLI, an HTTP server you deploy,
a Rust library, or WebAssembly in the browser and at the edge, with SDKs for TypeScript,
Python, Go, PHP and Rust and an MCP server for AI agents. It is free to self-host.

This page lists all 59 capabilities, each with the guide that explains it. The
[capability matrix](capabilities.md) shows the interfaces that expose each one, and the
[machine-readable catalog](capabilities.json) has the same list for programs.

## Generate documents

- **[Native JSON documents, Flexbox and pagination](document-format.md)**. Describe a document as a typed JSON tree of pages, views, text, images and tables, laid out with Flexbox and absolute positioning and paginated with repeated headers, footers, page numbers and keep-together rules.
- **[HTML and print CSS to PDF](html.md)**. Render HTML with CSS Grid, Flexbox, tables, custom properties and SVG. Print long documents with named pages, running headings, same-page footnotes and generated page references.
- **[Typography: OpenType shaping, bidi text and hyphenation](typography.md)**. Shape text with OpenType features, lay out right-to-left and mixed-direction paragraphs, hyphenate by language and choose greedy, balanced or total-fit line breaking.
- **[Layout inspection and live preview](layout-report.md#inspection-report)**. Inspect the laid-out box tree, source map, resolved fonts, page-break decisions and timings as JSON, and preview a document or template live while you edit it.
- **[SVG and vector graphics](document-format.md#nodes)**. Draw inline SVG, vector paths, gradients and shadows as resolution-independent PDF graphics.
- **[Fixed-page drawing and append](document-format.md)**. Place text, images and shapes at exact coordinates on fixed pages, or append drawn pages to an existing layout, through POST /v1/draw.
- **[Custom fonts and fallback](guides/resources.md#choose-a-font-and-fallback)**. Embed and subset your own TrueType and OpenType fonts, register them per request or per server, and fall back automatically for characters a face lacks.
- **[Tables with repeated headers](document-format.md#nodes)**. Lay out native or HTML tables whose header rows repeat on every page, with column widths, colspan and rowspan, and tagged structure for screen readers.
- **[Barcodes and QR codes](verification.md#barcodes)**. Draw QR, PDF417, Data Matrix and Code 128 codes as sharp vectors, with values bound to template data.
- **[Charts](guides/charts.md)**. Draw bar, line, area, pie, donut and scatter charts from numbers in the document or template data, as vectors with selectable text.
- **[Bookmarks, links and metadata](document-format.md#structure-standards-and-anchors)**. Generate PDF bookmarks from headings, internal links and named destinations, external links, and document title, author, language and dates.
- **[Layout check with fix locations](layout-report.md)**. Check a document before writing it and get findings (content past the page, missing glyphs, cramped lines, stranded headings, low-resolution images, barcodes too small to scan) located by JSON Pointer, so a program or an AI agent can fix the right node.

## Templates

- **[Reusable templates with data binding](templates.md)**. Save a layout once as a versioned template and render it with JSON data from the CLI, the SDKs, MCP or POST /v1/templates/{id}/render; text, images, barcodes and charts bind to data fields and lists repeat per record.
- **[Versioned template registry](guides/template-registry.md)**. Store templates on the server from a directory or, with tenancy, as per-project revisions that are validated on upload, previewed, activated and rolled back; callers render the active revision by ID.
- **[Template catalog](catalog/index.md)**. Start from about 30 ready-to-use templates in a neutral design (invoices, receipts, quotes, statements, payslips, contracts, letters, reports, dashboards, shipping labels, certificates, tickets and badges), each with a preview, sample data, field descriptions and render commands.
- **[Visual template builder](guides/visual-templates.md)**. Compose a template from pages and blocks in the browser, bind blocks to sample data, add tables and conditional blocks, and download the PDF or save the template.

## PDF operations

- **[Merge PDFs](api/operations.md#merge-pdfs)**. Combine PDFs in order into one document, keeping tagged structure for accessible inputs and adding one bookmark per input.
- **[Stamps, watermarks and overlays on existing PDFs](api/operations.md#paint-marks-over-pdf-pages)**. Paint text, images, vector marks and barcodes over selected pages of an existing PDF (paid stamps, signature images, watermarks) without re-rendering it.
- **[Text editing in existing PDFs](edit-text.md)**. Change words, names and amounts in a PDF you already have: the new text keeps the font and color, and the line and paragraph around it move to fit.
- **[Rasterize PDFs and preview pages](api/operations.md#rasterize-an-existing-pdf)**. Render pages of any PDF, or of a document before it is written, to PNG images at a chosen scale.
- **[Fillable PDF forms (AcroForm)](guides/forms.md)**. Create text fields, checkboxes, radio buttons, dropdowns and signature fields from JSON or HTML; in Rust, fill, export and flatten an existing form's values.
- **[Permanent redaction](guides/redaction.md)**. Plan, preview and apply redaction of selected regions or text so the removed content is gone from the file, with batch runs and review reasons.
- **[PDF encryption and permissions](pdf-signatures.md#encrypt)**. Protect a finished PDF with AES-256 user and owner passwords and set printing, copying and editing permissions.
- **[Reorder, rotate, split and extract pages](pdf-operations.md)**. Reorder, duplicate, rotate, insert, extract and split pages of existing PDFs, in the browser packet builder or with the Rust and WebAssembly APIs.

## Standards and e-invoicing

- **[PDF/A and PDF/UA (accessible and archival PDFs)](standards.md)**. Generate tagged, accessible PDF/UA-1 and PDF/UA-2 and archival PDF/A-2b, 3b, 4 and 4f, alone or combined, with embedded attachments; outputs are checked with veraPDF in CI.
- **[Factur-X and ZUGFeRD e-invoices](guides/pdf-profiles.md#electronic-invoices)**. Embed CrossIndustryInvoice XML in a PDF/A-3b invoice for the MINIMUM, BASIC WL, BASIC, EN 16931 and EXTENDED profiles.
- **[Signed page verification codes](verification.md#verification-codes)**. Stamp every page with a signed code that identifies the document and its source, and check any code later with POST /v1/verify.

## Digital signatures

- **[Sign PDFs over HTTP, SDKs and MCP](pdf-signatures.md#sign-over-http)**. Apply a PAdES signature with the server's certificate through POST /v1/sign, every SDK and the MCP sign_pdf tool, with an optional visible signature.
- **[PAdES B-T, B-LT, B-LTA, certification and validation](pdf-signatures.md)**. Add RFC 3161 timestamps, OCSP and CRL revocation data and archive timestamps (B-T, B-LT, B-LTA), certify documents with DocMDP, renew archives, and validate signed PDFs offline.
- **[Sequential certificate approvals](guides/rust.md#collect-sequential-approvals)**. Collect several certificate signatures on one PDF in order, each in its own declared approval field and incremental revision.
- **[Keys in an HSM or cloud KMS](pdf-signatures.md#algorithms-and-trust)**. Sign with keys held in a PKCS#11 HSM, AWS KMS, Azure Key Vault or Google Cloud KMS, or hand the digest to a remote signer and finish the signature later.

## Electronic signing

- **[PressJet Sign: signing server with sender and signer pages](signing.md)**. Send an agreement to up to 32 signers in sequential or parallel stages from your own server, with a sender dashboard, signer pages, email invitations, recorded consent, and a sealed PDF with signed evidence.
- **[PressJet Cloud: self-hosted e-signature platform](cloud.md)**. Run a full electronic signature platform on your own infrastructure (it is self-hosted, not a hosted service): multi-document envelopes, signer, approver, witness, reader and copy roles, visual field placement, reminders, delegation, access codes, embedded signing, webhooks, envelope templates, bulk send, public forms, teams with SSO and MFA, an audit chain, and qualified signatures through CSC and eID Easy.
- **[Multi-document envelopes, roles and field placement](cloud/envelopes.md)**. Send up to 16 PDFs to up to 128 recipients as signers, approvers, witnesses, readers or copies, place eleven field types on the pages in the sender panel, and add reminders, deadlines, delegation and reassignment.
- **[Signer verification codes and identity checks](cloud/envelopes.md)**. Require an emailed one-time code or a private access code before a recipient opens an agreement, verify legal names with eID Easy, and ask for MFA again at the point of signing.
- **[Embedded signing](cloud/embedded-signing.md)**. Show the PressJet Cloud signing page inside your application in an iframe, restricted to your origins, and react to its postMessage events.
- **[Agreement webhooks, events and reports](cloud/webhooks-and-reports.md)**. Receive HMAC-signed webhooks when agreements change, with a delivery log and retries, follow a server-sent event stream, and export agreement reports.
- **[Envelope templates, bulk send, public forms and workflows](cloud/templates-and-bulk-send.md)**. Reuse documents, recipients and fields as versioned envelope templates, send one agreement per CSV row, publish forms anyone can sign, schedule sends and chain agreements with conditional workflows.
- **[Personal certificates, remote and qualified signatures](cloud/certificates.md)**. Let signers sign with their own certificate, a remote certificate through the Cloud Signature Consortium API, or advanced and qualified electronic signatures and ID cards through eID Easy.
- **[Teams, roles, single sign-on and billing](cloud/team-and-sign-in.md)**. Run workspaces for teams with roles and invitations, OIDC single sign-on, Google and Microsoft sign-in, MFA, scoped integration keys, monthly plan limits and Stripe billing.
- **[Audit chain, verification page and regulated records](cloud/security-and-compliance.md)**. Keep a tamper-evident audit chain with SIEM export, issue a completion certificate, offer a public page that verifies a completed PDF by its hash, set retention and legal hold, and turn on 21 CFR Part 11-style regulated records.
- **[Signing API: agreements in your own database](signing-library.md)**. Run multi-signer agreements without PressJet storing them: each call returns the sealed envelope state and the effects to perform, and your application keeps them in its own database (tested with PostgreSQL, MySQL, MongoDB and SQLite).
- **[Signed evidence and audit trail](signing-workflows.md)**. Seal each completed agreement with CMS-signed evidence of who reviewed, consented and decided, verifiable offline with the bundled verifier.

## Deploy and scale

- **[Durable jobs, batches and webhooks](durable-jobs.md)**. Render asynchronously with jobs that survive restarts, batches of up to 10,000 records merged or one file each, idempotency keys and signed completion webhooks.
- **[Saved documents](http-api.md#saved-documents)**. Keep a rendered PDF on the server with "store": true and fetch it later by ID, scoped to the caller's project.
- **[Multi-tenancy, quotas and usage](guides/tenancy.md)**. Serve many organizations from one deployment: projects, hashed API keys, plans with monthly quotas, daily usage, and stored template revisions managed through an admin API.
- **[Render tickets for browsers](guides/render-tickets.md)**. Let a web page render or download a PDF directly from your server with a short-lived, single-use ticket instead of an API key.
- **[PDF storage on S3, disk or PostgreSQL](durable-jobs.md#where-pdfs-are-kept)**. Keep job, batch and saved-document PDFs in any S3-compatible bucket (AWS S3, MinIO), on the filesystem or in PostgreSQL, with presigned downloads.
- **[Docker, Kubernetes, Helm and Vercel](self-hosting.md)**. Deploy one container image with Docker or Compose, on Kubernetes with a Helm chart (ingress, autoscaling, metrics, network policy), or on Vercel; scale API and worker processes separately.
- **[Metrics, health checks and limits](self-hosting.md#observability)**. Expose Prometheus metrics, health and readiness probes, request IDs and Server-Timing, and bound every request by size, time, concurrency and per-key rate limits.

## SDKs, browser and agents

- **[react-pdf compatibility](migrations/react-pdf.md)**. Render existing react-pdf components with @pressjet/wasm/react-pdf, in the browser or Node, without rewriting them.
- **[MCP server, Agent Skill and Claude Code plugin](agents/README.md)**. Give coding agents PressJet tools over MCP (stdio or HTTP) to check, render, preview, merge and sign documents, plus an Agent Skill and a Claude Code plugin; one installer connects Claude Code, Codex and Cursor.
- **[WebAssembly renderer with React, Preact, Vue and Svelte](guides/browser.md)**. Render PDFs in the browser, Node and edge workers with @pressjet/wasm, including components from React, Preact, Vue and Svelte.
- **[Command-line tool](cli.md)**. Render, check, inspect, merge, redact, flatten forms, validate signatures, issue keys and run the server or MCP from one pressjet binary for Linux and macOS.
- **[SDKs for TypeScript, Python, Go and PHP](sdks.md)**. Call the HTTP API from TypeScript (with JSX components and a local renderer), Python (sync and async), Go and PHP with typed builders, typed errors, timeouts and retries.
- **[Rust SDK in your process](guides/rust.md)**. Render, sign, redact and fill forms inside a Rust process with the pressjet crate, without a server.

## Tools

- **[Browser playground](quickstart.md)**. Render JSON or HTML to PDF in the browser and compare both authoring paths, with no install.
- **[Local console](guides/local-console.md)**. Manage keys, organizations, projects, template revisions with a preview, usage, saved documents and batches from a local web console.
- **[VS Code live preview](guides/vscode.md)**. Preview a document or template live in VS Code as you save, and jump from a page to the source that produced it.

## What PressJet does not do

PressJet does not run JavaScript in documents, load web pages by URL, or convert Office files.
It does not convert existing PDFs to PDF/A or PDF/UA; it generates conforming PDFs. Signing
invitations are sent by email (SMTP), not SMS, and the signing pages are in English. PressJet
is self-hosted: there is no hosted PressJet service yet. See [compatibility](compatibility.md)
for the CSS and runtime boundaries.
