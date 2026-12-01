# Roadmap

Pressjet keeps deterministic output, closed validation and no network access while rendering.

## Available

- **Print HTML.** Beta 2 compiles print HTML and CSS to PDF natively, including PDF/A-2b
  and PDF/UA-1. The optional WeasyPrint service remains a reference renderer.
  [Deployment and validation](self-hosting.md#print-existing-html)
- **Native JSON tables.** The `table` node supports repeating header rows and keeps each row
  together across page breaks. [Document format](document-format.md#nodes)
- **Local agent tools.** `pressjet render`, `pressjet check`, `POST /v1/check`, an Agent Skill and
  reproducible benchmarks support the authoring and validation loop.
  [Agent guide](agents/README.md)
- **Local templates with data.** The TypeScript SDK and `pressjet-template` support bounded
  expansion and repetition. Beta 3 also checks and renders v1 templates
  directly in the native CLI, including multipage invoices. [Template guide](agents/templates.md)
- **Beta 4 on npm and PyPI.** Clean installs from both public registries verified the native CLI
  on Linux x86-64 and ARM64. Each installed CLI passed MCP stdio and Streamable HTTP checks for
  both protocol revisions, including the multipage invoice and authenticated HTTP downloads.
  [npm](https://www.npmjs.com/package/pressjet/v/0.1.0-beta.4) ·
  [PyPI](https://pypi.org/project/pressjet/0.1.0b4/) ·
  [Registry verification](https://github.com/tonysantana1492/pressjet/actions/runs/46321908666)
- **MCP inside the binary.** Connect a local client to `pressjet mcp` or use `POST /mcp` on the server.
  [Client setup](agents/README.md#connect-an-mcp-client-over-stdio)
- **Releases and benchmarks.** GitHub Releases carries Linux x86-64 and ARM64 binaries and
  all four SDKs. The browser playground renders with WebAssembly, and the invoice benchmark
  includes Dompdf and jsPDF. [GitHub release](https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.4) ·
  [Invoice benchmark](../bench/competitors/README.md)

## Next for AI agents

- **MCP distribution.** List Pressjet in the official MCP Registry and ship local integrations
  for Codex, Claude Code and Gemini CLI. Verify tool discovery and multipage invoice rendering
  in each client.
- **Conformance for the open specification.** The document and layout-report schemas are public.
  Add fixtures for every diagnostic, a second implementation and structured-output schema profiles.

[Agent plan](https://github.com/tonysantana1492/pressjet/blob/main/docs/agents/plan.md)

## Engine

- **PDF links.** Text and images can carry HTTP(S) and internal links. PDF/UA output
  includes tagged annotations. [Document format](document-format.md#nodes)
- **HTML float wrapping.** A sized float can share the first lines of the following ordinary
  paragraph. [HTML print profile](html.md)
- **Native SVG.** The `svg` node draws basic shapes and solid paths as vectors.
  [Document format](document-format.md#nodes)
- **HarfRust.** The document engine and flow renderer use the same shaper.
- **react-pdf adapter.** Render supported `@react-pdf/renderer` component trees through the
  WASM SDK. [Migration guide](migrate-to-pressjet.md#from-react-pdf)

## Next for the engine

- **Engine distribution.** Publish the verified `pressjet-engine` package to crates.io.
- **Inline layout.** Extend float wrapping to more block configurations, and paint images inside
  a line of native text.
- **SVG coverage.** Expand the native vector profile beyond solid outlines and basic shapes.

## Later

- **BookStack and CiviCRM benchmark.** Compare Pressjet and Dompdf on the manual and letter batch
  with matching HTML, assets, fonts and limits. Measure latency, valid output throughput, CPU and
  memory, and verify content, pagination, recipient separation and links.
- **Right-to-left text and complex scripts.** Support Arabic, Hebrew and Indic text with
  bidirectional layout and shaping.
- **Emoji and color fonts.**
- **Long-term signatures.** Add PAdES B-T and B-LT with timestamping and revocation data, and
  signing with keys held in a KMS or HSM.
- **Server-stored templates.** Render with data by template ID or content digest.
- **More SDKs.** Java/Kotlin, C#/.NET, Ruby and a Rust client.

## Hosted Pressjet

A managed service with accounts and API keys, usage metering and billing, regional deployments,
and remote MCP with OAuth and agent-scoped budgets.

## Product delivery

[Implementation and validation status](https://github.com/tonysantana1492/pressjet/blob/main/docs/product-delivery/implementation.md) covers the local SDK,
typography, template service, developer preview and advanced PDF operations.
