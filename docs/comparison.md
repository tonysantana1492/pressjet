# Compare PressJet with alternatives

PressJet is self-hosted PDF infrastructure in Rust: it renders JSON or HTML without a browser,
fills reusable templates, edits, secures and signs PDFs, and runs electronic signature
workflows. This page compares it with document generators and with electronic signature
services, feature by feature, and links to a page for each alternative that says where each
one is the better choice.

**How to read the tables.** "Yes" for another tool means its own documentation, checked on
December 4, 2026 and cited in the [sources](#sources-document-generation-and-processing) below,
describes the capability. "—" means that documentation does not mention it; it does not prove
the tool cannot do it. Versions and deployment matter, so test your own documents.

| Alternative | Compare |
| --- | --- |
| Forme | [PressJet vs Forme](vs/forme.md) |
| Gotenberg | [PressJet vs Gotenberg](vs/gotenberg.md) |
| Puppeteer, Playwright and Browserless | [PressJet vs headless Chrome](vs/chromium.md) |
| WeasyPrint | [PressJet vs WeasyPrint](vs/weasyprint.md) |
| react-pdf | [PressJet vs react-pdf](vs/react-pdf.md) |
| DocRaptor | [PressJet vs DocRaptor](vs/docraptor.md) |
| Docusign eSignature | [PressJet vs Docusign](vs/docusign.md) |
| SignuDoc | [PressJet vs SignuDoc](vs/signudoc.md) |

## Document generation feature matrix

| Capability | PressJet | Forme | Gotenberg | WeasyPrint | Headless Chrome | react-pdf | DocRaptor |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Input | JSON document tree, HTML with print CSS | HTML/CSS, JSX, JSON templates | URL, HTML, Markdown, Office files | HTML/CSS | Any web page | React components | HTML/CSS |
| Needs a browser | No | No | Yes, Chromium | No | Yes | No | No (Prince) |
| Runs page JavaScript | No, by design | — | Yes | — | Yes | — | Opt-in |
| [Reusable templates with data](templates.md) | Yes: CLI, SDKs, MCP, stored by ID, versioned registry, batches | Yes: inline or stored compiled templates | — | — | — | Components | — |
| [Visual template builder](guides/visual-templates.md) | Yes, in the browser | — | — | — | — | — | — |
| React, Preact, Vue, Svelte components | Yes, through WebAssembly; react-pdf adapter | Yes | — | — | Any web framework | React | — |
| Runs in the browser or at the edge | Yes, WebAssembly | Yes, WebAssembly | — | — | — | Yes | — |
| Self-hosted HTTP API | Yes | Yes | Yes | — | Browserless | — | — |
| Managed hosted service | Not yet | Yes | — | — | Browserless | — | Yes |
| [Merge PDFs](api/operations.md#merge-pdfs) | Yes | Yes | Yes | — | — | — | — |
| [Stamps and watermarks on existing PDFs](api/operations.md#paint-marks-over-pdf-pages) | Yes | — | — | — | — | — | — |
| [Redaction](guides/redaction.md) | Yes | Yes | Yes | — | — | — | — |
| [Encryption](pdf-signatures.md#encrypt) | Yes, AES-256 | — | Yes | — | — | — | — |
| [Rasterize to images](api/operations.md#rasterize-an-existing-pdf) | Yes | Yes | — | — | — | — | — |
| [Fillable forms](document-format.md#fillable-fields) | Yes, create; fill and flatten in Rust | — | — | Yes | — | Yes | — |
| [PDF/A](standards.md) | 2b, 3b, 4, 4f | 2, 3, 4 | Yes, including conversion | Yes | — | — | Yes |
| [PDF/UA](standards.md) | UA-1, UA-2 | UA-1, UA-2 | Yes, including remediation | Yes | — | — | Yes |
| Convert an existing PDF to PDF/A or PDF/UA | No | — | Yes | — | — | — | — |
| PDF/X | No | — | — | — | — | — | Yes |
| [Factur-X and ZUGFeRD](guides/pdf-profiles.md#electronic-invoices) | Yes | — | — | — | — | — | — |
| [PAdES signatures](pdf-signatures.md) | B-B to B-LTA, validation, HSM and cloud KMS keys | X.509 certification | Sign | — | — | — | — |
| [Barcodes and QR codes](verification.md#barcodes) | Yes | — | — | — | — | — | — |
| [Charts](guides/charts.md) | Yes | — | — | — | — | — | — |
| [Layout check with fix locations](layout-report.md) | Yes | — | — | — | — | — | — |
| [Hyphenation and optimal line breaking](typography.md) | Yes | — | — | — | — | Yes | — |
| [MCP server for AI agents](agents/README.md) | Yes: check, render, preview, merge, sign | Yes: schema, template render, JSX | — | — | — | Docs search | — |
| SDKs | TypeScript, Python, Go, PHP, Rust | JavaScript, Python | HTTP | Python | Node.js | JavaScript | HTTP |
| License | [FSL-1.1-ALv2](licensing.md), Apache 2.0 after two years; SDKs Apache 2.0 | MIT | — | — | — | — | Commercial |

## Electronic signature feature matrix

PressJet offers three [signing modes](signing-workflows.md); the PressJet column describes
PressJet Cloud unless it says otherwise.

| Capability | PressJet | Docusign eSignature | SignuDoc |
| --- | --- | --- | --- |
| Where it runs | Your infrastructure | Managed service | Your Vercel account |
| Envelope REST API with OpenAPI | Yes | REST API | Yes |
| [Multiple documents per envelope](cloud/envelopes.md) | Up to 16 PDFs, 128 recipients | Yes | One PDF |
| Sequential and parallel signing | Yes | — | Yes |
| Sender and signer pages with field placement | Yes | — | Yes |
| [Embedded signing](cloud/embedded-signing.md) | Yes | Yes | Yes |
| [Signed webhooks](cloud/webhooks-and-reports.md) | Yes, with delivery log and retries | Connect webhooks | Yes |
| Idempotent requests | Yes | — | Yes |
| [Email codes and access codes](cloud/envelopes.md) | Yes | Signer authentication options | Optional |
| [eID identity checks, CSC remote and qualified signatures](cloud/certificates.md) | Yes, through eID Easy and CSC | — | Conditional external providers |
| [Hash-chained audit log](cloud/security-and-compliance.md) | Yes, with SIEM export | — | Yes |
| Organization PAdES seal | Up to B-LTA | — | Yes, B-LTA depending on services |
| [Public verification page](cloud/security-and-compliance.md) | Yes | — | Yes |
| [Envelope templates, bulk send, public forms](cloud/templates-and-bulk-send.md) | Yes | — | — |
| [Teams, SSO and billing](cloud/team-and-sign-in.md) | Yes: roles, OIDC, Google, Microsoft, MFA, Stripe | — | — |
| [Keep agreements in your own application database](signing-library.md) | Yes, with the Signing API | No, stored by Docusign | Its own Postgres deployment |
| SMS delivery, mobile apps, in-person signing | No | — | — |

## Sources: document generation and processing

| Tool | Architecture, authoring and integration | Operational or functional boundary |
| --- | --- | --- |
| Forme | MIT-licensed Rust engine, native and WASM builds. Print HTML/CSS and React, Preact, Vue and Svelte components. Its self-hosted Docker API renders inline or stored compiled JSON templates and also documents X.509 certification, redaction, merge and rasterization. The hosted API adds stored resources and asynchronous jobs. [Upstream](https://github.com/danmolitor/forme) · [Self-hosting](https://docs.formepdf.com/self-hosting) · [Hosted API](https://www.formepdf.com/html-to-pdf-api) | Optional bearer auth on the self-hosted API. Its HTML/CSS support is a documented subset. Forme advertises PDF/A-2/3/4 and PDF/UA-1/2 fixture validation with veraPDF. Its MCP package exposes schema discovery, template render and custom JSX rendering. Its home page documents in-process Python WASI via Wasmtime, with narrower local bindings than JavaScript. [Engine and profiles](https://www.formepdf.com/) · [MCP package authors' README](https://www.npmjs.com/package/@formepdf/mcp?activeTab=dependents) |
| Gotenberg 9.x | Docker HTTP API with Chromium for URL, HTML and Markdown conversion, LibreOffice for Office files, and a Go PDF engine for manipulation. PDF stages include merge, redact, encrypt and sign, alongside PDF/A and PDF/UA remediation and validation routes. [Architecture](https://gotenberg.dev/docs/about) · [Routes](https://gotenberg.dev/docs/getting-started/routes) | Version 9 docs cover optional basic authentication or OIDC, TLS, outbound restrictions and resource settings. The Chromium route executes page scripts and can retrieve URLs. [Deployment security](https://gotenberg.dev/docs/operate/secure) |
| react-pdf | The generator here is `@react-pdf/renderer` by diegomura. Browser and server use React document components; pagination, dynamic content, navigation and forms are documented. Knuth–Plass line breaking and default English hyphenation are documented with a custom callback. [Upstream](https://github.com/diegomura/react-pdf) · [Advanced](https://react-pdf.org/docs/v4/advanced) · [Hyphenation](https://react-pdf.org/docs/v4/advanced/hyphenation) | Its hosted MCP endpoint searches and reads documentation, while applications invoke the renderer using React. This is an embedded renderer and upstream supplies Node APIs and deployment examples. [MCP tools](https://react-pdf.org/docs/v4/mcp) |
| WeasyPrint | Browserless HTML/CSS print engine with Python API and CLI, Pango/fontconfig and embedded font subsetting. Supports print CSS, links, bookmarks, forms, PDF/A and PDF/UA output. [Features](https://doc.courtbouillon.org/weasyprint/stable/api_reference.html#supported-features) · [Installation](https://doc.courtbouillon.org/weasyprint/stable/first_steps.html#installation) | Accepts files and URLs via its fetcher. Upstream documents containment of untrusted input and customization of URL access. It leaves PDF/A and PDF/UA validation to the user. [Security](https://doc.courtbouillon.org/weasyprint/stable/first_steps.html#security) · [PDF features](https://doc.courtbouillon.org/weasyprint/stable/api_reference.html#pdf) |
| Puppeteer | Programmatic browser control with `Page.pdf()` and print CSS. An app can navigate, wait for assets or application readiness, let scripts run and print the resulting document. [PDF guide](https://pptr.dev/guides/pdf-generation) · [Page.pdf](https://pptr.dev/api/puppeteer.page.pdf) | Application runs or connects to a browser and owns the session lifecycle and its security policy. Chromium sandbox setup depends on the deployment. [Troubleshooting](https://pptr.dev/troubleshooting) |
| Browserless | Remote browser service that exposes a JSON REST PDF endpoint for HTML or URL input and browser automation connections. Managed offering and self-hosted images exist. [PDF API](https://docs.browserless.io/rest-apis/pdf-api) · [Upstream](https://github.com/browserless/browserless) | Self-hosted configuration has client authentication, concurrency and queue settings. The November benchmark used the pinned local Chromium container and cannot describe hosted latency. [Container configuration](https://docs.browserless.io/enterprise/docker/config) |
| Dompdf | In-process PHP HTML-to-PDF library, with mostly CSS 2.1 layout, dependency-manager installation and local assets. [Upstream](https://github.com/dompdf/dompdf) | Its documented limitations include flexbox, grid and page fragmentation of table cells. Remote resources require explicit enablement; local resource paths are constrained by chroot configuration. [Usage and limitations](https://github.com/dompdf/dompdf#limitations-known-issues) |
| jsPDF | JavaScript library for browser or Node. The benchmark uses coordinate-based drawing plus the separate AutoTable plugin for table pagination. [Upstream](https://github.com/parallax/jsPDF) · [AutoTable](https://github.com/simonbengtsson/jsPDF-AutoTable) | jsPDF also documents an optional HTML method with additional dependencies; the benchmark does not use that route. Upstream advises sanitizing input. [Optional dependencies and security](https://github.com/parallax/jsPDF) |
| DocRaptor | Managed HTTP HTML-to-PDF API using Prince, with documented pagination options and PDF/A, PDF/UA and PDF/X profile selections. [API options](https://docraptor.com/documentation/api/parameters) | JavaScript is opt-in, with vendor and Prince execution paths and different compatibility. The workload runs through a hosted HTTP service. [JavaScript behavior](https://docraptor.com/documentation/article/1067832-enabling-javascript) |

PressJet combines a directly authored, validated JSON tree with a native print HTML compiler,
portable rendering targets and structured layout and inspection reports. This combination fits
document pipelines that own their source data and want to validate it before writing PDFs.
Forme overlaps substantially across the native and WASM, template, framework and self-hosted
surfaces and documents its own layout trade-offs. Chromium-based paths handle live web pages,
JavaScript and browser-specific CSS behavior. Gotenberg also converts Office files. WeasyPrint
offers a direct Python print API, and react-pdf offers component authoring and custom hyphenation.
Compare your actual templates and required PDF output before changing renderers.
[PressJet rendering](rendering.md) · [Migration guides](migrate-to-pressjet.md)

## Sources: electronic agreements

| Tool | Model and integration | Security and evidence scope |
| --- | --- | --- |
| SignuDoc (NYLLON SOFTWARE) | Official GitHub upstream documents an MIT-licensed app deployed under the organization's Vercel account, with an upload/field authoring UI, sender and signer pages, Postgres/Neon, Vercel Blob and Resend in its Vercel setup. Its upstream API supports bearer keys, an OpenAPI description, one PDF per envelope, order or parallel groups, signed webhooks, embedded signing, idempotency and optional access/email code checks. [Upstream](https://github.com/NYLLON-SOFTWARE/SignuDoc) · [Current API guide](https://github.com/NYLLON-SOFTWARE/SignuDoc/blob/main/docs/api.md) | Upstream documents a hash-chained audit log, organization PAdES sealing, a verification page, an optional TSA and best-effort long-term validation, conditional external-provider signatures and that operators validate their deployment. B-LTA depends on configured services and evidence availability. [Self-hosting and PAdES](https://github.com/NYLLON-SOFTWARE/SignuDoc/blob/main/docs/self-hosting.md#signed-pdfs-and-the-seal) |
| Docusign eSignature | Managed agreement service with envelope REST API, SDK examples, multiple documents per envelope, embedded and remote signing and Connect status webhooks. [eSignature API](https://developers.docusign.com/docs/esign-rest-api/esign101/) · [Embedded signing](https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/embedding/embedded-signing) · [Connect](https://developers.docusign.com/platform/webhooks) | Docusign documents signer authentication options, with responsibilities on the integrating app for embedded signing. The service publishes a Trust Center with security/compliance claims under its own scopes; product, configuration and plan matter. [Embedded authentication](https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/embedding/embedded-signing) · [Trust Center](https://www.docusign.com/trust/compliance) |

PressJet Sign and PressJet Cloud include sender and signer pages, multi-document envelopes, roles, embedded signing, webhooks and sealed evidence. The
Signing API returns authenticated state and effects so an existing application can own its
database, identity, UI, delivery and retention. PressJet is self-hosted; a managed service such
as Docusign also operates the infrastructure for you. The SignuDoc row refers to the named
open-source repository. [PressJet signing workflows](signing-workflows.md)

## Compare the measurements by workload

The [warm HTTP invoice run](performance.md#warm-http-renders) includes Gotenberg, Browserless,
Dompdf, jsPDF, react-pdf and WeasyPrint. It checks equivalent invoice content and measures
different authoring paths and adapters. The [paired Forme trials](../bench/results/forme-2026-11-30/README.md)
test different fixtures across CLI, WASM and Chrome. PressJet Beta 6 had the lower observed
Node/WASM median for the 500-line invoice. Forme had the lower median for the one-line
CLI invoice and for the Anvil and Sparksuite Node/WASM templates (the Sparksuite paired
median was near parity). The Chrome PDF/UA-2 comparison's interval covered
parity and both outputs passed veraPDF. [Forme's published corpus](https://parity.formepdf.com/)

The repository contains no matched SignuDoc or Docusign benchmark. Browserless results here
come from a local Chromium container. Use the workload, adapters, versions and resource settings
in the [performance guide](performance.md) when citing a result.
