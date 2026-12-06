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
