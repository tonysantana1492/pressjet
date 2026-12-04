# Pressjet documentation

Generate paginated PDFs from native JSON or print HTML, inspect their layout, process existing
files and integrate signatures. Choose between a Linux CLI or HTTP server, the native Rust
library and the WebAssembly renderer. [Release availability](release-notes.md) ·
[Capability matrix](capabilities.md)

<div class="pj-cards" markdown>
<a class="pj-card pj-card--dark" href="quickstart/"><small>CLI · HTTP</small><b>Generate your first PDF</b><span>Render an HTML invoice or native JSON.</span></a>
<a class="pj-card" href="sdks/"><small>Rust · SDKs</small><b>Integrate with your app</b><span>Choose a language and runtime.</span></a>
<a class="pj-card" href="agents/"><small>CLI · MCP</small><b>Build an agent workflow</b><span>Render, inspect and repair a layout.</span></a>
<a class="pj-card" href="signing-workflows/"><small>Signing</small><b>Collect signatures</b><span>Choose the PostgreSQL pilot or your own storage.</span></a>
</div>

## Find a guide

| I want to… | Start here |
| --- | --- |
| Understand native rendering and typography | [Architecture](architecture.md) · [Rendering](rendering.md) · [Typography](typography.md) |
| Print HTML or port an existing template | [HTML and CSS](html.md) · [Migration guides](migrate-to-pressjet.md) |
| Build reusable layouts | [Template gallery](examples/index.md) · [Templates](templates.md) |
| Merge, overlay, redact or fill a PDF | [PDF operations](pdf-operations.md) |
| Build accessible, archival or hybrid invoices | [Standards matrix](standards.md) · [Profiles guide](guides/pdf-profiles.md) |
| Sign a PDF and validate its certificate | [Digital signatures and cryptography](pdf-signatures.md) |
| Deploy the service or run at the edge | [Self-hosting](self-hosting.md) · [Browser and edge](guides/browser.md) · [Security](security.md) |
| Compare compatibility and measured performance | [Compatibility](compatibility.md) · [Performance](performance.md) · [Alternatives](comparison.md) |
| Find an exact field, route or error | [HTTP API](http-api.md) · [Document format](document-format.md) · [Layout diagnostics](layout-report.md) |
| Review licensing or contribute | [Licensing](licensing.md) · [Contribution guide](../CONTRIBUTING.md) · [Documentation audit](documentation-audit.md) |
