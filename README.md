# PressJet

**Native Rust infrastructure for generating, inspecting, processing and signing PDFs.**
Render a declarative JSON document or print-ready HTML on your server, from a local CLI,
in a Rust process, or in a browser or edge worker through WebAssembly.

[Documentation](docs/index.md) · [Install Beta 9](docs/beta.md) · [Playground](https://pressjet.dev/playground/) · [Release availability](docs/release-notes.md)

## What you can build

- **Paginated documents.** Generate invoices, contracts, statements and reports with reusable
  templates, Flexbox and a print CSS Grid subset, repeated table headers, embedded fonts and vector graphics.
  The native HTML compiler handles a defined print CSS subset and uses the same layout engine
  as JSON. [Rendering engine](docs/rendering.md) · [Typography](docs/typography.md) · [HTML and CSS](docs/html.md)
- **Document workflows for AI agents.** Give an agent a schema, a reusable template and a render
  loop. It can validate the input, locate layout problems by JSON Pointer and inspect the output
  with the CLI or MCP. [AI and agents](docs/agents/README.md)
- **PDF processing and compliance workflows.** Merge and rasterize PDFs and request archival
  or accessibility profiles. Beta 9 includes form and redaction tools, PDF overlays,
  expanded signing and encryption. [PDF operations](docs/pdf-operations.md) · [Standards](docs/standards.md)
- **Signing in your application.** Send agreements for signature with **PressJet Sign**
  (sender and signer pages, sequential or parallel signers, sealed PDF and evidence) and
  **PressJet Cloud** (multi-document envelopes, roles, reminders, embedded signing, webhooks,
  envelope templates, bulk send, SSO). The **Signing API** keeps agreements in your own database.
  PAdES B-B to B-LTA signing, timestamping and validation are built in. [Electronic signing](docs/signing-workflows.md) · [Digital signatures](docs/pdf-signatures.md)

## Everything it does

<!-- BEGIN GENERATED FEATURES -->

PressJet has 58 capabilities in 9 areas. [Everything PressJet does](docs/features.md) describes each one.

- **Generate documents:** [Native JSON documents, Flexbox and pagination](docs/document-format.md), [HTML and print CSS to PDF](docs/html.md), [Typography: OpenType shaping, bidi text and hyphenation](docs/typography.md), [Layout inspection and live preview](docs/layout-report.md#inspection-report), [SVG and vector graphics](docs/document-format.md#nodes), [Fixed-page drawing and append](docs/document-format.md), [Custom fonts and fallback](docs/guides/resources.md#choose-a-font-and-fallback), [Tables with repeated headers](docs/document-format.md#nodes), [Barcodes and QR codes](docs/verification.md#barcodes), [Charts](docs/guides/charts.md), [Bookmarks, links and metadata](docs/document-format.md#structure-standards-and-anchors), [Layout check with fix locations](docs/layout-report.md)
- **Templates:** [Reusable templates with data binding](docs/templates.md), [Versioned template registry](docs/guides/template-registry.md), [Starter templates](docs/examples/index.md), [Visual template builder](docs/guides/visual-templates.md)
- **PDF operations:** [Merge PDFs](docs/api/operations.md#merge-pdfs), [Stamps, watermarks and overlays on existing PDFs](docs/api/operations.md#paint-marks-over-pdf-pages), [Rasterize PDFs and preview pages](docs/api/operations.md#rasterize-an-existing-pdf), [Fillable PDF forms (AcroForm)](docs/document-format.md#fillable-fields), [Permanent redaction](docs/guides/redaction.md), [PDF encryption and permissions](docs/pdf-signatures.md#encrypt), [Reorder, rotate, split and extract pages](docs/pdf-operations.md)
- **Standards and e-invoicing:** [PDF/A and PDF/UA (accessible and archival PDFs)](docs/standards.md), [Factur-X and ZUGFeRD e-invoices](docs/guides/pdf-profiles.md#electronic-invoices), [Signed page verification codes](docs/verification.md#verification-codes)
- **Digital signatures:** [Sign PDFs over HTTP, SDKs and MCP](docs/pdf-signatures.md#sign-over-http), [PAdES B-T, B-LT, B-LTA, certification and validation](docs/pdf-signatures.md), [Sequential certificate approvals](docs/guides/rust.md#collect-sequential-approvals), [Keys in an HSM or cloud KMS](docs/pdf-signatures.md#algorithms-and-trust)
- **Electronic signing:** [PressJet Sign: signing server with sender and signer pages](docs/signing.md), [PressJet Cloud: self-hosted e-signature platform](docs/cloud.md), [Multi-document envelopes, roles and field placement](docs/cloud/envelopes.md), [Signer verification codes and identity checks](docs/cloud/envelopes.md), [Embedded signing](docs/cloud/embedded-signing.md), [Agreement webhooks, events and reports](docs/cloud/webhooks-and-reports.md), [Envelope templates, bulk send, public forms and workflows](docs/cloud/templates-and-bulk-send.md), [Personal certificates, remote and qualified signatures](docs/cloud/certificates.md), [Teams, roles, single sign-on and billing](docs/cloud/team-and-sign-in.md), [Audit chain, verification page and regulated records](docs/cloud/security-and-compliance.md), [Signing API: agreements in your own database](docs/signing-library.md), [Signed evidence and audit trail](docs/signing-workflows.md)
- **Deploy and scale:** [Durable jobs, batches and webhooks](docs/durable-jobs.md), [Saved documents](docs/http-api.md#saved-documents), [Multi-tenancy, quotas and usage](docs/guides/tenancy.md), [Render tickets for browsers](docs/guides/render-tickets.md), [PDF storage on S3, disk or PostgreSQL](docs/durable-jobs.md#where-pdfs-are-kept), [Docker, Kubernetes, Helm and Vercel](docs/self-hosting.md), [Metrics, health checks and limits](docs/self-hosting.md#observability)
- **SDKs, browser and agents:** [react-pdf compatibility](docs/migrations/react-pdf.md), [MCP server, Agent Skill and Claude Code plugin](docs/agents/README.md), [WebAssembly renderer with React, Preact, Vue and Svelte](docs/guides/browser.md), [Command-line tool](docs/beta.md), [SDKs for TypeScript, Python, Go and PHP](docs/sdks.md), [Rust SDK in your process](docs/guides/rust.md)
- **Tools:** [Browser playground](docs/quickstart.md), [Local console](docs/self-hosting.md#try-the-local-console), [VS Code live preview](docs/sdks.md)

<!-- END GENERATED FEATURES -->

## Generate a PDF

Start the Beta 9 server with Docker:

```sh
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY \
  ghcr.io/tonysantana1492/pressjet:0.1.0-beta.9
```

In a shell with the same key, render a print document:

```sh
curl --fail-with-body http://127.0.0.1:8080/v1/html \
  -H "Authorization: Bearer $PRESSJET_API_KEY" \
  -H "Content-Type: application/json" \
  --data '{"version":1,"html":"<h1>Invoice 42</h1><p>Balance due: $120.00</p>"}' \
  -o invoice.pdf
```

Use the [JSON quickstart](docs/quickstart.md#render-a-native-json-document) for fine-grained layout control or the
[versioned install guide](docs/beta.md) for CLI and package downloads.

## Choose your runtime

| Runtime | Integration |
| --- | --- |
| Rust | [In-process SDK](docs/guides/rust.md) and lower-level crates |
| JavaScript and TypeScript | [HTTP SDK and local Linux renderer](docs/sdks.md) |
| Python, Go and PHP | [HTTP SDKs](docs/sdks.md) |
| Browser, Node.js and edge workers | [WebAssembly SDK](docs/guides/browser.md), including React, Preact, Vue and Svelte adapters |
| Any HTTP client | [OpenAPI 3.1](spec/openapi.yaml) and [self-hosted Docker or Kubernetes](docs/self-hosting.md) |
| Local tools and agents | [CLI, Agent Skill and MCP](docs/agents/README.md) |

GitHub Releases, the server image, PyPI, npm, crates.io and the Go module are at **Beta 9**. Check the [release notes](docs/release-notes.md) and
[capability matrix](docs/capabilities.md) before choosing an install path.

## Evaluate PressJet

The benchmark corpus records CLI, HTTP and WebAssembly measurements, independent output checks and
raw samples for its tested workloads. The agent studies cover tokens, wall time and output checks.
[Performance and reproduction](docs/performance.md) · [Alternatives and trade-offs](docs/comparison.md)

[Architecture](docs/architecture.md) · [Security policy](SECURITY.md) · [Licensing](docs/licensing.md) · [Contributing](CONTRIBUTING.md) · [Sponsor](https://github.com/sponsors/tonysantana1492)
