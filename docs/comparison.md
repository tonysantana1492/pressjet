# Compare PDF and signature infrastructure

This comparison uses published upstream product documentation checked on December 4, 2026.
Capabilities depend on the version, runtime and deployment. The benchmark section identifies
the separately pinned versions that the repository measured.

## Document generation and processing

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

## Electronic agreements

| Tool | Model and integration | Security and evidence scope |
| --- | --- | --- |
| SignuDoc (NYLLON SOFTWARE) | Official GitHub upstream documents an MIT-licensed app deployed under the organization's Vercel account, with an upload/field authoring UI, sender and signer pages, Postgres/Neon, Vercel Blob and Resend in its Vercel setup. Its upstream API supports bearer keys, an OpenAPI description, one PDF per envelope, order or parallel groups, signed webhooks, embedded signing, idempotency and optional access/email code checks. [Upstream](https://github.com/NYLLON-SOFTWARE/SignuDoc) · [Current API guide](https://github.com/NYLLON-SOFTWARE/SignuDoc/blob/main/docs/api.md) | Upstream documents a hash-chained audit log, organization PAdES sealing, a verification page, an optional TSA and best-effort long-term validation, conditional external-provider signatures and that operators validate their deployment. B-LTA depends on configured services and evidence availability. [Self-hosting and PAdES](https://github.com/NYLLON-SOFTWARE/SignuDoc/blob/main/docs/self-hosting.md#signed-pdfs-and-the-seal) |
| Docusign eSignature | Managed agreement service with envelope REST API, SDK examples, multiple documents per envelope, embedded and remote signing and Connect status webhooks. [eSignature API](https://developers.docusign.com/docs/esign-rest-api/esign101/) · [Embedded signing](https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/embedding/embedded-signing) · [Connect](https://developers.docusign.com/platform/webhooks) | Docusign documents signer authentication options, with responsibilities on the integrating app for embedded signing. The service publishes a Trust Center with security/compliance claims under its own scopes; product, configuration and plan matter. [Embedded authentication](https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/embedding/embedded-signing) · [Trust Center](https://www.docusign.com/trust/compliance) |

PressJet Sign and PressJet Cloud include sender and signer pages, multi-document envelopes, roles, embedded signing, webhooks and sealed evidence. The separate
storage-neutral interface returns authenticated state and effects so an existing application
can own its database, identity, UI, delivery and retention. A managed platform or packaged
signing application handles more of that workflow. The SignuDoc row refers to the named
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
