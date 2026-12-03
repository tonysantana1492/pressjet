# PDF accessibility implementation

This rollup starts from Beta 8 at `706da99`. The release already supported tagged page content, headings and bookmarks, internal links, figure descriptions and a PDF/UA-2 finishing pass. The changes here extend that path to interactive forms and preserve additional semantics from HTML and native document trees.

## What changed

- `layout/tree.rs` and `layout/paint.rs` preserve each form control's position in the logical tree. A language change on a block becomes `Lang` on a structure element. Table header scope and column spans are passed to the tagged writer without changing layout.
- `layout/fields.rs` and `layout/fields/accessibility.rs` associate the widgets and descriptions with `Form` elements, `OBJR` and the existing `ParentTree`. Tagged pages use structural tab order. Explicit form tab order that conflicts with reading order is refused.
- Tagged widget appearances share one embedded Liberation Sans font, including a WinAnsi Unicode mapping. Its compressed representation is prepared once per process. The original appearance and refresh code is shared by standard and tagged forms.
- `layout/ua2.rs` and the painter share a single parsing and serialization pass when a PDF/UA-2 document also contains widgets. The standard rendering path produces its usual output without loading the finished PDF again.
- The HTML converter, native schema, user guides and CI validation fixture expose and check the added behavior.

## Verification

The Rust workspace passed 216 tests, covering existing signature and redaction workflows and
the new regression for editing PDF/UA form values without losing widget references or tab order.
The browser SDK example built for `wasm32-wasip1`. Formatting, strict Clippy and the strict
documentation build passed. The independent redaction check also passed on synthetic rotated
PDFs with inactive layers and incremental revisions.

The veraPDF 1.30.4 CLI from the pinned CI image checks the generated PDF/UA-1 and PDF/UA-2 form fixtures, plus the existing accessibility and combined archival fixtures. The structural checks reopen the generated PDFs, verify widget descriptions and their object references, compare logical and keyboard sequence, and inspect table scope, span and language. MuPDF and PDFium check navigation and links on the existing fixtures. Poppler rendered the form for visual review.

```sh
python3 bench/pdf-profiles/check-native.py ./pressjet --check-readers
```

An isolated Firefox 160.0.1 session exposed text-entry, checkbox, radio, combo-box and list-box
roles to AT-SPI for the PDF/UA-2 fixture. Several expected field labels appeared on containing
landmarks. The individual control names observed through AT-SPI were empty, so this inspection
does not establish that a screen reader announces each label during keyboard interaction.

## Rendering benchmark

The earlier 20-page North Quay Supply JSON fixture, with input SHA-256
`be808d4687654c72a4c2ebb01fd25ec45763c9641bead9c9f64d30fb24d78b82`, was rendered by both builds
on Linux x86-64 on CPU 2 of an Intel Core i7-1265U. Both binaries used the Rust 1.100 development
profile with debug sections stripped. CLI runs were alternated after two warm-ups per binary.
These are medians of 11 runs per binary.

| Build | Wall time | CPU time | Peak RSS | Output size |
| --- | ---: | ---: | ---: | ---: |
| Beta 8 baseline | 377.39 ms | 127.19 ms | 46,996 KiB | 90,683 bytes |
| Candidate | 392.87 ms | 113.39 ms | 47,708 KiB | 90,683 bytes |

Every run produced the same PDF SHA-256 `08931f48f6c12d6feb3408ff458acee5b2f5c0d16330678c048eca6b74392160`.
This test measures a development CLI invocation, including startup and disk I/O. A release build
under controlled load is needed to estimate production latency.

## Remaining coverage

Review real documents with Acrobat and assistive technology, including reader keyboard traversal,
announcement of field labels and announcement of individual radio choices. Inline language changes, row spans and explicit
header-ID associations require further work. Form flattening for tagged inputs retains its
existing refusal until the static representation can preserve structure. Combined archival
profiles continue to refuse interactive fields.
