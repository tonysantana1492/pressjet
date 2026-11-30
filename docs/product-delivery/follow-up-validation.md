# Delivery follow-up

The release candidate fixes discretionary breaks that become available after a line wraps,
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

Each row compares `d2fca62` and `09a4402` and shows the median of five alternating pairs
of 600 requests. The optimized AMD64 binaries used one logical CPU, separate Linux cgroups, 20 untimed warm-up requests and a
disabled result cache. The mixed schedules sent 20% long documents using two server workers,
a queue of six and up to 64 simultaneous load-generator connections. Sequential runs used one
server worker and one client. The p99 covers HTTP 200 responses with a valid PDF.

| Schedule | p99 before → after | Valid PDFs/s before → after | Peak RSS before → after | Cgroup peak before → after |
| --- | ---: | ---: | ---: | ---: |
| Sequential | 1.86 → 2.15 ms | 695 → 705 | 32.68 → 35.52 MiB | 10.68 → 10.63 MiB |
| Mixed, 160 arrivals/s | 9.77 → 11.81 ms | 160 → 160 | 58.47 → 63.37 MiB | 21.26 → 21.35 MiB |
| Mixed, 500 arrivals/s | 37.22 → 29.82 ms | 382 → 440 | 59.64 → 63.52 MiB | 21.84 → 21.86 MiB |
| Mixed, 950 arrivals/s | 59.92 → 64.40 ms | 255 → 234 | 59.54 → 63.09 MiB | 21.71 → 21.61 MiB |

At 160 arrivals/s, the preceding candidate returned 3,000 PDFs and the updated build returned
2,983 PDFs and 17 HTTP 503 responses. At 500 and 950 arrivals/s, every scheduled request
reached the server and each response was a PDF or HTTP 503. The first render after each run
succeeded. There were zero transport errors, generator drops and OOM events. The paired
95% bootstrap intervals for the p99 changes at all four loads span zero. The short runs
do not establish a latency improvement across loads. Sequential anonymous PSS measured
9.35 → 9.36 MiB and file-backed PSS rose from 14.50 to 16.07 MiB. Report process-tree RSS
alongside cgroup memory because shared resident mappings are counted per process in RSS.

A sustained pair at 950 arrivals/s ran for 60 seconds per binary. The candidate served
18,533 PDFs and returned 38,467 HTTP 503 responses, versus 18,494 PDFs and 38,506 responses
before the update. For valid PDFs, p99 moved from 72.78 to 67.09 ms. For 503 responses, p99
moved from 8.18 to 6.10 ms. The cgroup peak moved from 22.25 to 22.42 MiB. Both builds
accounted for all 57,000 arrivals, recovered on the first request after load and had zero OOM events.
The sustained test was one pair and is an overload and recovery check. A separate 60-second
pair at 160 arrivals/s returned all 9,600 PDFs on both builds. The p99 increased from 12.46 to
20.55 ms in that pair.

```sh
python3 scripts/measure-product-delivery.py baseline candidate --cpu 10 \
  --rounds 5 --requests 600 --warmup 20 --cache-bytes 0 --mixed --workers 2 \
  --clients 64 --queue 6 --arrival-rate 950 --cgroup-parent /path/to/delegated-cgroup
```

### Worker communication and repeated text

The HTTP server batches worker frame fields with vectored pipe writes. Multipage documents
reuse the shaped text and measured line breaks for identical single-span labels and paragraphs.
The same invoice, lease and 25–200 page fixtures matched `8c66ecb` byte for byte.

At 950 mixed arrivals/s, five alternating pairs of 600 requests moved median p99 from
34.50 to 32.94 ms and median throughput from 420 to 427 valid PDFs/s. The paired
95% interval for the p99 change was −15.31% to +34.21%. The median cgroup peak moved
from 21.63 to 21.51 MiB. Two alternating 30-second pairs at the same rate moved median p99
from 55.85 to 58.50 ms, with 20,818 valid PDFs before and 20,594 after across both runs.
All 57,000 requests per binary got a PDF or HTTP 503. There were zero transport errors,
generator drops and OOM events. Both binaries rendered the first request after every run.

The short sequential runs showed p99 at 2.33 → 2.92 ms and RSS at 30.75 → 35.31 MiB.
Their cgroup peak was 10.70 → 10.74 MiB. The paired p99 interval spanned −33.88% to
+92.04%. The short and sustained measurements do not establish a general performance improvement.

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

## Earlier follow-up measurements

The two-page invoice, four-page lease and the 25, 50, 100 and 200-page samples matched byte for byte.
The invoice also matched at 144 dpi. The 100-page JSON preview reached its first valid PDF in a
median of 88 ms versus 116 ms in the preceding candidate, over nine alternating local starts.
Removing the intermediate PNG round trip reduced median redaction time from 139 ms to 101 ms
for a ten-page sample over seven alternating runs. The redacted PDF bytes were identical.

An optimized AMD64 HTTP comparison against `fbc4b38` used seven alternating pairs of 500 requests
with 15 untimed requests after the first PDF. Servers ran on one logical CPU in fresh Linux cgroups.
The open schedule sent 160 arrivals per second with 20% long invoices, 12 generator slots and the
result cache disabled. Both binaries completed every request.

| Metric | Baseline | Follow-up |
| --- | ---: | ---: |
| Sequential p95 | 2.641 ms | 2.311 ms |
| Sequential CPU per PDF | 1.84 ms | 1.60 ms |
| Sequential peak process-tree RSS | 38.62 MiB | 39.59 MiB |
| Sequential peak cgroup memory | 20.66 MiB | 20.30 MiB |
| Open mixed p95 | 6.832 ms | 6.675 ms |
| Open mixed p99 | 9.866 ms | 10.071 ms |
| Open mixed CPU per PDF | 2.38 ms | 2.30 ms |
| Open mixed peak cgroup memory | 21.75 MiB | 21.66 MiB |

The paired median change in sequential p95 was −10.78%, with a 95% block-bootstrap interval
from −20.80% to +7.73%. Open mixed p95 changed −2.28%, with an interval from −20.37% to −1.05%.
Sequential anonymous PSS was 18.66 MiB on both builds. Peak RSS still increased and the two
memory methods count pages differently. A separate exploratory schedule at 500 arrivals per
second saturated the generator and lost arrivals on both builds. The host had concurrent work
during that run. The beta 6 saturation rerun is recorded above.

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
- VS Code 1.148 loaded the extension, registered its commands and resolved a UTF-16 source
  range in its real extension host. Full picker interaction, HTML and expanded-template source
  ranges, and synthetic margin and page-break provenance still require acceptance.
- The [recipient checklist](reader-acceptance.md) records the local Firefox and Orca session and
  the temporary Poppler trust-store check. Recipient sign-off requires the actual reader,
  assistive technology, trust store and document intake workflow.
- Package publication, a native Node addon, a Python wheel containing the engine and a
  deployed console remain pending. The console is exercised locally.
