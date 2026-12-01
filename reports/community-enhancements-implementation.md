# Community enhancements on Beta 8

This work builds directly on `release/beta-8`, starting from `d1439cb`. Earlier changes
already delivered the HarfRust migration, AcroForms, signed-input guards, raster redaction, and
the first set of PDF/UA improvements.

## Delivered in this update

- The HTML compiler and tagged painter preserve inline language changes and explicit table
  header associations. Header IDs are scoped to their logical table. The writer checks
  duplicates, unknown targets and cycles before emitting references. Native layouts can
  declare semantic row spans.
- The `pressjet` Cargo SDK takes borrowed PDFs and caller-owned images and binary fonts.
  It exposes native and HTML rendering, forms and accessibility, templates, merge, signing
  and redaction with typed errors. It reuses the engine and HTML compiler and introduces no
  third-party Rust dependency.
- The browser template builder edits page blocks, including interactive widgets, repeating
  regions and conditional content. It renders on the existing WASM worker. The PDF viewer
  and download share one Blob for the accepted revision. Bound input and stale-result
  handling keep longer edits isolated from the UI.
- An explicit in-memory approval sequence fills predeclared signature fields in incremental
  revisions. It preserves all bytes from prior approvals, refuses edits to previously filled
  fields, and rejects a signed document as an unsigned starting point. Existing certification,
  redaction, merge, form and signing paths retain their original policies.

## Evidence

- veraPDF 1.30.4 accepted the multipage PDF/UA-1 and PDF/UA-2 fixtures after inline-language
  and table-reference changes. pypdf separately checked the header IDs, logical widget order,
  language tags, and forward and reverse links between the structure tree and PDF widgets.
- The SDK example rendered and filled a tagged intake form, generated a redaction preview,
  signed, and saved two sequential approvals by different synthetic PKCS#12 identities.
  Poppler `pdfsig` verified both signatures. veraPDF accepted the form before and after the
  two approval revisions. Certificate trust in a real deployment depends on the recipient.
- Chromium's built-in PDF viewer displayed the builder preview. The browser check exercised
  drag-and-drop, keyboard reorder, form and signature fields, table insertion, JSON import
  and export, and a byte-for-byte match between preview and download. The existing browser
  worker also re-rendered the 1- and 200-page invoice examples.
- The serial workspace run passed 220 tests, including the doctest, SDK integration tests,
  signed-input rejection regressions, and the service startup and queue tests. One service
  test timed out during startup in the earlier parallel run and passed in the serial rerun.
- The redaction regression script passed OCR, PDF object inspection, and CLI workflow
  checks against native source files with incremental revisions at 0° and 90° rotations.
- MuPDF and PDFium edited and reopened the same form, preserving values, labels, and flags.
  The recipient verifier accepted the certified fixture and rejected unsigned and modified
  copies.
- Cargo packaged and verified the SDK, engine, and HTML archives together in a release
  staging copy. An external Cargo project also compiled and ran the SDK example as a path
  dependency. The workspace retains its existing private publication policy.

## Same 20-page invoice benchmark

Both stripped development-profile CLI builds ran `pressjet render` on the same local JSON
fixture and logical CPU. The commands alternated order over 15 measured runs after two
warmups. Here are the medians of the full CLI operation, including startup and file output.

| Measurement | Before (`d1439cb`) | This update |
| --- | ---: | ---: |
| Elapsed time | 90.53 ms | 90.81 ms |
| User + system CPU time | 80 ms | 80 ms |
| Peak RSS | 44,308 KiB | 46,600 KiB |
| PDF size | 90,683 bytes | 90,683 bytes |

All runs emitted identical PDF bytes, with SHA-256
`08931f48f6c12d6feb3408ff458acee5b2f5c0d16330678c048eca6b74392160`.
The input SHA-256 was `be808d4687654c72a4c2ebb01fd25ec45763c9641bead9c9f64d30fb24d78b82`.
The CPU counter reports in 10 ms increments. Peak RSS increased by 2.24 MiB (about 5.2%).
These measurements cover local development builds. Run
`cargo run -p pressjet --example compare-render -- path/to/invoice-batch-20.json` to compare
the entry points in process. In the same development environment their medians over 21
warm runs were 58.47 ms directly and 64.82 ms through the SDK, which also checks the input
byte budget. Both produced the same output.

## Changed surfaces and security boundaries

- `crates/pressjet-engine`, `crates/pressjet-html`, and `spec/document.schema.json` contain
  the paint, table, language, resource, merge, and approval changes.
- `crates/pressjet` contains the SDK, its integration tests, and the executable examples.
- `web/template-builder`, `web/assets/render-worker.js`, and `tools/site/check-builder.mjs`
  contain the editor, its existing worker entry point, and its WASM integration check.
- `bench/pdf-profiles/check-native.py`, `.github/workflows`, `docs`, and `mkdocs.yml`
  include the fixture validation, release checks, and public usage and signing guides.
- `Dockerfile` includes the SDK manifest and stub in the server image's dependency cache
  stage. Cargo verified the resulting manifest-only workspace with `--locked`.

The new approval operation accepts only predeclared unsigned fields without lock rules.
Signed documents remain protected from full-document rewrites. The redaction regression
uses synthetic secrets and checks the rebuilt output independently of the preview. The
builder limits input and expansion, checks imported JSON, and applies binding rules without
evaluating JavaScript from a template. The redaction and PDF/UA results cover the exercised
fixtures and profiles.

## Scope still requiring verification or implementation

Manual Acrobat and screen-reader announcement tests remain open. Native row-span tags
represent row geometry supplied by the layout author. HTML row-span layout and tagged form
flattening need additional work. The native approval chain remains in memory and does not
resume arbitrary externally modified PDFs. The deployed signing pilot retains its existing
invitations, consent, evidence, and distribution workflow. Registry publication and a
public website deployment are separate release actions.
