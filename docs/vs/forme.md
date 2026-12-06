# PressJet vs Forme

Forme and PressJet are the closest alternatives: both are Rust PDF engines without a browser,
both build for native code and WebAssembly, render print HTML and React, Preact, Vue and Svelte
components, render templates with data, run a self-hosted HTTP API and expose an MCP server.
They differ in what surrounds the engine.

## Choose PressJet when

- You want **electronic signature workflows** in the same product: [PressJet Sign](../signing.md),
  [PressJet Cloud](../cloud.md) and the [Signing API](../signing-library.md), with multi-signer
  envelopes, sealed PDFs and signed evidence.
- You need **PAdES B-T, B-LT and B-LTA** signatures, validation, or keys in an HSM or cloud KMS.
- You need **Factur-X or ZUGFeRD** invoices, **AES-256 encryption**, stamps and watermarks on
  existing PDFs, barcodes, charts or fillable forms.
- You manage templates on a server with a **versioned registry**, render **batches of 10,000
  records**, or serve many teams with **multi-tenancy, quotas and usage**.
- You want typed SDKs for **Go, PHP and Python** over HTTP, or a [layout check](../layout-report.md)
  that tells a program or an AI agent which node to fix.

## Choose Forme when

- You want a **managed hosted API** today. PressJet is self-hosted only.
- You need **in-process Python** through WASI; PressJet's Python SDK calls the HTTP API or the
  CLI.
- You prefer an **MIT** license. PressJet's engine and server are FSL-1.1-ALv2, which becomes
  Apache 2.0 two years after each release; its SDKs are Apache 2.0.
- Your fixtures are the ones Forme was faster on in our measurements (below).

## Key differences

| | PressJet | Forme |
| --- | --- | --- |
| Templates | JSON templates with `field` and `each`, stored by ID in a directory or versioned registry, batches, [visual builder](../guides/visual-templates.md) | Inline or stored compiled JSON templates |
| PDF operations | Merge, overlay, redact, encrypt, rasterize, page assembly, forms | Merge, redact, rasterize, X.509 certification |
| Standards | PDF/A-2b, 3b, 4, 4f; PDF/UA-1, UA-2; Factur-X | PDF/A-2, 3, 4; PDF/UA-1, UA-2 |
| Signatures | PAdES B-B to B-LTA, validation, HSM and cloud KMS | X.509 certification |
| E-signature workflows | Three modes, up to 128 recipients | — |
| Hosting | Self-hosted | Self-hosted and managed |
| License | FSL-1.1-ALv2 (Apache 2.0 after two years); SDKs Apache 2.0 | MIT |

## Measured

Paired trials with PressJet Beta 6 and Forme HTML 0.34.1: PressJet had the lower Node/WASM
median for a 500-line invoice (70.58 ms against 309.69 ms). Forme had the lower median for the
one-line CLI invoice and for the Anvil and Sparksuite Node/WASM templates, and the Chrome PDF/UA-2
comparison's interval covered parity, with both outputs passing veraPDF.
[Method and data](../performance.md) · [Forme's published corpus](https://parity.formepdf.com/)

## Move from Forme

[Migration guide](../migrations/forme.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
