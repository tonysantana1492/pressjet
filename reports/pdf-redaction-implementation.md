# Secure redaction implementation

This branch extends the local 144 dpi rectangular redaction already available in Beta 8. It keeps the rectangle array command and adds byte-bound planning, preview, whole-page and image masks, Unicode literal and regex search, metadata-only rebuilding, and sequential batch application. The public engine entry points take in-memory PDF bytes, typed plans, and caller-supplied resource limits.

## Implementation

- `crates/pressjet-engine/src/redact.rs` defines the request, plan, errors, and limits. `redact/index.rs` maps interpreted glyphs and images to physical displayed-page coordinates in the same coordinate system used to rasterize the output.
- `redact/pixels.rs` replaces the selected pixels before encoding them. The fresh PDF contains one image per page and page drawing instructions. The preview adds its own text banner outside the image. `redact/history.rs` checks current and earlier revisions for signature evidence before any rewrite.
- `crates/pressjet-server/src/redaction.rs` publishes private files exclusively and reports per-job batch outcomes.
- `scripts/check-redaction.py` checks the saved files with qpdf, Poppler, Tesseract, and pypdf. The existing CI redaction job now runs that expanded check. Unit cases in `redact/tests.rs` exercise page rotations, fractional crops, user units, repeated images, review gates, byte binding, resource bounds, and prior signature evidence.
- `docs/guides/redaction.md` documents the CLI and engine APIs. `bench/redaction/compare.py` reproduces the matched native comparison.

## Verification

- `cargo test --locked --workspace` passed all 215 tests, including the existing merge, append, AcroForms, and signature regressions.
- Workspace Clippy with warnings denied, formatting, the `wasm32-wasip1` browser example check, the strict MkDocs build, and the repository license notice check passed.
- The local forensic script passed on both 0° and 90° source pages with incremental updates. qpdf and pypdf confirmed a fresh PDF graph and inspected objects and decoded streams. Poppler found no source text. Tesseract recovered the adjacent note and found neither the selected secret nor the inactive layer text. The fixture makes the inactive layer visible separately to confirm that it contains readable text.
- PDF.js 6.5.438 opened the final and preview PDFs and inspected their image and text operations. PDFium 153.0.7999.0 rasterized both and confirmed that only the preview exposed the banner as text.

## Matched native benchmark

The benchmark generated the same ten-page PDF once and used the same coordinates on both builds. The baseline was `b382068`. Both binaries used the Rust 1.100 development profile on Linux x86-64 with an Intel Core i7-1265U, and both had debug sections stripped. The table reports medians of nine runs after warm-up with command order reversed on alternate rounds. CPU time sums user and system time. Wall time includes command startup and writing the output to disk. Wall times on this host are too variable to support a production latency claim.

| Command | Wall time | CPU time | Peak RSS | Output bytes |
| --- | ---: | ---: | ---: | ---: |
| Baseline rectangles | 845.59 ms | 166.46 ms | 27,972 KiB | 172,181 |
| Candidate rectangles | 842.68 ms | 170.56 ms | 31,064 KiB | 172,181 |
| Candidate plan | 693.55 ms | 6.10 ms | 22,460 KiB | 554 |
| Candidate preview | 804.53 ms | 169.35 ms | 31,572 KiB | 173,118 |
| Candidate apply | 673.85 ms | 159.42 ms | 30,924 KiB | 172,181 |

The matching rectangle operation used about 3 MiB more peak memory on this fixture. Planning took 6.10 ms of CPU and produced a 554-byte plan. Preview and application each rasterize the complete source in a separate command.

```sh
python3 bench/redaction/compare.py ./baseline-pressjet ./candidate-pressjet
```

## Boundaries and risks

All outputs are raster PDFs. Selectable text, tagging, accessibility structure, form behavior, and revision history are discarded. Automatic matching is limited to the supported searchable text the renderer interprets on each page. An operator must inspect the displayed result, especially on scans and pages with layered, unmapped, or visually reordered content. Image masks cover the occurrence's rectangular bounds and can cover intersecting content. A plan digest detects changes and binds the original bytes. The plan and preview need the same access controls as the original.

The local input, page, pixel, revision, and output limits bound the supported workflow. Compressed source resources still depend on the limits and behavior of the underlying PDF decoders. HTTP exposure would require separate validation of resource exhaustion and isolation. PDF/UA validation and acceptance runs in Adobe Acrobat and the browser applications remain pending.
