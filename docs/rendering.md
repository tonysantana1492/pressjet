# Rendering engine

The Rust renderer turns a typed document tree into paginated PDF. Send a
[version 1 JSON document](document-format.md) when your application owns the layout, use a
[template and data](templates.md) for repeatable layouts, or compile
[print-ready HTML and CSS](html.md) into the same tree. The renderer runs without a browser.
Use the optional [WeasyPrint reference worker](architecture.md#optional-html-reference-service)
for its documented print profile. [Native entry points](../crates/pressjet-engine/src/lib.rs) ·
[HTML compiler](../crates/pressjet-html/src/lib.rs)

## From input to PDF

| Stage | What it does | Source and verification |
| --- | --- | --- |
| Parse and validate | The request decoder bounds input and the layout validator checks a closed set of node types, properties and style keys. | [Jobs](../crates/pressjet-engine/src/job.rs) · [Tree validation](../crates/pressjet-engine/src/layout/tree.rs) · [Schema checks](../scripts/check-spec.py) |
| Compile HTML | The compiler parses HTML with html5ever, applies a bounded print CSS cascade and emits native nodes and diagnostics. | [Builder](../crates/pressjet-html/src/build.rs) · [Selectors and tests](../crates/pressjet-html/src/selectors.rs) |
| Lay out | Taffy handles Flexbox and internal grid tracks for table spans. The HTML compiler maps a subset of CSS Grid with explicit columns. Native block flow, table sizing and shaped text provide measured content. Sizes use PDF points internally. | [Layout](../crates/pressjet-engine/src/layout/engine.rs) · [Tables](../crates/pressjet-engine/src/layout/table_grid.rs) · [Typography](typography.md) |
| Paginate | Flow content moves onto generated pages. Break controls, widow and orphan rules, repeated headers and fixed content constrain cuts. Eligible long columns lay out a bounded look-ahead window, with a full pass when the engine cannot prove the cut. | [Paginator and equivalence tests](../crates/pressjet-engine/src/layout/paginate.rs) · [Pagination guide](guides/pagination.md) |
| Paint | Krilla writes pages, text, images, vector paths, links and requested tags or profiles. Native barcodes use vector marks and can interpolate page numbers. | [Painter](../crates/pressjet-engine/src/layout/paint.rs) · [Vectors](../crates/pressjet-engine/src/layout/vector.rs) · [Barcodes](../crates/pressjet-engine/src/barcode/mod.rs) |
| Check and inspect | `check` returns actionable findings with node paths. Development `inspect` reports boxes, line and page information, break decisions, font use and phase timings. | [Layout diagnostics](layout-report.md) · [Inspection implementation](../crates/pressjet-engine/src/inspect/mod.rs) · [Inspection fixtures](../spec/fixtures/inspection) |

## Page design and resources

Use tables for repeated column headings and complete row groups, fixed content for running
headers or footers, and page number substitutions for folios. Explicit breaks and
`keepTogether` can constrain composition. Test oversized rows and groups using actual data.
[Pagination patterns](guides/pagination.md) · [Statement example](examples/statement.md)

Supply PNG or JPEG files as permitted attachments or data URLs, and use the supported SVG
subset for scalable graphics. Download external resources in your application and pass them
explicitly. Resource reuse reduces decoding and font parsing inside a worker but repeated
image placements still count against request pixel limits. Layout, rendering, previews and
uploads have separate limits. [Resources](guides/resources.md) · [Limits](../crates/pressjet-engine/src/limits.rs) ·
[Image handling](../crates/pressjet-engine/src/images.rs)

A fixed renderer build with matching inputs, fonts and settings can generate repeatable unsigned
PDF bytes. Explicit dates, timestamps, encryption, signing and version changes have their own
inputs or randomness. Compare pagination, selectable text and appearance when migrating.
[Fidelity checks](../bench/fidelity/README.md) · [Error handling](errors.md)
