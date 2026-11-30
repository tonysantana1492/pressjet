# Product delivery implementation

This branch contains a local candidate. The release decisions in the numbered specifications apply
individually.

| Step | Implemented | Remaining release evidence |
| --- | --- | --- |
| 01 | Invoice fingerprint, two-page PDF parity, text geometry, 144 dpi raster check and paired Linux HTTP runner with latency, CPU, RSS and failure counts | Extend controlled measurements to the full release corpus, equivalent optimized builds and the supported architecture matrix |
| 02 | Packable WebAssembly SDK, browser worker, edge isolate example and four adapters | Microsoft Edge validation and registry installation of a published build |
| 03 | Bidirectional runs, joining context across style spans, logical text on tagged output and visible discretionary hyphens | Reader review of bilingual samples and the full typography fixture set |
| 04 | `pressjet dev` with revision recovery, named geometry overlay, status and downloadable PDF. VS Code commands start previews and navigate to literal anchor IDs | Editor-host acceptance and source mapping for unnamed nodes, margins and inferred breaks |
| 05 | Read-only named template registry, data-only HTTP route with digest, scoped permission, TypeScript call and Docker Compose | Build and run the release image on AMD64 and ARM64 |
| 06 | Invoice and dispatch gallery with generated thumbnails, browser preview component and optional print CSS | Compatibility matrix for the embedded view and print examples |
| 07 | Loopback console with SQLite, project credentials, revision activation and usage history. The console invokes the existing CLI | Console Compose build and recovery exercise before wider use |
| 08 | Rust example, Node.js runtime via Wasm and a Python Wasmtime example | An application pilot and packaging decisions for a crates.io release, native Node addon and Python wheel |
| 09 | Single-line text and checkbox fields in native pages, initial appearances, flags and accessible labels in the widgets | Two-viewer reader acceptance and a pilot intake workflow |
| 10 | Local flattened redaction with bounded rectangles, new image-only PDF, discarded source objects and exclusive output creation | Independent OCR and a rotated, scanned and revised PDF corpus before exposing the operation on HTTP |
| 11 | A final-document option on signing with a DocMDP policy and tests for the signature dictionary | A recipient acceptance run on allowed edits, incremental modifications and certificate trust |
| 12 | PDF/A-3b and PDF/A-4f with verified associated file bytes | Recipient acceptance. PDF/UA-2 requires writer and validator support beyond the available PDF/UA-1 path |

## Evidence collected

- The published beta.5 and the candidate yielded identical bytes for the two-page invoice,
  the lease and repeated invoice layouts with 25, 50, 100 and 200 pages. The invoice matched
  line by line and pixel by pixel at 144 dpi. Narrow and wide justified paragraphs in English
  and Spanish also matched byte for byte.
- The local template endpoint and an unprivileged, read-only AMD64 container using the
  candidate executable returned the same invoice as the CLI. The console retained usage
  across restart, refused a cross-project key and preserved an active revision after a failed
  activation.
- The packaged SDK ran in Chromium 157 and a local edge-worker runtime. React, Preact, Vue and
  Svelte produced the same extracted invoice text and diagnostics as plain HTML.
- An independent reader saved and reopened a text field and a checkbox. The redacted
  sample retained adjacent text as pixels and contained fresh page images without source
  annotations, extractable text or metadata. veraPDF passed the PDF/A-3b and PDF/A-4f
  samples from both native and HTML layouts, and the HTML PDF/A-2b and PDF/UA-1 fixtures. Extracted attachment bytes matched the original data.
- A test certificate validated independently. Direct byte tampering failed the signature
  check, and the validator rejected an incremental page addition. The receiving viewer still
  needs its own trust and certification check.

## Run the local checks

```sh
cargo test --workspace --locked
python3 scripts/check-local-delivery.py target/debug/pressjet
python3 scripts/check-product-delivery.py /path/to/baseline /path/to/candidate --extended
python3 scripts/measure-product-delivery.py /path/to/baseline /path/to/candidate --rounds 5
```

Use the [SDK guide](../../sdks/wasm/README.md) for a local tarball. The WebAssembly package workflow
produces a tarball and checksum and tests installation from an empty directory.

## Try the local operations

```sh
pressjet dev docs/agents/examples/invoice.template.json --data docs/agents/examples/invoice.data.json
pressjet redact original.pdf rectangles.json redacted.pdf
```

The redaction input is a JSON array with `page`, `x`, `y`, `width` and `height` in each object.
Page numbers start at one. Positions are in points from the displayed page's top left. The output
is a new image-only PDF at 144 dpi. Inspect the marked area before sharing the result. This preview
operation handles unsigned, unencrypted PDFs and caps documents at 20 pages, regions at 256 and
decoded output at 35 million pixels or the configured lower limit.

[Delivery plan](README.md) · [Templates over HTTP](../self-hosting.md#render-a-stored-template) ·
[Local console](../../services/local-console/README.md) · [PDF fields and associated files](../document-format.md)
