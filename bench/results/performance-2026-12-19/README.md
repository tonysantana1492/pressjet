# PressJet 0.1.1 performance, December 19, 2026

Linux x86-64, Intel Core i7-1265U. The HTTP tests below ran sequentially after compilation finished. Each renderer had logical CPU 2 and a 1 GiB limit. PressJet used one worker with its cache and access log disabled. Each invoice had a unique title. These are single-session observations, with no randomized release order.

## One-page invoices

[Driver](../../bench.py) · 20 seconds per client count with persistent HTTP connections. Each cell gives PDFs/s and p95 latency.

| Release and build | One client | Eight clients | 500-page median | Data |
|---|---:|---:|---:|---|
| 0.1.0 musl | 530.55 / 2.2 ms | 618.23 / 14.0 ms | 936.8 ms | [Throughput](throughput-previous.jsonl) · [Pages](pages-previous.jsonl) |
| 0.1.1 musl | 516.04 / 2.2 ms | 619.65 / 14.4 ms | 937.1 ms | [Throughput](throughput.jsonl) · [Pages](pages.jsonl) |
| 0.1.1 glibc | 649.12 / 1.9 ms | 926.03 / 15.0 ms | 832.0 ms | [Throughput](throughput-gnu.jsonl) · [Pages](pages-gnu.jsonl) |
| Gotenberg 9.10.3 | 3.57 / 302.2 ms | 2.85 / 3796.2 ms | 3802.3 ms | [Throughput](throughput.jsonl) · [Pages](pages.jsonl) |

The 0.1.1 static build served 2.7% fewer PDFs/s with one client and 0.2% more with eight than 0.1.0 static. The difference between the two 0.1.1 packages was larger. The measurements do not isolate the effect of the allocator, compiler or C library.

Reproduce with the released x86_64 Linux binaries mounted into python:3.13-slim. Use the ports from bench.py, PRESSJET_MAX_NODES=200000 and PRESSJET_MAX_PAGES=2000. Run throughput with --clients 1 8 --seconds 20, then long with --pages 1 6 50 100 200 500 (three timed renders after sizing). Only the 0.1.1 musl run included Gotenberg.

## Fixed count

Run [independent.py](../../independent.py) against the same static 0.1.1 server. Each request opened a new connection. The timer includes client scheduling and PDF download. Afterwards the driver checked HTTP status, page count and distinct PDF hashes. [Per-request timings](independent.jsonl)

| Clients | Distinct PDFs | Elapsed | PDFs/s | p95 |
|---:|---:|---:|---:|---:|
| 1 | 500 | 1.016 s | 492.11 | 2.31 ms |
| 8 | 500 | 0.814 s | 614.28 | 14.37 ms |

## PressJet 0.1.1 and Forme 0.34.1

Warm p50 milliseconds from the [fixture suite](../../competitors/forme/README.md). Each pair shows PressJet / Forme. The native CLI includes process startup and output writes. Node and Chrome used five rounds, native three, each with seven measured samples after the initial render. The native CLI lacks the same PDF/UA-2 mode. Both Node and both Chrome UA-2 reports passed veraPDF. Compare only like inputs and runtimes.

| Fixture | [CLI](native.jsonl) | [Node](node.jsonl) | [Chrome](browser.jsonl) |
|---|---:|---:|---:|
| contract | 8.61 / 14.37 | 3.86 / 13.86 | 14.90 / 21.30 |
| invoice-1 | 5.86 / 8.02 | 3.25 / 5.91 | 4.10 / 6.80 |
| invoice-100 | 13.41 / 32.38 | 9.02 / 40.51 | 17.70 / 46.40 |
| invoice-500 | 48.42 / 134.90 | 40.77 / 186.10 | 42.90 / 185.80 |
| public-anvil | 10.18 / 11.14 | 4.78 / 5.61 | 13.90 / 9.30 |
| public-sparksuite | 13.93 / 11.78 | 9.83 / 10.81 | 20.40 / 14.60 |
| report-svg | 6.72 / 8.56 | 2.16 / 4.93 | 8.70 / 13.70 |
| report-ua2 | — | 3.87 / 5.15 | 8.20 / 12.10 |

In the [mixed Node trial](mixed-node.jsonl) at 12 requests/s each engine completed all 90 requests. PressJet p95 was 39.33 ms and Forme p95 was 185.93 ms. One in five requests used the 500-line invoice.

## Other measurements

- [AcroForms](forms.jsonl) and [mixed fields](forms-mixed.jsonl) each used 21 fresh processes per case, pinned to CPU 2.
- [PAdES](pades.txt) used 30 iterations with in-memory test services.
- [Engine timings](speed.jsonl) used 15 iterations on CPU 2. Process peak memory can carry over between cases. The separate [instruction and peak anonymous memory run](perf.json) used isolated containers with PERFMON, 15 timed iterations and a zero-run setup measurement per case. All 11 cases passed the 1.03 ratio gate against c05ade5.
- [Photo and text memory](photos.jsonl) and [anonymous memory](private.jsonl) used separate runs. See [method](../../image-memory/README.md).
- [Leases](leases/resources-summary.csv) used seven timed renders per document and path.
- [Scale with disk](scale-disk.json) and [scale with in-memory objects](scale-memory.json) used the glibc release. See [method](../../scale/README.md).

## Concurrent requests and verification

- [Signing](signing.jsonl) ran three 60-second trials with two workers. The median rates were 4,484.51 views and 755.45 generated documents per second.
- [Redaction](redaction.json) measured nine runs on ten pages. Rectangle redaction took 143.12 ms on 0.1.0 and 147.19 ms on 0.1.1. Applying a 0.1.1 plan took 147.76 ms.
- [Mixed workers](../../../web/assets/pressjet-mixed-rerun.jsonl) compared one worker with two under the same CPU quota. The two-worker 115 ms queue missed the invoice p95 limit in one round and raised lease p95. [All wait settings](../../../web/assets/pressjet-tail.jsonl) · [Local API](../../../web/assets/pressjet-tail-local.jsonl).
- [Lease fidelity](lease-check.md) compares to the archived Chromium PDFs. The two release versions embed different producer names. For the mixed-load inputs the extracted text and 72 dpi grayscale rasters matched across versions ([hashes](mixed-output.txt)). Queue comparisons require identical PDF bytes and therefore used 0.1.1 on both sides.
