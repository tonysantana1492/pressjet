<p align="center">
  <a href="https://pressjet.dev">
    <img src="web/pressjet-icon.svg" width="112" height="112" alt="PressJet">
  </a>
</p>

<h1 align="center">PressJet</h1>

<p align="center">
  <strong>Native Rust infrastructure for generating, inspecting, processing and signing PDFs.</strong><br>
  Render declarative JSON or print-ready HTML on your server, from the CLI,
  inside a Rust process, or in the browser and edge workers through WebAssembly.
</p>

<p align="center">
  <a href="https://pressjet.dev/playground/"><img src="https://img.shields.io/badge/Playground-Try_it_in_your_browser-ff6038?style=for-the-badge&labelColor=172822" alt="Try PressJet in the browser playground"></a>
  <a href="https://pressjet.dev/docs/"><img src="https://img.shields.io/badge/Docs-pressjet.dev-ff6038?style=for-the-badge&labelColor=172822" alt="Read the documentation"></a>
  <a href="docs/beta.md"><img src="https://img.shields.io/badge/Install-0.2.4-ff6038?style=for-the-badge&labelColor=172822" alt="Install PressJet 0.2.4"></a>
</p>

<p align="center">
  <a href="#generate-a-pdf"><b>Quick start</b></a> ·
  <a href="https://pressjet.dev"><b>Website</b></a> ·
  <a href="https://pressjet.dev/docs/"><b>Documentation</b></a> ·
  <a href="https://pressjet.dev/playground/"><b>Playground</b></a> ·
  <a href="https://pressjet.dev/#benchmarks"><b>Benchmarks</b></a> ·
  <a href="https://pressjet.dev/blog/"><b>Blog</b></a> ·
  <a href="docs/release-notes.md"><b>Release notes</b></a>
</p>

<p align="center">
  <a href="https://github.com/tonysantana1492/pressjet/actions/workflows/ci.yml"><img src="https://github.com/tonysantana1492/pressjet/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status on main"></a>
  <a href="https://github.com/tonysantana1492/pressjet/releases"><img src="https://img.shields.io/github/v/release/tonysantana1492/pressjet?include_prereleases&label=release&color=ff6038" alt="Latest release"></a>
  <a href="https://github.com/tonysantana1492/pressjet/pkgs/container/pressjet"><img src="https://img.shields.io/badge/docker-ghcr.io-2496ed?logo=docker&logoColor=white" alt="Docker image on GitHub Container Registry"></a>
  <a href="https://github.com/tonysantana1492/pressjet/stargazers"><img src="https://img.shields.io/github/stars/tonysantana1492/pressjet?style=flat&color=172822" alt="GitHub stars"></a>
  <br>
  <a href="https://www.npmjs.com/package/pressjet"><img src="https://img.shields.io/npm/v/pressjet?logo=npm&label=npm&color=cb3837" alt="pressjet on npm"></a>
  <a href="https://www.npmjs.com/package/@pressjet/wasm"><img src="https://img.shields.io/npm/v/@pressjet/wasm?logo=webassembly&logoColor=white&label=%40pressjet%2Fwasm&color=654ff0" alt="@pressjet/wasm on npm"></a>
  <a href="https://crates.io/crates/pressjet"><img src="https://img.shields.io/crates/v/pressjet?logo=rust&color=dea584" alt="pressjet on crates.io"></a>
  <a href="https://pypi.org/project/pressjet/"><img src="https://img.shields.io/pypi/v/pressjet?logo=python&logoColor=white&color=3776ab" alt="pressjet on PyPI"></a>
  <a href="https://pkg.go.dev/github.com/tonysantana1492/pressjet/sdks/go"><img src="https://pkg.go.dev/badge/github.com/tonysantana1492/pressjet/sdks/go.svg" alt="Go reference"></a>
  <br>
  <a href="LICENSE.md"><img src="https://img.shields.io/badge/engine_%26_server-FSL--1.1--ALv2-245741" alt="Engine and server license: FSL-1.1-ALv2"></a>
  <a href="LICENSES/Apache-2.0.txt"><img src="https://img.shields.io/badge/SDKs_%26_spec-Apache_2.0-254960" alt="SDK and specification license: Apache 2.0"></a>
  <a href="https://github.com/sponsors/tonysantana1492"><img src="https://img.shields.io/badge/sponsor-%E2%9D%A4-db61a2?logo=githubsponsors&logoColor=white" alt="Sponsor PressJet"></a>
</p>

<table align="center">
  <tr>
    <td align="center" valign="top" width="50%"><h3>23.72 ms</h3><sub>17-page invoice over HTTP</sub></td>
    <td align="center" valign="top" width="50%"><h3>~14×</h3><sub>faster than Gotenberg</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top" width="50%"><h3>16 MiB</h3><sub>median sampled peak RAM</sub></td>
    <td align="center" valign="top" width="50%"><h3>5.52 ms</h3><sub>median time to first health response</sub></td>
  </tr>
</table>

<p align="center">
  <sub>500-item invoice from JSON, median of 21 warm requests on one pinned logical CPU, December 20, 2026. <a href="docs/performance.md">Method, raw data and reproduction</a></sub>
</p>

## See what it makes

Real PDFs from PressJet Beta 9. Click a page to open its PDF; each one's JSON source is in
[web/assets/showcase](web/assets/showcase).

<p align="center">
  <a href="web/assets/showcase/report.pdf"><img src="web/assets/showcase/report-1.png" width="48%" alt="Page 1 of a quarterly report: KPI cards, bar and area charts, a PNG heat map and an SVG route map"></a>
  <a href="web/assets/showcase/report.pdf"><img src="web/assets/showcase/report-3.png" width="48%" alt="Page 3 of the same report: the shipment table continues under its repeated header row"></a>
</p>

**Quarterly report, 3 pages.** Vertical bar, horizontal bar and area charts · SVG logo and route map · PNG heat map ·
a 64-row table that flows over three pages and repeats its header · running header and footer
with "Page X of Y".

<p align="center">
  <a href="web/assets/showcase/contract-signed.pdf"><img src="web/assets/showcase/contract-signed.png" width="48%" alt="Signature page of a freight agreement signed by three parties with drawn signatures, initials and a certification seal"></a>
  <a href="web/assets/showcase/label.pdf"><img src="web/assets/showcase/label.png" width="45%" alt="4×6 inch shipping label with QR, Data Matrix, Code 128 and PDF417 barcodes"></a>
</p>

**Signed agreement, 2 pages.** Three signers accept in order through the
[Signing API](docs/signing-library.md) with drawn signatures and initials on every page. One PAdES
certification by the organisation's certificate covers the whole PDF, and a signed evidence file
records each acceptance. (Signed here with the repository's throwaway test certificate.)

**Shipping label, 4×6 in.** QR, Data Matrix, Code 128 and PDF417, all drawn as vectors.

## What you can build

- 📄 **Paginated documents.** Generate invoices, contracts, statements and reports with reusable
  templates, Flexbox and a print CSS Grid subset, repeated table headers, embedded fonts and vector graphics.
  The native HTML compiler handles a defined print CSS subset and uses the same layout engine
  as JSON. [Rendering engine](docs/rendering.md) · [Typography](docs/typography.md) · [HTML and CSS](docs/html.md)
- 🤖 **Document workflows for AI agents.** Give an agent a schema, a reusable template and a render
  loop. It can validate the input, locate layout problems by JSON Pointer and inspect the output
  with the CLI or MCP. [AI and agents](docs/agents/README.md)
- 🗂️ **PDF processing and compliance workflows.** Merge and rasterize PDFs and request archival
  or accessibility profiles. PressJet includes form and redaction tools, PDF overlays,
  expanded signing and encryption. [PDF operations](docs/pdf-operations.md) · [Standards](docs/standards.md)
- ✍️ **Signing in your application.** Send agreements for signature with **PressJet Sign**
  (sender and signer pages, sequential or parallel signers, sealed PDF and evidence) and
  **PressJet Cloud** (multi-document envelopes, roles, reminders, embedded signing, webhooks,
  envelope templates, bulk send, SSO). The **Signing API** keeps agreements in your own database.
  PAdES B-B to B-LTA signing, timestamping and validation are built in. [Electronic signing](docs/signing-workflows.md) · [Digital signatures](docs/pdf-signatures.md)

## Generate a PDF

Server workers reuse compressed streams and font subsets by default for eligible
native requests. To disable reuse, set `PRESSJET_RENDER_MODE=legacy` and restart the server.
See [rendering modes](scripts/selective/USAGE.md) for eligibility and upgrade details.

Start the 0.2.4 server with Docker:

```sh
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY \
  ghcr.io/tonysantana1492/pressjet:0.2.4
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

> [!TIP]
> No install needed to try it: the [playground](https://pressjet.dev/playground/) renders JSON and HTML
> to PDF in your browser with the WebAssembly build.

## AI agents

Add the PDF skill to your project for Codex, Claude Code or Cursor. It can use an existing
[CLI or MCP server](docs/agents/README.md) or, with your approval, fetch the local CLI
through npx on Linux or macOS with Node.js 22+.

```sh
npx skills add tonysantana1492/pressjet --skill pressjet-pdf
```

Try “Use PressJet to render the bundled invoice, check the total and verify both pages.”
See [Agent Skills](skills/README.md) for npm sync, offline installation and updates.

## Choose your runtime

| Runtime | Integration |
| --- | --- |
| 🦀 Rust | [In-process SDK](docs/guides/rust.md) and lower-level crates |
| 🟨 JavaScript and TypeScript | [HTTP SDK and local Linux renderer](docs/sdks.md) |
| 🐍 Python, 🐹 Go and 🐘 PHP | [HTTP SDKs](docs/sdks.md) |
| 🌐 Browser, Node.js and edge workers | [WebAssembly SDK](docs/guides/browser.md), including React, Preact, Vue and Svelte adapters |
| 🔌 Any HTTP client | [OpenAPI 3.1](spec/openapi.yaml) and [self-hosted Docker or Kubernetes](docs/self-hosting.md) |
| 🧰 Local tools and agents | [CLI, Agent Skill and MCP](docs/agents/README.md) |

GitHub Releases, the server image, PyPI, npm, crates.io and the Go module are at **0.2.4**. Check the [release notes](docs/release-notes.md) and
[capability matrix](docs/capabilities.md) before choosing an install path.

## Benchmarks

PressJet 0.2.1 ran in adaptive mode alongside six other services on December 20, 2026.
Each container had one pinned logical CPU and 1 GiB of memory. The table shows medians
from 21 warm requests for the same 500-item invoice. Dompdf produced 18 pages and the other paths produced 17.

| Renderer | Median HTTP (ms) | Peak RAM (MiB) |
| --- | ---: | ---: |
| <img src="web/pressjet-icon.svg" height="14" alt=""> **PressJet JSON** | **23.72** | **15.68** |
| <img src="web/pressjet-icon.svg" height="14" alt=""> **PressJet HTML** | **37.79** | **15.68** |
| <img src="web/assets/logos/jspdf.svg" height="14" alt=""> jsPDF 4.2.1 | 113.77 | 80.71 |
| <img src="web/assets/logos/gotenberg.png" height="14" alt=""> Gotenberg 9.10.3 | 333.37 | 482.74 |
| <img src="web/assets/logos/browserless.png" height="14" alt=""> Browserless 2.64.4 | 551.72 | 977.59 |
| <img src="web/assets/logos/dompdf.png" height="14" alt=""> Dompdf 3.1.6 | 696.06 | 92.69 |
| <img src="web/assets/logos/react-pdf.png" height="14" alt=""> react-pdf 4.9.2 | 1,610.68 | 183.24 |
| <img src="web/assets/logos/weasyprint.svg" height="14" alt=""> WeasyPrint 70.0 | 1,848.19 | 85.22 |

<p align="center">
  <a href="bench/results/adaptive-0.2.1/competitors.png"><img src="bench/results/adaptive-0.2.1/competitors.png" width="820" alt="HTTP time, CPU time, CPU use and peak RAM for eight rendering paths at 1, 100 and 500 invoice items"></a>
</p>

With eight clients, PressJet generated **500 distinct one-page PDFs in 0.220 s** using a fresh connection for each request. A separate 20-second trial with persistent connections reached **2,077 PDFs/s**.

In that 20-second test, the same glibc binary in legacy mode served 573 PDFs/s with eight clients.
The [full session report](bench/results/adaptive-0.2.1/README.md) covers Forme, memory limits and the interrupted endurance test. Sustained adaptive throughput remains unverified.

In [distributed trials](docs/performance.md#scaling-across-workers), four workers processed 212.87 PDFs/s with PostgreSQL and MinIO on disk. All 96,000 documents across eight runs were accounted for, including two worker failures.

The benchmark corpus records CLI, HTTP and WebAssembly measurements, independent output checks and
raw samples for its tested workloads. The agent studies cover tokens, wall time and output checks.
[Performance and reproduction](docs/performance.md) · [Interactive benchmarks](https://pressjet.dev/#benchmarks) · [Alternatives and trade-offs](docs/comparison.md)

## Everything it does

<!-- BEGIN GENERATED FEATURES -->

PressJet has 59 capabilities in 9 areas. [Everything PressJet does](docs/features.md) describes each one.

- **Generate documents**
  - [Native JSON documents, Flexbox and pagination](docs/document-format.md)
  - [HTML and print CSS to PDF](docs/html.md)
  - [Typography: OpenType shaping, bidi text and hyphenation](docs/typography.md)
  - [Layout inspection and live preview](docs/layout-report.md#inspection-report)
  - [SVG and vector graphics](docs/document-format.md#nodes)
  - [Fixed-page drawing and append](docs/document-format.md)
  - [Custom fonts and fallback](docs/guides/resources.md#choose-a-font-and-fallback)
  - [Tables with repeated headers](docs/document-format.md#nodes)
  - [Barcodes and QR codes](docs/verification.md#barcodes)
  - [Charts](docs/guides/charts.md)
  - [Bookmarks, links and metadata](docs/document-format.md#structure-standards-and-anchors)
  - [Layout check with fix locations](docs/layout-report.md)
- **Templates**
  - [Reusable templates with data binding](docs/templates.md)
  - [Versioned template registry](docs/guides/template-registry.md)
  - [Template catalog](docs/catalog/index.md)
  - [Visual template builder](docs/guides/visual-templates.md)
- **PDF operations**
  - [Merge PDFs](docs/api/operations.md#merge-pdfs)
  - [Stamps, watermarks and overlays on existing PDFs](docs/api/operations.md#paint-marks-over-pdf-pages)
  - [Text editing in existing PDFs](docs/edit-text.md)
  - [Rasterize PDFs and preview pages](docs/api/operations.md#rasterize-an-existing-pdf)
  - [Fillable PDF forms (AcroForm)](docs/guides/forms.md)
  - [Permanent redaction](docs/guides/redaction.md)
  - [PDF encryption and permissions](docs/pdf-signatures.md#encrypt)
  - [Reorder, rotate, split and extract pages](docs/pdf-operations.md)
- **Standards and e-invoicing**
  - [PDF/A and PDF/UA (accessible and archival PDFs)](docs/standards.md)
  - [Factur-X and ZUGFeRD e-invoices](docs/guides/pdf-profiles.md#electronic-invoices)
  - [Signed page verification codes](docs/verification.md#verification-codes)
- **Digital signatures**
  - [Sign PDFs over HTTP, SDKs and MCP](docs/pdf-signatures.md#sign-over-http)
  - [PAdES B-T, B-LT, B-LTA, certification and validation](docs/pdf-signatures.md)
  - [Sequential certificate approvals](docs/guides/rust.md#collect-sequential-approvals)
  - [Keys in an HSM or cloud KMS](docs/pdf-signatures.md#algorithms-and-trust)
- **Electronic signing**
  - [PressJet Sign: signing server with sender and signer pages](docs/signing.md)
  - [PressJet Cloud: self-hosted e-signature platform](docs/cloud.md)
  - [Multi-document envelopes, roles and field placement](docs/cloud/envelopes.md)
  - [Signer verification codes and identity checks](docs/cloud/envelopes.md)
  - [Embedded signing](docs/cloud/embedded-signing.md)
  - [Agreement webhooks, events and reports](docs/cloud/webhooks-and-reports.md)
  - [Envelope templates, bulk send, public forms and workflows](docs/cloud/templates-and-bulk-send.md)
  - [Personal certificates, remote and qualified signatures](docs/cloud/certificates.md)
  - [Teams, roles, single sign-on and billing](docs/cloud/team-and-sign-in.md)
  - [Audit chain, verification page and regulated records](docs/cloud/security-and-compliance.md)
  - [Signing API: agreements in your own database](docs/signing-library.md)
  - [Signed evidence and audit trail](docs/signing-workflows.md)
- **Deploy and scale**
  - [Durable jobs, batches and webhooks](docs/durable-jobs.md)
  - [Saved documents](docs/http-api.md#saved-documents)
  - [Multi-tenancy, quotas and usage](docs/guides/tenancy.md)
  - [Render tickets for browsers](docs/guides/render-tickets.md)
  - [PDF storage on S3, disk or PostgreSQL](docs/durable-jobs.md#where-pdfs-are-kept)
  - [Docker, Kubernetes, Helm and Vercel](docs/self-hosting.md)
  - [Metrics, health checks and limits](docs/self-hosting.md#observability)
- **SDKs, browser and agents**
  - [react-pdf compatibility](docs/migrations/react-pdf.md)
  - [MCP server, Agent Skill and Claude Code plugin](docs/agents/README.md)
  - [WebAssembly renderer with React, Preact, Vue and Svelte](docs/guides/browser.md)
  - [Command-line tool](docs/cli.md)
  - [SDKs for TypeScript, Python, Go and PHP](docs/sdks.md)
  - [Rust SDK in your process](docs/guides/rust.md)
- **Tools**
  - [Browser playground](docs/quickstart.md)
  - [Local console](docs/guides/local-console.md)
  - [VS Code live preview](docs/guides/vscode.md)

<!-- END GENERATED FEATURES -->

## Contributing and support

Issues and pull requests are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md) first. Report security
issues privately as described in [SECURITY.md](SECURITY.md).

- [Architecture](docs/architecture.md)
- [Security policy](SECURITY.md)
- [Licensing](docs/licensing.md): the engine and server are under the [Functional Source License 1.1](LICENSE.md)
  (FSL-1.1-ALv2); the SDKs and specification are under [Apache 2.0](LICENSES/Apache-2.0.txt)
- [Sponsor PressJet on GitHub](https://github.com/sponsors/tonysantana1492)

<p align="center">
  <a href="https://pressjet.dev"><img src="web/pressjet-icon.svg" width="40" height="40" alt="PressJet"></a><br>
  <sub>Made with Rust · <a href="https://pressjet.dev">pressjet.dev</a></sub>
</p>
