# Community enhancements on Beta 8

This work builds directly on `release/beta-8`, starting from `d1439cb`. Earlier changes
already delivered the HarfRust migration, AcroForms, signed-input guards, raster redaction, and
the first set of PDF/UA improvements.

## Delivered in this update

- The HTML compiler and tagged painter preserve inline language changes and explicit table
  header associations. Header IDs are scoped to their logical table. The writer checks
  duplicates, unknown targets and cycles before emitting references. Native layouts can
  declare semantic row spans. The Rust and TypeScript template compilers preserve the
  same table attributes. TypeScript and PHP view and text builders expose the attributes directly.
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
  Poppler `pdfsig` verified both signatures. The recipient verifier also accepted both
  approval revisions with the synthetic trust anchors. veraPDF accepted the form before
  and after the approvals. Certificate trust in a real deployment depends on the recipient.
- Chromium's built-in PDF viewer displayed the builder preview. The browser check exercised
  drag-and-drop, keyboard reorder, form and signature fields, table insertion, JSON import
  and export, and a byte-for-byte match between preview and download. The existing browser
  worker also re-rendered the 1- and 200-page invoice examples.
- The serial workspace run passed 221 tests, including the doctest, SDK integration tests,
  signed-input rejection regressions, and the service startup and queue tests. One service
  test timed out during startup in the earlier parallel run and passed in the serial rerun.
- The TypeScript SDK passed all 94 tests, including the tests against a live native server
  and the signing workflow with a synthetic certificate.
- PHPStan passed and the PHP SDK passed all 104 PHPUnit tests against a live native server.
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
| Elapsed time | 98.95 ms | 99.48 ms |
| User + system CPU time | 98.06 ms | 98.85 ms |
| Peak RSS | 44,188 KiB | 47,000 KiB |
| PDF size | 90,683 bytes | 90,683 bytes |

All runs emitted identical PDF bytes, with SHA-256
`08931f48f6c12d6feb3408ff458acee5b2f5c0d16330678c048eca6b74392160`.
The input SHA-256 was `be808d4687654c72a4c2ebb01fd25ec45763c9641bead9c9f64d30fb24d78b82`.
Peak RSS increased by 2.75 MiB (about 6.4%).
These measurements cover local development builds. Run
`cargo run -p pressjet --example compare-render -- path/to/invoice-batch-20.json` to compare
the entry points in process. In the same development environment their medians over 21
warm runs were 58.47 ms directly and 64.82 ms through the SDK, which also checks the input
byte budget. Both produced the same output.

## Changed surfaces and security boundaries

- `crates/pressjet-engine`, `crates/pressjet-html`, and `spec/document.schema.json` contain
  the paint, table, language, resource, merge, and approval changes.
- `crates/pressjet` contains the SDK, its integration tests, and the executable examples.
- `sdks/typescript` and `sdks/php` include the updated authoring properties and schema checks.
- `web/template-builder`, `web/assets/render-worker.js`, and `tools/site/check-builder.mjs`
  contain the editor, its existing worker entry point, and its WASM integration check.
- `bench/pdf-profiles/check-native.py`, `.github/workflows`, `docs`, and `mkdocs.yml`
  include the fixture validation, release checks, and public usage and signing guides.
- `Dockerfile` includes the SDK manifest and stub in the server image's dependency cache
  stage. Cargo verified the resulting manifest-only workspace with `--locked` and the
  AMD64 Docker image built successfully.

The new approval operation accepts only predeclared unsigned fields without lock rules.
Signed documents remain protected from full-document rewrites. The redaction regression
uses synthetic secrets and checks the rebuilt output independently of the preview. The
builder limits input and expansion, checks imported JSON, and applies binding rules without
evaluating JavaScript from a template. The redaction and PDF/UA results cover the exercised
fixtures and profiles.

## Scope still requiring verification or implementation

The native approval chain starts from one unsigned revision with predeclared fields.
The deployed signing pilot retains its invitations, consent, evidence, and distribution workflow.

## Follow-up on Beta 8

- The HTML compiler places `rowspan` and `colspan` cells on native Taffy grid tracks.
  Only tables with effective row spans use this layout. A zero span extends to the end
  of its HTML row group. Joined rows move together across page breaks and header groups
  repeat. A joined group that exceeds the printable area returns a layout error.
- Tagged flattening keeps each widget's place in its existing PDF structure tree.
  It converts the widget's object reference to a marked-content reference, writes back
  the page's parent-tree mapping, and retains the `PrintField` label, role, and control
  state. A tagged widget without usable structure or an appearance returns a typed error.
  Signature and permission checks still run before any document rewrite.
- The native profile validator renders HTML spanning tables and flattens multipage forms
  through the CLI. veraPDF accepted both outputs under PDF/UA-1 and PDF/UA-2. MuPDF checked
  physical cell alignment, the spanning cell background, repeated headers, and the
  flattened text. pypdf checked the structure tree and the retained links.
- Firefox 160 with Orca announced the names of the `Nombre`, `Notas`, and `Referencia`
  fields during keyboard navigation after the form tags received their labels. Orca also
  announced the states of checkbox and radio controls, with incomplete label announcements
  for those controls in this session.
- The serial Rust suite passed 222 tests. The TypeScript and PHP suites passed 94 and 104
  tests against the local server. Cargo packaged and built all three SDK archives in an
  isolated publication workspace.
- GitHub Pages deployed the visual editor and Rust guide from the release branch. The
  browser test on the public editor verified drag-and-drop, keyboard reorder, form fields,
  JSON import/export, and identical preview and download bytes.
  [Deployment](https://github.com/tonysantana1492/pressjet/actions/runs/46667044697)

The same 20-page invoice still produced identical bytes before and after this update.
In a pinned-CPU run of 15 samples per development binary, median elapsed time went from
91.73 ms to 90.36 ms, CPU time from 91.32 ms to 89.98 ms, and peak RSS from 42,012 KiB
to 47,176 KiB. The last difference is about 5.0 MiB. The new multipage rowspan fixture
took 34.48 ms of elapsed time at a median peak RSS of 37,772 KiB in the same setup.

Acrobat verification requires an available Acrobat environment. crates.io publication requires
an account authorized to release the SDK and its engine and HTML dependencies. The existing
Cargo Git dependency on `release/beta-8` is available in the meantime.

## Radio option names and registry packaging

HTML `fieldset` groups write a group tooltip and an independent label for each option.
The field name and option identifiers remain stable for value import/export. The PDF/UA-1
and PDF/UA-2 fixtures preserve `Contacto preferido` as the field tooltip and `Correo`
and `Teléfono` as their widget and structure labels. The fixtures also retain the
`Consentimiento` checkbox label. The independent veraPDF profiles accepted the interactive
and flattened outputs.

Firefox 160.0.1 renders the radio and checkbox labels on their PDF.js annotation sections.
The focusable inputs inside those sections have no `aria-label`. The text inputs in the
same PDF receive their label directly. This explains the observed Orca announcements of
the button state without its name during keyboard navigation. [PDF.js annotation layer](https://github.com/mozilla/pdf.js/blob/master/src/display/annotation_layer.js)

The Rust release script builds the three Cargo packages from a committed source snapshot.
It verifies their build together and writes checksums and the source commit alongside
the archives. Publishing uses an authenticated Cargo session.
