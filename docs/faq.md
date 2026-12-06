# Frequently asked questions

Short answers about what PressJet does and does not do. Each one links to the guide with the
details. The [FAQ page on pressjet.dev](https://pressjet.dev/faq/) has the same answers.

## What is PressJet?

PressJet is self-hosted PDF infrastructure written in Rust. It renders PDFs from JSON or HTML with print CSS without a browser, fills reusable templates with data, merges, stamps, redacts, encrypts and fills forms in existing PDFs, produces PDF/A, PDF/UA and Factur-X files, signs PDFs with PAdES certificates, and runs multi-signer electronic signature workflows. It runs as a CLI, an HTTP server, a Rust library or WebAssembly, with SDKs for TypeScript, Python, Go, PHP and Rust and an MCP server for AI agents.

[Read more](features.md)

## Does PressJet have templates?

Yes. A template is a JSON layout whose text, images, barcodes and charts bind to data fields and whose lists repeat across pages. Render templates with the CLI, every SDK, MCP or POST /v1/templates/{id}/render; store them on the server in a directory or a versioned registry with preview, activation and rollback; render up to 10,000 records in one batch; design them in the visual template builder in the browser, or start from the template catalog of about 30 ready-made templates with previews, sample data and render commands.

[Read more](templates.md)

## Can PressJet replace Docusign for electronic signatures?

For many teams, yes, on their own infrastructure. PressJet Cloud sends envelopes of up to 16 PDFs to up to 128 recipients with signer, approver, witness, reader and copy roles, with reminders, deadlines, delegation, email and access codes, embedded signing, signed webhooks, envelope templates, CSV bulk send, public forms, teams with OIDC single sign-on and MFA, an audit chain, PAdES B-LTA seals, and advanced and qualified signatures through eID Easy and CSC. It does not send SMS or offer mobile apps, and it is self-hosted rather than managed.

[Read more](signing-workflows.md)

## Can I keep signing data in my own database?

Yes, with the Signing API. PressJet processes each step of an agreement and returns its sealed state and the effects to perform; your application stores the state in its own database and sends the notifications. No adapter is needed: any database that saves a JSON value under a key with a version check works. The flow is tested in CI with PostgreSQL, MySQL and MongoDB, and a runnable example uses SQLite.

[Read more](integrations/databases.md)

## Does PressJet need a headless browser or run JavaScript?

No. PressJet compiles HTML and print CSS into its own layout engine, the same one that renders JSON documents. It does not start a browser, run page JavaScript or fetch URLs, which keeps renders fast, predictable and safe for untrusted input. To print live web pages that need JavaScript, use a browser-based tool.

[Read more](html.md)

## Is PressJet free? What is the license?

PressJet is free to self-host, including for commercial products that render their own documents. The engine and server use the Functional Source License (FSL-1.1-ALv2), which forbids offering PressJet as a competing hosted service and turns each release into Apache 2.0 two years after it is published. The SDKs, specifications and documentation are Apache 2.0.

[Read more](licensing.md)

## Is there a hosted PressJet service?

Not yet. PressJet runs on your infrastructure: Docker, Docker Compose, Kubernetes with a Helm chart, Vercel, or the Linux and macOS binaries. Despite its name, PressJet Cloud is a signing platform you deploy yourself, not a hosted service.

[Read more](self-hosting.md)

## Which languages and runtimes does PressJet support?

SDKs for TypeScript and JavaScript (with JSX components and a local renderer), Python (sync and async), Go and PHP call the HTTP API; the Rust crate runs in your process; and the WebAssembly renderer runs in browsers, Node.js and edge workers, with adapters for React, Preact, Vue, Svelte and react-pdf components. The CLI runs on Linux and macOS, and on Windows through WSL 2.

[Read more](sdks.md)

## Which PDF standards does PressJet produce?

PDF/A-2b, PDF/A-3b, PDF/A-4 and PDF/A-4f for archiving, PDF/UA-1 and PDF/UA-2 for accessibility, alone or combined, and Factur-X and ZUGFeRD e-invoices. Outputs are validated with veraPDF in CI. PressJet does not produce PDF/X and does not convert existing PDFs to PDF/A.

[Read more](standards.md)

## Can PressJet edit existing PDFs?

Yes. Over HTTP, the SDKs and the CLI it merges PDFs, paints stamps, signature images and watermarks over pages, rasterizes pages to images, encrypts with AES-256 and permissions, and signs. The CLI and Rust also redact content permanently and flatten forms, and Rust fills form fields. Reordering, rotating, splitting and extracting pages run in the browser packet builder, Rust and WebAssembly.

[Read more](pdf-operations.md)

## What digital signatures does PressJet support?

PAdES B-B, B-T, B-LT and B-LTA with RSA, RSA-PSS and ECDSA, DocMDP certification, sequential approvals, archive renewal and offline validation, with RFC 3161 timestamps and OCSP or CRL data embedded for long-term validation. The server signs with a PKCS#12 certificate; the Rust SDK can also use keys in a PKCS#11 HSM, AWS KMS, Azure Key Vault or Google Cloud KMS, or a remote signer.

[Read more](pdf-signatures.md)

## Can AI agents use PressJet?

Yes. The MCP server (stdio or HTTP) lets an agent check, render, preview, merge and sign documents, the layout check returns each problem with a JSON Pointer to the node to fix, and an Agent Skill and Claude Code plugin teach the format. One command installs the CLI and connects it to Claude Code, Codex and Cursor: curl -fsSL https://pressjet.dev/install.sh | sh.

[Read more](agents/README.md)

## How fast is PressJet?

On a 500-item invoice over HTTP, PressJet took a median 52.73 ms from JSON and 108.21 ms from HTML, with about 26 MiB of memory. In the same run Gotenberg took 536.87 ms, Browserless Chromium 804.84 ms, WeasyPrint 2,419.25 ms and react-pdf 2,524.93 ms. The method, versions and raw data are published so you can reproduce them.

[Read more](performance.md)

## How does PressJet compare with Gotenberg, Forme, WeasyPrint or react-pdf?

PressJet renders without a browser like Forme and WeasyPrint, and adds templates with a versioned registry, PDF operations, Factur-X, PAdES B-LTA and electronic signature workflows. Gotenberg converts Office files and live web pages, which PressJet does not; Forme offers a managed API and an MIT license. Each comparison page says where the alternative is the better choice.

[Read more](comparison.md)

## What does PressJet not do?

It does not run JavaScript or load web pages by URL, convert Office or Markdown files, convert existing PDFs to PDF/A or PDF/UA, produce PDF/X, send SMS, offer SAML sign-in or a hosted service, or show its signing pages in languages other than English.

[Read more](features.md#what-pressjet-does-not-do)

## Is PressJet ready for production?

PressJet is in public beta (Beta 9). Every feature in the documentation ships in the release image and packages, with automated tests and published benchmarks. APIs can still change between betas, so pin a version and read the changelog before upgrading.

[Read more](changelog.md)

## Where can I ask questions or report a bug?

Ask questions and share ideas in GitHub Discussions at https://github.com/tonysantana1492/pressjet/discussions, and report bugs in GitHub Issues at https://github.com/tonysantana1492/pressjet/issues.

[Read more](index.md)

