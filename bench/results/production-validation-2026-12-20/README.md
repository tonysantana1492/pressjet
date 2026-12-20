# Static GNU selective reuse — production validation

December 20, 2026 · Linux x86-64 · Core i7-1265U · PressJet 0.1.1, a33cdcd1 with local changes.

**Hold the general rollout.** The [predefined gate](gate.txt) failed. Memory stayed within
10% of musl on the tested worker and HTTP peaks. Variable invoices fell below 900 PDFs/s
in two of three trials. A successful repeat had only 0.8% headroom at its slowest point.
There was no production request trace available for this run. The application examples
below use test data and should not be taken as a measured customer traffic distribution.
No deployment or change to public benchmarks was made.

The [binary hashes](../selective-2026-12-20/binaries.sha256) identify base (musl),
final (previous tuned static glibc), and selective (candidate). All measurements below
refer to the candidate unless a control or separate runtime is identified. Its
[build](../../../scripts/selective/README.md) uses a private krilla patch and a build flag.
The normal release process does not activate it.

## Single-core gate

AC power, isolated CPU 2 with sibling 3 reserved, one worker, 1 GiB, no completed PDF cache or
access log, eight clients on CPUs 8–11. Each build ran variable then standard invoices for
180 seconds each in the same container. Each title is unique. Variable lines change the
description and amount. Thresholds apply to every five-second interval for this particular
one-page workload. All six [runs](http.jsonl) had zero refusals.

| Build | Standard PDFs/s | Minimum | Variable PDFs/s | Minimum | Variable intervals below 900 |
|---|---:|---:|---:|---:|---:|
| musl | 591.31 | 475.93 | 577.74 | 449.97 | 36/36 |
| Previous static GNU | 779.87 | 681.46 | 735.87 | 631.00 | 34/36 |
| Selective | 2041.12 | 1170.27 | 987.23 | 795.39 | 17/36 |

In the [main variable trial](varied-selective.jsonl) the 17 misses were consecutive.
Core thermal throttle time did not increase in that run. Other activity rose above
2.7 core equivalents during those intervals. The [earlier trial](contention/http.jsonl)
had 8 misses and a minimum of 669.57. A subsequent [repeat](repeat/http.jsonl) reached
1060.33 with a minimum of 906.90, no misses and no refusals. CPU isolation did not isolate
package power or frequency. External load varied even after waiting for an idle interval.
These runs cannot separate the effects of temperature, power limits and other activity.

HTTP peak total / anonymous changes versus musl were +3.29% / +1.78% standard and
+0.20% / +0.80% variable. Across [11 worker cases](workers.json), three passes per
build, the worst median peak changes were −1.16% total and −0.57% anonymous.
Against the previous static GNU build, total peak RSS rose 11.35% on report-12 and
10.22% on report-240. The maximum anonymous change was +0.40% on that comparison.

## Business documents

[Input generator](../../perf/gallery.py) · [Samples](gallery.jsonl) · [Medians and PDF hashes](gallery-check.json)

One worker pinned to CPU 2, eight clients, 1 GiB, result cache disabled. Three fresh
containers per build in rotating order. Each ran all four stages without restarting,
with 16 warm-ups per stage. Peak cgroup memory sampled every 10 ms. The 31 gallery
requests were 13,012–166,944 bytes and bypassed reuse. Service invoices used the
repository invoice template with 1–6 items, changing customer, invoice number and
amounts (1,078–2,790 bytes). Mixed traffic replaced every tenth invoice with a
gallery document. Gallery and mixed stages alternated two API keys by submission
index. Concurrent workers may receive requests in a different order.

| Stage | Requests per pass | musl PDFs/s | Previous GNU | Selective | Selective total / anon peak vs musl |
|---|---:|---:|---:|---:|---:|
| Service invoices | 2000 | 804.01 | 1079.44 | 1228.14 | +7.94% / +7.27% |
| Gallery × 8 | 248 | 142.32 | 158.22 | 155.42 | −20.03% / −20.95% |
| Mixed | 2000 | 553.87 | 715.86 | 771.84 | −22.73% / −24.61% |
| Service invoices again | 2000 | 827.17 | 1216.01 | 1125.52 | −35.51% / −43.57% |

Across 56,232 measured responses the ordered small-PDF digests matched across builds
and passes. The 31 large inputs yielded 32 byte sequences. The monthly report had
two encodings, also observed on musl. All encodings of each input matched in Poppler
layout text and RGB pixels at 96 dpi. This does not verify every interactive PDF feature.
[46 CLI fixtures and 116 mixed worker jobs](fidelity.txt) matched byte for byte.

## Queues and durable work

The [first 12 pairs](paired-check.txt) of one-worker HTML invoice and lease loads
improved throughput from 124.35 to 142.23 PDFs/s but raised median lease p95 from
81.31 to 94.75 ms. [Repeating](paired-base-check.txt) gave 108.86 vs 95.54 ms and
[comparing to GNU](paired-final-check.txt) gave 95.02 vs 95.45 ms. The strict
no-increase rule failed twice. All candidate invoice p95s were below 150 ms.
The two-worker [115 ms](mixed-check.txt) and three-worker [60 ms](wait-60-check.txt)
configurations passed their paired checks. [100 ms](wait-100-check.txt) missed on
lease latency. See also [worker counts](workers.jsonl), [reservation](reservation.jsonl),
[unpinned](local-all.jsonl) and [pinned](local-0.jsonl) local runs.

Each [scale](../../scale/README.md) run used 10,000 batched invoices and 2,000 HTML jobs.
PostgreSQL, two APIs and MinIO completed 96,000 documents without loss or duplication.

| Object store | 1 worker | 2 workers | 4 workers | 4 with one stopped at 31% |
|---|---:|---:|---:|---:|
| [Disk](scale-disk.json) PDFs/s | 57.02 | 129.32 | 220.85 | 219.22 |
| [Memory](scale-memory.json) PDFs/s | 73.16 | 181.82 | 365.63 | 253.86 |

## Coverage

- [500 distinct invoices](independent.jsonl) in 0.480 s with one client and 0.209 s
  with eight. [Warm HTTP](throughput.jsonl) and [1–500 pages](pages.jsonl) include
  Gotenberg. The 500-page median was 1167.8 ms vs [1035.3 musl](pages-base.jsonl)
  and [1164.3 previous GNU](pages-final.jsonl). These sequential trials were CPU
  pinned without the isolated partition. [20 and 200 invoice batches](batch.txt).
- [Photos and text](photos-selective.jsonl) vs [musl](photos-base.jsonl), and
  [private memory](private-selective.jsonl) vs [musl](private-base.jsonl).
  500 photos took 148.78 vs 152.31 MiB median total peak, 499 vs 447 ms.
- [504 measurements](competitors.csv) of JSON, HTML, Gotenberg, Browserless,
  dompdf, jsPDF, react-pdf and WeasyPrint at 1, 100 and 500 lines. [Forme HTTP](forme-http.csv)
  and [matched pages](forme-matched.csv) added 378 samples. All 882 passed footer
  checks. [Sibling](siblings.txt) and [nested](nested.txt) page breaks matched Chromium
  in 48/48 and both references wherever they agreed.
- [Native CLI](native.jsonl), [Node](node.jsonl), [Chrome](browser.jsonl),
  [mixed Node](mixed-node.jsonl), [Chrome startup](forme-chrome.jsonl) and
  [Edge startup](forme-edge.jsonl). Browser and Node use the separate 0.1.1 WASM runtime.
- [Lease resources](leases/resources-summary.csv) and [fidelity](lease-check.md),
  [forms](forms.jsonl), [mixed fields](forms-mixed.jsonl), [redaction](redaction.json),
  [signing](signing.jsonl) and [startup](startup.json). The separate 0.1.1 engine
  examples supplied [speed](speed.jsonl), [instruction checks](perf-check.txt) and
  [PAdES](pades.txt). Those examples do not exercise the patched HTTP worker.

## Extended validation

- [Signing](signing.jsonl) across three 60-second trials yielded medians of
  4797 views/s and 856 generations/s with two workers. The [WASM workspace](workspace.json)
  exercised inspection, contracts up to 200 pages and a named form field.
- [Paged media](paged-check.txt), [100 generated inputs](paged-fuzz.txt),
  [reader checks](paged-readers.txt), [native PDF profiles](ua2.txt),
  [Forme and PressJet WASM profiles](forme-ua2.txt) and [barcode stamps](barcodes.txt)
  passed. [CLI instructions](paged-performance.csv) used a temporary parser adjustment
  accepting the hybrid CPU perf label `cpu_core/instructions/u`. The extra example
  build began near this run, so use instruction counts rather than its wall times.
- [HTTP](paged-http.jsonl) used 240 PDFs per worker configuration (1/2/4/8).
  [Endurance](paged-endurance.jsonl) completed 7200 PDFs in 30 rounds, one worker,
  at 109.2 PDFs/s. Sampled anonymous memory went from 4924 to 5148 KiB with a peak
  of 5204 KiB. [Page, heap and timeout probes](paged-recovery.jsonl) all recovered
  on the next request. [Durable paged jobs](paged-durable.json) added 6200 documents
  without loss or duplication, including a worker interruption.

- The unpatched in-process [scale example](paged-scale.csv) verified 10,000 pages,
  100,000 references and 50,000 footnotes in 21.26 seconds median across three runs.
  [Editorial scale](paged-editorial.csv) passed through 1,000 headings. Neither
  uses the HTTP server, whose page limit is 2,000.

## Additional release controls

The published [0.1.0 musl](throughput-previous.jsonl) and [0.1.1 dynamic GNU](throughput-gnu.jsonl)
controls reached 638 and 1033 PDFs/s respectively in the eight-client 20-second trial.
Their 500-page medians were [848 ms](pages-previous.jsonl) and [841 ms](pages-gnu.jsonl).
The candidate took 1168 ms. Load and frequency differed across those sequential runs.
[Invoice and lease text and raster hashes](mixed-output.txt) agreed with both static releases.

An additional 504 interleaved HTTP measurements compared the candidate with published
musl binaries. All footer checks passed. The 500-line medians were as follows.

| Paired run | Release JSON ms | Candidate JSON ms | Release HTML ms | Candidate HTML ms |
|---|---:|---:|---:|---:|
| [0.1.0](release-0.1.0.csv) | 23.35 | 23.17 | 44.11 | 36.67 |
| [0.1.1](release-0.1.1.csv) | 23.50 | 23.12 | 44.65 | 36.58 |

## Reproduction and release decision

Run from the repository root with the [three binaries](../selective-2026-12-20/binaries.sha256),
Linux cgroup v2, Docker, Poppler, Node and the compiled TypeScript SDK. The gallery
runner writes fresh results and stores local PDF samples for comparison. The archived
evidence here contains digests only. The gate exits 1 on this dataset by design
because of the missed five-second intervals.

```sh
sha256sum -c bench/results/selective-2026-12-20/binaries.sha256
bash bench/perf/gallery.sh target/gallery-validation
python3 bench/perf/selective.py check bench/results/production-validation-2026-12-20
```

See the [thermal and worker method](../selective-2026-12-20/README.md), the
[comparison harness](../../competitors/README.md), the [scale driver](../../scale/README.md)
and [paged tests](../../paged-media/README.md). The competitor matrix is summarized
[here](competitors-summary.csv). The 900 PDFs/s threshold is specific to the short
invoice test. Slower rates for contracts or durable jobs alone would not fail it.

Before general release, replay sanitized customer requests on the intended host with
representative co-tenancy. Record the share of eligible requests, five-second minima,
per-document memory peaks and lease p95 against the current deployed binary. Keep the
candidate opt-in until those tests pass and the patched build has a release path.
