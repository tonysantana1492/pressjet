<p align="center">
  <img src="web/pressjet-icon.svg" width="96" height="96" alt="Pressjet folded P">
</p>

<h1 align="center">Pressjet</h1>

<p align="center">
  <strong>Generate PDFs from JSON or HTML with a Rust engine.</strong><br>
  Build reusable document layouts with automatic pagination, or print existing HTML with print CSS.<br>
  Run the CLI on Linux or self-host the HTTP API. SDKs are available for TypeScript, Python, Go and PHP.
</p>

<p align="center">
  <a href="https://pressjet.dev/#playground"><img src="https://img.shields.io/badge/Playground-Try_in_browser-B54221?style=for-the-badge" alt="Try the browser playground"></a>
  <a href="https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.7"><img src="https://img.shields.io/badge/Beta_7-Downloads-245741?style=for-the-badge" alt="Download Pressjet Beta 7"></a>
  <a href="docs/self-hosting.md"><img src="https://img.shields.io/badge/Docker-Self--host-254960?style=for-the-badge" alt="Self-host Pressjet with Docker"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="https://pressjet.dev/docs/">Documentation</a> ·
  <a href="docs/document-format.md">Document format</a> ·
  <a href="#sdks">SDKs</a> ·
  <a href="https://pressjet.dev/#benchmarks">Interactive benchmarks</a> ·
  <a href="https://pressjet.dev/blog/">Blog</a>
</p>

<p align="center">
  <a href="https://github.com/tonysantana1492/pressjet/actions/workflows/ci.yml"><img src="https://github.com/tonysantana1492/pressjet/actions/workflows/ci.yml/badge.svg?branch=main" alt="Continuous integration status on main"></a>
  <a href="LICENSE.md"><img src="https://img.shields.io/badge/Engine_%26_API-FSL--1.1--ALv2-245741" alt="Engine and API license FSL-1.1-ALv2"></a>
  <a href="LICENSES/Apache-2.0.txt"><img src="https://img.shields.io/badge/SDKs_%26_spec-Apache_2.0-254960" alt="SDK and specification license Apache 2.0"></a>
</p>

<p align="center">
  <a href="web/assets/invoice-json.pdf"><img src="web/assets/invoice-json.png" width="285" alt="Sample invoice rendered by Pressjet from native JSON"></a>
  <a href="web/assets/dispatch.pdf"><img src="web/assets/dispatch.png" width="285" alt="Sample dispatch slip rendered by Pressjet from a native template"></a>
</p>

<p align="center">
  <em>Sample PDFs rendered by Pressjet.</em>
  <a href="web/assets/invoice-json.pdf">Invoice</a> · <a href="web/assets/dispatch.pdf">Dispatch slip</a>
</p>

## Measured performance

**17 pages in 52.73 ms.** On a 500-item invoice, Pressjet served native JSON in 60.5–97.9% less time than Gotenberg, Browserless, dompdf, jsPDF, react-pdf and WeasyPrint, and the same invoice from HTML in 108.21 ms. These are median HTTP times from 21 warm sequential requests per configuration on one logical CPU. [Compare timings, CPU and memory](https://pressjet.dev/#benchmarks) · [Method and data](#benchmarks)

**A 47-page lease in 116.2 ms from the same HTML.** Gotenberg took 405.6 ms and peaked at 569 MiB;
Pressjet peaked at 22 MiB with the same pages, text and page starts. [Migration benchmark](#moving-documents-off-gotenberg)

**Agents spend less with Pressjet.** Claude Code used 38.7% fewer output tokens and 29.0% less
time, and Codex 52.8% and 45.0%, than with their own PDF code. [Agent study](#measured-pdf-exports-with-claude-code-and-codex)

**20 pages in 36.6 ms over HTTP.** The batch of itemized invoices took a median of 36.6 ms from Pressjet JSON and 425.2 ms from Gotenberg HTML. At 200 pages the medians were 276.1 ms and 1,453.5 ms. [Invoice downloads](https://pressjet.dev/?pages=200#native-benchmark) · [Benchmark and raw data](bench/invoice-batch)

## Why Pressjet

- **Fast at every length.** Between 1.3 and 2.6 ms of CPU per page from 1 to 500 pages in the
  [page-count benchmark](#page-count-and-concurrent-clients). Pagination lays out only what
  decides the next page break.
- **Small and self-contained.** One Rust binary, fonts compiled in, no browser, no LibreOffice, no
  shell in the image. The server answered its health check 6 to 7 ms after starting, and a
  fresh container used 2.8 MiB of memory. [Measurement](bench/results/startup-idle-2026-11-29.json)
- **Bounded rendering.** The native engine validates JSON against a closed schema and reads no files during rendering. HTML is compiled into the same closed format inside the API. The optional HTML reference service runs without external network access and uses attached images and deployment-installed fonts. Both paths enforce admission, memory limits and deadlines.
- **A real API.** API keys, per-key rate limits, browser keys locked to your origins, error
  answers that say exactly what is wrong and where, Prometheus metrics, and key rotation without a
  restart.
- **Everything PDFs need.** Generate, preview as PNG, draw long flowing text, merge, rasterize and
  sign (PAdES).
- **Made for AI agents too.** `pressjet render` says what is wrong with the page as data, each
  problem with its place and its fix, so an agent corrects a document without looking at it.
  [What that costs, measured](#agents)
- **SDKs everywhere.** TypeScript (with JSX, no React needed), Go, PHP and Python, all built from
  one specification.

## Quick start

### Export a PDF from a Node.js app

```ts
import { writeFile } from "node:fs/promises";
import { document, page, text } from "pressjet";
import { renderLocal } from "pressjet/local";

const invoice = document({ title: "Invoice 42" }, page({}, text({}, "Invoice 42")));
await writeFile("invoice-42.pdf", await renderLocal(invoice));
```

The release package selects a native executable for Linux x64 or ARM64 when installed with its matching native package.
The app runs it on demand. For source builds and custom executable paths, see the
[local SDK instructions](sdks/typescript/README.md#export-a-pdf-locally-in-nodejs).

### Generate a PDF with an AI-authored layout

Give the model the field names and the design brief once. Bind application data to the saved
JSON template and pass the resulting native document to `renderLocal`. A known layout can
render any number of records without another model call. The SDK includes a template authoring
command and three starter designs. [Authoring guide](docs/agents/templates.md) ·
[Live model trials](bench/agents/template-trials/README.md) ·
[1–200 page measurements](bench/agents/tokens/README.md)

### Render over HTTP

Run the server:

```bash
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker run -d --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY ghcr.io/tonysantana1492/pressjet:0.1.0-beta.7
```

To build the image from a source checkout:
`docker build -t ghcr.io/tonysantana1492/pressjet:0.1.0-beta.7 .`

Render from TypeScript:

```bash
release=https://github.com/tonysantana1492/pressjet/releases/download/v0.1.0-beta.7
npm install "$release/pressjet-0.1.0-beta.7.tgz"
```

```ts
import { Pressjet, document, page, text, view } from "pressjet";

const pressjet = new Pressjet({ apiKey: process.env.PRESSJET_API_KEY });

const pdf = await pressjet.generate(
  document({ title: "Invoice 42" },
    page({ size: "A4", style: { padding: 40, fontSize: 11 } },
      view({ style: { flexDirection: "row", justifyContent: "space-between" } },
        text({ style: { fontSize: 22, fontWeight: "bold" } }, "Invoice"),
        text({}, "No. 42")),
      text({ style: { marginTop: 24 } }, "Thank you for your business."))));
```

Or with JSX, by setting `"jsxImportSource": "pressjet"` in `tsconfig.json`:

```tsx
import { Document, Page, Text } from "pressjet";

const invoice = (
  <Document title="Invoice 42">
    <Page size="A4" style={{ padding: 40 }}>
      <Text style={{ fontSize: 22, fontWeight: "bold" }}>Invoice</Text>
    </Page>
  </Document>
);
```

Or with plain HTTP:

```bash
curl -s http://localhost:8080/v1/generate \
  -H "authorization: Bearer $PRESSJET_API_KEY" -H "content-type: application/json" \
  -d '{"version":1,"layout":{"type":"document","properties":{},"children":[
        {"type":"page","properties":{"size":"A4"},"children":[
          {"type":"text","properties":{},"children":["Hello, PDF"]}]}]}}' > hello.pdf
```

### Pressjet for Claude Code

Install the plugin from the Pressjet marketplace on Linux x86-64 or ARM64 with Node.js 22 or newer.
Run this command in Claude Code.

```text
/plugin install pressjet --marketplace tonysantana1492/pressjet
```

The plugin bundles the Pressjet Agent Skill and launches the pinned npm package over local MCP.
npm downloads the package on first use. Pressjet processes document and template files in your
workspace and writes PDFs there. Pressjet makes no network requests while rendering.
Use `/mcp` to check the connection. [MCP setup and two-page invoice example](docs/agents/README.md#connect-an-mcp-client-over-stdio)

## Print an existing HTML invoice

Call `await pressjet.html(populatedHtml)`: the HTML and its print CSS compile into the native format and render with the same engine. Five lease documents print page for page as Chrome prints them ([lease benchmark](bench/leases/README.md)), with `@page` margin boxes, running headers, tables with repeated headers, `@font-face` and PDF/A-2b or PDF/UA-1 output. A WeasyPrint reference service can be added with `engine: "reference"`. [What the compiler reads](docs/html.md) · [Deployment](docs/self-hosting.md#print-existing-html)

### Show where a document came from

Add `"verification": { "id": "OH-2026-0417", "url": "https://verify.example.com/check" }` to a document and every page carries a QR, PDF417 or Data Matrix code in its margin with the document id, a digest of the source, the page number and an Ed25519 signature. `/v1/verify` reads a scanned code back and says whether it matches the source. Barcodes are also a node of their own. [Barcodes and verification codes](docs/verification.md)

### Try native signing locally

Prepare a template, collect two ordered acceptances and download a certified PDF with signed
evidence. [Run the local signing pilot](docs/signing.md).

## SDKs

The [local WASM package](sdks/wasm/README.md) renders HTML or native documents in browsers and edge workers, with React, Preact, Vue and Svelte entry points. The [local Compose setup](docs/self-hosting.md#local-api-and-website) serves the HTTP API and benchmark site on loopback.

| Language | Beta installation | Source |
| --- | --- | --- |
| TypeScript / JavaScript | SDK tarball and matching Linux renderer for local export | [TypeScript SDK](sdks/typescript) |
| Python | Universal wheel for Python 3.11+ | [Python SDK](sdks/python) |
| Go | `go get github.com/tonysantana1492/pressjet/sdks/go@v0.1.0-beta.7` | [Go SDK](sdks/go) |
| PHP | ZIP as a Composer path repository | [PHP SDK](sdks/php) |
| Browser / edge | [WebAssembly SDK archive](docs/beta.md#render-in-the-browser-or-on-an-edge-worker) | [WebAssembly SDK](sdks/wasm) |
| Other languages | HTTP + JSON | [OpenAPI](spec/openapi.yaml) |

[Copy the beta installation commands](docs/beta.md#choose-an-sdk).

Every SDK builds the same [conformance document](spec/fixtures/invoice.document.json) in its tests,
so a document means the same thing in every language. How SDKs behave is fixed in
[docs/sdk-design.md](docs/sdk-design.md).

## The document format

A document is a tree of five node kinds:

| Node | Holds | Like |
| --- | --- | --- |
| `document` | pages; `title`, `author` | the file |
| `page` | blocks; `size` (`LETTER`, `A4`, `LEGAL`, `A5`) | a page template that flows onto as many pages as it needs |
| `view` | blocks | a `div` with `display: flex` |
| `text` | strings, nested `text` spans, images | a paragraph |
| `image` | PNG or JPEG as base64 | an `img` |

Styles are a flexbox subset of CSS in camelCase (`flexDirection`, `justifyContent`, `padding`,
`borderRadius`, `fontWeight`…) with points, `mm`, `cm`, `in`, `%`, `vw` and `vh`. `fixed` repeats a
node on every page (headers and footers), `wrap: false` keeps a block on one page, `break` starts a
new page, and `pageNumberText` prints "Page 3 of 12". The full guide is
[docs/document-format.md](docs/document-format.md); the machine-readable schema is
[spec/document.schema.json](spec/document.schema.json).

If you know [react-pdf](https://react-pdf.org), you already know the format: the node kinds and
style names are the same.

## Self-hosting

[![Deploy with Vercel](https://vercel.com/button)](https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&env=PRESSJET_API_KEY%2CPORT&envDefaults=%7B%22PORT%22%3A%228080%22%7D&envDescription=Generate%20a%20Pressjet%20API%20key%20with%20openssl%20rand%20-hex%2032%20and%20leave%20PORT%20set%20to%208080.&envLink=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet%2Fblob%2Fmain%2Fdocs%2Fself-hosting.md%23deploy-to-vercel)

Deploy the Pressjet API in your own Vercel account using the existing Dockerfile.
See the [Vercel setup and API check](docs/self-hosting.md#deploy-to-vercel).

[Deploy the PDF API and signing demo to Vercel](https://vercel.com/new/clone?repository-url=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet&root-directory=deploy%2Fvercel-signing-demo&project-name=pressjet-signing-demo&env=PRESSJET_API_KEY%2CPORT&envDefaults=%7B%22PORT%22%3A%228080%22%7D&envDescription=Generate%20a%20demo%20key%20with%20openssl%20rand%20-hex%2032%20and%20leave%20PORT%20set%20to%208080.%20This%20demo%20clears%20all%20documents%20on%20restart.&envLink=https%3A%2F%2Fgithub.com%2Ftonysantana1492%2Fpressjet%2Fblob%2Fmain%2Fdocs%2Fself-hosting.md%23deploy-the-signing-demo-to-vercel) to get the PDF API and two-recipient signing workflow in one project. Signing demo data disappears when the instance stops or restarts. [Signing demo guide](docs/self-hosting.md#deploy-the-signing-demo-to-vercel)

One image, configured with environment variables:

```bash
docker run -d -p 127.0.0.1:8080:8080 \
  -e PRESSJET_API_KEYS_FILE=/keys/keys.json -v $PWD/keys:/keys:ro \
  ghcr.io/tonysantana1492/pressjet:0.1.0-beta.7
```

```bash
docker run --rm ghcr.io/tonysantana1492/pressjet:0.1.0-beta.7 keys new --id my-backend
```

prints a new key and the line to add to the key file. The file is re-read when it changes, so keys
rotate without a restart. Secret keys (`pj_sk_`) are for servers; publishable keys (`pj_pk_`) work
only from the browser origins they list. Everything is in [docs/self-hosting.md](docs/self-hosting.md),
including rate limits, signing certificates, metrics, scaling and the security model. A Compose
file and a Kubernetes manifest are in [deploy/](deploy).

## Agents

An AI agent that can run a command can make a PDF with Pressjet. It writes the document as JSON,
runs one command and reads a report:

```text
$ pressjet render doc.json -o out.pdf
out.pdf: 4 pages, 1 error
error missing_glyph at /children/0/children/2 (page 4): 1 character(s) have no glyph in the embedded fonts and print as empty boxes: U+4E2D
  fix: Replace them with characters the fonts cover (Latin, Greek, Cyrillic, punctuation, currency, arrows, mathematical and technical symbols), or draw them as an image.
```

The report covers what a model cannot see without rendering and looking: characters with no
glyph, content past the page edge or larger than its box, overlapping lines, words broken by a
narrow column, a nearly empty last page, a heading left at the foot of a page, and every unknown
key at once with its replacement. It is specified in [docs/layout-report.md](docs/layout-report.md)
and served at `POST /v1/check`. The [Agent Skill](skills/README.md) teaches an agent the format;
`pressjet guide` prints the same guide. More in [docs/agents](docs/agents/README.md).

### Measured PDF exports with Claude Code and Codex

**With Pressjet, Claude Code used 38.7% fewer output tokens, 11.7% less total input and 29.0%
less time; Codex used 52.8% fewer output tokens, 37.5% less total input and 45.0% less time.**
Every PDF made with Pressjet passed the independent checks.

On 29 November 2026 each agent produced the same four documents (a 140-line invoice, a report
with a table and a running header, a technical data sheet and a contract) five times with its own
tools and five times with Pressjet available. The prompt never mentions Pressjet; in the Pressjet
condition the agent finds the [Agent Skill](skills/README.md) and the `pressjet` binary and decides
for itself. Codex ran with a home that held only its login, so no skill installed on the machine
reached either condition. Values are means per assigned export. Total input includes cache reads;
fresh input excludes them. Time is wall clock for the whole CLI session. USD is Claude Code's own
estimate; Codex reports none.

| Agent | Workflow | PDFs passing | Total input | Fresh input | Output | Time |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Claude Code | Default | 20/20 | 120,178 | 12,268 | 2,441 | 19.9 s |
| Claude Code | Pressjet | 20/20 | 106,155 | 6,595 | 1,497 | 14.1 s |
| Codex | Default | 19/20 | 139,288 | 9,996 | 2,178 | 51.9 s |
| Codex | Pressjet | 20/20 | 86,998 | 10,428 | 1,028 | 28.5 s |

Every task improved for both agents. In the interleaved run, where both conditions alternated,
Claude Code's estimated cost fell 11.1%; the Pressjet sessions above were rerun as a separate batch
after a fix, with a warm prompt cache, so their fresh input and cost are not compared here.
[Study, per-task results and caveats](bench/agents/results/2026-11-29-phase2/README.md) ·
[Per-run CSV](bench/agents/results/2026-11-29-phase2/runs.csv)

What made the difference, found in the session transcripts of an earlier study:

- **A short skill.** Reading the skill adds about 1,650 tokens to Claude Code's context, against
  about 3,600 before, and it points to `pressjet guide <topic>` for the
  rest. A loaded skill is read again on every turn, so its size is paid many times.
- **One command that also checks.** `pressjet render build.py -o out.pdf` runs the agent's script,
  renders the JSON it prints and lists the first and last line of each page as the PDF's text
  reads. The agent needs no pdftotext, page images or verifier of its own.
- **A `table` node and `hideOnFirstPage`.** A table with a repeating header is one node with
  columns and rows, and a running header from page 2 on is one property, so the agent writes less
  and guesses nothing.

The earlier study, on 28 November, found the opposite for Claude Code (27.8% more input) and
overstated Codex's input savings: its default arm read a ReportLab skill installed on the
benchmark machine. [That study](bench/agents/results/2026-11-28-matched/README.md) ·
[Intermediate study with the short skill only](bench/agents/results/2026-11-29-clean/README.md)

When an application already has a reviewed layout, the template CLI renders it with no layout
work by the model: naming the installed template cut 200-page dispatch output by 32.3% for Claude
Code and 28.9% for Codex. [Guided-session results](bench/agents/results/2026-11-28-guided/tables.md) ·
[Template authoring and scaling](reports/pdf-generation-tokens.md)

These measurements use Claude Code 2.1.310 with Sonnet 5.5 and Codex CLI 0.164.0 with GPT-6.1
Terra on one host. Five repetitions of four documents is limited evidence for other documents,
models or machines. Poppler checked selectable content, pagination and selected geometry; visual
design needs separate review.

## Benchmarks

The service comparison below was recorded on 30 November 2026 on Linux with an Intel Core i7-1265U. The benchmark worktree supplied the Pressjet binary for this run. Earlier experiments are dated below. Each service ran in its own container with one pinned logical CPU and 1 GiB. CPU
time and memory come from each container's cgroup v2 counters; memory is sampled every 5 ms, so
shorter peaks can be missed.

### Against other PDF services

Each renderer produced the same invoice with 1, 100 and 500 line items. Gotenberg, Browserless,
WeasyPrint and Pressjet HTML received the same HTML and print CSS. dompdf implements CSS 2.1
without flexbox, so it received the same invoice as an HTML table, and its adapter wrote the page
footer with dompdf's `page_text`. jsPDF draws at coordinates; its adapter built the same invoice
with jspdf-autotable, jsPDF's table plugin, which paginates the rows. Pressjet JSON received the
equivalent document tree and the react-pdf adapter built React components. One client sent warm
requests in turn; each size had one warm-up per renderer and 21 measured rounds in rotating order.
Poppler checked every item, amount, total and page footer of every PDF.

The 500-item invoice (17 pages; dompdf laid it out on 18):

| Renderer | Median (ms) | p95 (ms) | CPU (ms) | Peak RAM (MiB) | PDF (KiB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Pressjet JSON | 52.73 | 92.91 | 51.97 | 25.65 | 63.3 |
| Pressjet HTML | 108.21 | 192.86 | 107.26 | 25.65 | 63.5 |
| jsPDF 4.2.1 | 133.56 | 206.17 | 130.26 | 47.01 | 357.4 |
| Gotenberg 9.10.3 | 536.87 | 666.30 | 534.96 | 573.20 | 53.1 |
| Browserless Chromium 2.64.4 | 804.84 | 1,225.72 | 800.47 | 817.73 | 375.2 |
| dompdf 3.1.6 | 902.41 | 1,647.87 | 897.26 | 94.64 | 32.9 |
| WeasyPrint 70.0 | 2,419.25 | 4,225.06 | 2,405.10 | 117.82 | 50.7 |
| react-pdf 4.9.2 | 2,524.93 | 3,872.35 | 2,469.60 | 173.69 | 48.7 |

| Renderer | 1 item · 1 page | 100 items · 4 pages | 500 items · 17 pages |
| --- | ---: | ---: | ---: |
| Pressjet JSON | 5.38 ms | 18.52 ms | 52.73 ms |
| Pressjet HTML | 6.19 ms | 35.03 ms | 108.21 ms |
| jsPDF 4.2.1 | 5.55 ms | 48.59 ms | 133.56 ms |
| Gotenberg 9.10.3 | 525.77 ms | 536.97 ms | 536.87 ms |
| Browserless Chromium 2.64.4 | 800.32 ms | 879.86 ms | 804.84 ms |
| dompdf 3.1.6 | 17.36 ms | 210.80 ms | 902.41 ms |
| WeasyPrint 70.0 | 519.68 ms | 1,269.03 ms | 2,419.25 ms |
| react-pdf 4.9.2 | 30.60 ms | 462.62 ms | 2,524.93 ms |

![HTTP time, CPU time, CPU use and peak RAM for eight rendering paths at 1, 100 and 500 invoice items](bench/results/competitors-2026-11-30.png)

[Every request](bench/results/competitors-2026-11-30.csv) ·
[Medians and p95](bench/results/competitors-2026-11-30-summary.csv) ·
[Method and reproduction](bench/competitors/README.md)

### Moving documents off Gotenberg

On 29 November 2026, five lease documents were printed from the same HTML and CSS by Gotenberg 8.39 (Chromium 156) and
by Pressjet, and from native JSON by Pressjet. Each cell shows the median HTTP time, CPU time and
sampled peak memory of seven warm requests. Every Pressjet PDF had Chromium's page count, and the
lease check confirms the same text and page starts on every page.

| Document | Pages | Gotenberg HTML | Pressjet HTML | Pressjet JSON |
| --- | ---: | ---: | ---: | ---: |
| Notice | 2 | 217.1 ms · 215.2 ms CPU · 533.5 MiB | 5.4 ms · 4.8 ms CPU · 12.1 MiB | 4.3 ms · 4.0 ms CPU · 11.8 MiB |
| Addendum | 4 | 257.4 ms · 252.6 ms CPU · 538.9 MiB | 11.4 ms · 10.8 ms CPU · 12.6 MiB | 9.3 ms · 8.8 ms CPU · 12.6 MiB |
| Lease, 16 clauses | 10 | 273.8 ms · 271.6 ms CPU · 542.5 MiB | 29.4 ms · 28.1 ms CPU · 14.7 MiB | 21.0 ms · 20.1 ms CPU · 14.4 MiB |
| Lease, 40 clauses | 20 | 284.1 ms · 282.8 ms CPU · 547.5 MiB | 53.2 ms · 52.5 ms CPU · 16.3 MiB | 43.6 ms · 42.8 ms CPU · 16.3 MiB |
| Lease, 104 clauses | 47 | 405.6 ms · 404.7 ms CPU · 569.2 MiB | 116.2 ms · 114.0 ms CPU · 22.4 MiB | 99.0 ms · 98.1 ms CPU · 22.1 MiB |

On the 47-page lease, moving the same HTML to Pressjet cut HTTP time by **71.4%**, CPU time by
**71.8%** and peak memory by **96.1%** (569 MiB to 22 MiB). [Method and page-for-page check](bench/leases/README.md) ·
[Individual requests](bench/leases/results/resources.csv) ·
[Move one invoice off Gotenberg](https://pressjet.dev/blog/migrate-one-invoice.html)

### Invoice batches

A batch of synthetic invoices, one per page with 6 to 8 line items and an embedded logo, went to
Pressjet as JSON and to Gotenberg 9.10.3 as equivalent HTML. Medians of seven requests after a
warm-up: **20 pages in 36.6 ms with Pressjet and 425.2 ms with Gotenberg; 200 pages in 276.1 ms
and 1,453.5 ms.** [Benchmark and raw data](bench/invoice-batch/README.md)

### Page count and concurrent clients

On 29 November 2026, the same synthetic invoice at growing lengths, Pressjet from JSON and Gotenberg 9.10.3 from HTML,
five requests per size (median), each a different document so no cache answered:

| Pages | Pressjet | Pressjet CPU per page | Gotenberg 9.10.3 |
| ---: | ---: | ---: | ---: |
| 1 | 1.7 ms | 1.3 ms | 254.5 ms |
| 6 | 11.3 ms | 1.6 ms | 279.0 ms |
| 50 | 86.6 ms | 1.7 ms | 615.2 ms |
| 100 | 170.9 ms | 1.7 ms | 1,021.4 ms |
| 200 | 416.9 ms | 2.0 ms | 2,006.5 ms |
| 500 | 1,360.0 ms | 2.6 ms | 4,351.1 ms |

Pressjet ran with one worker, `PRESSJET_MAX_NODES=100000` and, for 500 pages only,
`PRESSJET_WORKER_HEAP_MB=900`; with the default 512 MiB worker heap the 500-page document fails.
With 8 concurrent clients sending one-page documents for 20 s, Pressjet completed **791 documents
per second** (p95 13.7 ms) and Gotenberg 2.6 (p95 4.8 s); with one client, 593 and 3.5.
[Raw results](bench/results/page-scaling-2026-11-29.jsonl) · [Benchmark script](bench/bench.py)

Earlier runs, kept for reference: [27 November five-renderer run](bench/competitors/README.md#results-on-november-27-2026).

## Project layout

```text
crates/pressjet-engine   the engine: layout, pagination, PDF writing, raster, merge, sign
crates/pressjet-html     HTML and CSS compiler for the native engine
crates/pressjet-pades    PAdES signing, validation and signing providers
crates/pressjet-server   HTTP, CLI, MCP and isolated workers
crates/pressjet          in-process Rust SDK
crates/pressjet-wasm     WASI runtime shared by the browser SDK and playground
spec/                    JSON Schemas, OpenAPI, conformance fixtures
sdks/                    TypeScript, Go, PHP, Python and browser WASM packages
services/                HTML reference worker and local console
docs/                    MkDocs guides published at pressjet.dev/docs/
web/                     product website and interactive playground
examples/                runnable integration examples
deploy/                  Compose and Kubernetes examples
bench/                   benchmark suites, fixtures and reference measurements
```

## Sponsors

Sponsorship helps maintain the Pressjet engine and SDKs, run compatibility tests, and keep the
documentation and examples up to date.

[Sponsor Pressjet on GitHub](https://github.com/sponsors/tonysantana1492)

## License

Pressjet is [fair source](https://fair.io): the engine and server are under the
[Functional Source License 1.1](LICENSE.md) (FSL-1.1-ALv2), and the SDKs and specification are under
[Apache 2.0](LICENSES/Apache-2.0.txt).

In short: use, modify and self-host Pressjet for any purpose, commercial included, except offering it
to others as a competing PDF rendering product or service. Each release becomes Apache 2.0 two years
after it is published. [docs/licensing.md](docs/licensing.md) explains what is and is not allowed.

## Contributing

Issues and pull requests are welcome; read [CONTRIBUTING.md](CONTRIBUTING.md) first. Report security
issues privately as described in [SECURITY.md](SECURITY.md).
