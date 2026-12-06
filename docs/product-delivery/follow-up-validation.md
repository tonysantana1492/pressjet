# Delivery follow-up

The follow-up fixes discretionary breaks that become available after a line wraps,
bounds the left-to-right paint traversal and reuses one paginated layout for local preview
diagnostics and PDF generation. JSON previews expose revision-bound node fragments when requested.
The editor resolves anonymous fragments by JSON Pointer and rejects offsets from an earlier source
revision. The public render and check requests retain their existing contracts.

Go, PHP and Python gained typed associated files and interactive fields, the archive profile values
and optional signing certification. Each SDK also sends application data to stored templates.
The browser preview retains the active download through a failed update. Its packaged worker,
keyboard activation and revision handling were exercised in Edge and Chrome. All four adapters
matched the HTML sample, and the optional print helpers matched inline CSS byte for byte.

The gallery bundle includes source, sample data, previews, PDF downloads and a manifest with hashes
for each example. The image checks compare HTTP to CLI bytes and exercise a revision change on
restart. The local console test restores an online SQLite backup to a new database and checks
revision, usage and revoked and cross-project credentials. It also verifies distinct request IDs
for repeated renders and reports a simulated usage-write failure while returning the PDF.
The redaction check uses independent
OCR and object inspection on 0° and 90° documents with cropping, annotations, an attachment and
an incremental update.

## Beta 6 readiness follow-up

### Performance and fidelity

The invoice, lease and 25, 50, 100 and 200-page fixtures kept identical PDF bytes against
release commit `d2fca62`. The invoice matched at 144 dpi. Arabic joining forms are reshaped
at unsafe line boundaries. The regression test checks the individual line forms, preserved
source byte ranges and measured widths.

Measure local performance with `scripts/measure-product-delivery.py`. Report process-tree RSS
alongside cgroup memory because shared resident mappings are counted per process in RSS.

```sh
python3 scripts/measure-product-delivery.py baseline candidate --cpu 10 \
  --rounds 5 --requests 600 --warmup 20 --cache-bytes 0 --mixed --workers 2 \
  --clients 64 --queue 6 --arrival-rate 950 --cgroup-parent /path/to/delegated-cgroup
```

The HTTP server batches worker frame fields with vectored pipe writes. Multipage documents
reuse the shaped text and measured line breaks for identical single-span labels and paragraphs.
The same invoice, lease and 25–200 page fixtures matched `8c66ecb` byte for byte. The raw
results of the earlier timing runs are not kept in this repository, so their figures are not
repeated here.

### Reader interoperability and accessibility

MuPDF and PDFium saved edits independently and reopened each other's results. The account
name, checkbox selection, field labels and required and read-only flags survived. Poppler and
pyHanko verified the test signature and detected altered bytes. pyHanko also rejected an
untrusted chain and a later page insertion prohibited by the original certification policy.
The [recipient checklist](reader-acceptance.md) covers the target reader and trust store.

The native [PDF/UA-2 checks](../../bench/pdf-profiles/README.md) validate two PDFs produced
by Pressjet, one from JSON and one from HTML. The cases cover structural destinations,
headings, figures, lists, tables, quotations and links. MuPDF and PDFium also resolve the
correct page for repeated bookmark titles. The writer enables the profile per document. It supports PDF/UA-2 as a standalone profile with destinations at headings.
Interactive form validation uses default PDF output.

## Earlier follow-up checks

The two-page invoice, four-page lease and the 25, 50, 100 and 200-page samples matched byte for byte.
The invoice also matched at 144 dpi. The redacted PDF bytes were identical after removing the
intermediate PNG round trip. The raw results of the earlier timing runs are not kept in this
repository, so their figures are not repeated here.

```sh
python3 scripts/check-product-delivery.py baseline candidate --extended
python3 scripts/measure-product-delivery.py baseline candidate --rounds 7 --requests 500 --warmup 15
python3 scripts/measure-product-delivery.py baseline candidate --rounds 7 --requests 500 --warmup 15 \
  --mixed --clients 12 --arrival-rate 160 --cache-bytes 0 --cgroup-parent /path/to/delegated-cgroup
python3 scripts/check-local-delivery.py candidate
python3 scripts/check-template-image.py pressjet:ci
```

## Release checks still open

- The native ARM64 image check runs in CI. The local image check used AMD64.
- VS Code loaded the extension, registered its commands and resolved a UTF-16 source
  range in its real extension host. Full picker interaction, HTML and expanded-template source
  ranges, and synthetic margin and page-break provenance still require acceptance.
- The [recipient checklist](reader-acceptance.md) records the local Firefox and Orca session and
  the temporary Poppler trust-store check. Recipient sign-off requires the actual reader,
  assistive technology, trust store and document intake workflow.
- A native Node addon and a deployed console remain pending. The console is exercised locally.
