# Performance and benchmarks

PressJet 0.2.1 rendered a 500-item invoice in **23.72 ms from JSON** and **37.79 ms
from HTML** over HTTP. Gotenberg took 333.37 ms on the same invoice data. These
medians describe a warm, single-client workload. The [session data](../bench/results/adaptive-0.2.1/README.md)
also covers bursts, mixed workloads, large documents and sustained load.

Each study pins a workload, build, runtime and run configuration. The tables describe those
samples; measure your own documents and hardware before sizing a production deployment.

## Warm HTTP renders

The December 20, 2026 invoice run pinned each container to logical CPU 2 of an Intel Core
i7-1265U Linux host with a 1 GiB limit. It used one warm-up and 21 sequential timed requests
per input and engine at each size, with caching disabled. Poppler checked line items, amounts,
totals and page footers for all 504 measured PDFs. PressJet used the 0.2.1 Linux x86_64 glibc binary in adaptive mode with SHA-256
`b089dfa35180b2b7eab0d39b76d6723d101a71976ff9e6ab2c88cfab586d6112`.

| 500-item invoice | Median HTTP | p95 HTTP | Median CPU | Median sampled peak RAM |
| --- | ---: | ---: | ---: | ---: |
| PressJet JSON | 23.72 ms | 34.21 ms | 22.63 ms | 15.68 MiB |
| PressJet HTML | 37.79 ms | 64.50 ms | 36.77 ms | 15.68 MiB |
| jsPDF 4.2.1 | 113.77 ms | 162.02 ms | 110.80 ms | 80.71 MiB |
| Gotenberg 9.10.3 | 333.37 ms | 504.44 ms | 330.18 ms | 482.74 MiB |
| Browserless Chromium 2.64.4 | 551.72 ms | 887.93 ms | 549.91 ms | 977.59 MiB |
| Dompdf 3.1.6 | 696.06 ms | 1,128.67 ms | 694.29 ms | 92.69 MiB |
| react-pdf 4.9.2 | 1,610.68 ms | 2,187.38 ms | 1,585.15 ms | 183.24 MiB |
| WeasyPrint 70.0 | 1,848.19 ms | 2,631.38 ms | 1,765.98 ms | 85.22 MiB |

HTTP time ends after reading all PDF bytes. CPU is the cgroup v2 usage delta, including
subprocesses. RAM is the maximum `memory.current` observed per request, sampled every 5 ms
and summarized across requests. It includes service and charged file cache. The services
render equivalent invoice content through different authoring inputs and adapters. They can
produce different geometry, file sizes and structure. Dompdf produced 18 pages for 500 items and the other paths produced 17. [Method and reproduction](../bench/competitors/README.md) ·
[Summary CSV](../bench/results/adaptive-0.2.1/competitors-summary.csv) ·
[Per-request CSV](../bench/results/adaptive-0.2.1/competitors.csv)

In a [separate paired trial](../bench/results/adaptive-0.2.1/README.md#paired-releases)
against the previous glibc release, median JSON latency for 500 items rose from
23.87 to 25.18 ms (+5.5%). HTML fell from 37.43 to 35.44 ms (−5.3%). Median
sampled peak memory fell from about 19 MiB to 16 MiB for both paths. Adaptive
reuse applies only to direct native requests under 8,192 bytes, so these large
invoices measure the complete releases. The server clears retained entries when
the cache scope changes or the next request is ineligible.

## Startup, scale and concurrency

| Study | Observed result and scope |
| --- | --- |
| Startup and idle | Seven launches reached the first HTTP 200 from /health in 4.35–6.58 ms (median 5.52 ms). A separate idle container used 3.58 MiB. [Samples](../bench/results/adaptive-0.2.1/startup.json) |
| Page scaling | PressJet rendered 1, 50, 200 and 500 pages in median 2.5, 167.4, 372 and 834 ms. Gotenberg took 4,855 ms at 500 pages. [Raw data](../bench/results/adaptive-0.2.1/pages.jsonl) |
| One-page throughput | With one and eight clients, PressJet served 1,682 and 2,077 PDFs/s, and Gotenberg 2.88 and 2.11. Each 20-second run used persistent connections and unique titles. [Samples](../bench/results/adaptive-0.2.1/throughput.jsonl) |
| 500 independent PDFs | PressJet generated 500 distinct one-page invoices in 0.466 s with one client and 0.220 s with eight. Each request opened a new connection. [Samples](../bench/results/adaptive-0.2.1/independent.jsonl) |
| Invoice batch | Twenty pages took median 18.0 ms and 200 pages took 216.6 ms over seven samples on one pinned logical CPU, with one invoice per page and an embedded logo. Gotenberg 9.10.3 took 345.1 and 1,338.6 ms for equivalent HTML. [Versions, validation and reproduction](../bench/invoice-batch/README.md) |
| Mixed workers | Eight clients sent invoices and 47-page leases on one CPU. One FIFO worker delivered 121.3 PDFs/s and two workers with a 115 ms reservation delivered 106.9. Invoice p95 was below 150 ms in 10/12 and 11/12 rounds, respectively. Median lease p95 rose from 121.13 to 126.74 ms. [Paired measurements](../web/assets/pressjet-mixed-rerun.jsonl) |
| Signing load | Three 60-second runs with two workers, eight view clients and four generation clients gave median rates of 3,357.97 views/s and 592.66 PDFs/s. Median run p95 was 4.90 ms for views and 10.86 ms for generation. [Data](../bench/results/adaptive-0.2.1/signing.jsonl) |
| Forme | PressJet 0.2.1 and Forme HTML 0.34.1 rendered the 500-line invoice in 47.76 and 179.15 ms warm p50 on Node/WASM. [CLI, Node, Chrome and mixed loads](../bench/results/adaptive-0.2.1/README.md#forme) |
| In-process PAdES | On the documented Rust 1.100 release build, the 30-run median for RSA-2048 PKCS#1 B-B on a 10-page fixture was 1.66 ms. P-256 B-B was 0.30 ms. Offline P-256 LTA validation was 9.65 ms. The fixture TSA and revocation sources run in memory. [Full setup and reproduction](../plans/digital-signatures/benchmarks.md) |

In Edge 159.0.4402.72 the one-line invoice first-PDF medians were 194.1 ms for
PressJet WASM and 154.1 ms for Forme 0.34.1. The driver used nine fresh browser
contexts per engine with caching disabled over loopback and checked the first output from each
context. This timer includes loading, compilation and rendering. Browser process launch is
outside it. The raw browser samples identify the browser version but do not record a PressJet
binary digest. [Driver and reproduction](../bench/competitors/README.md#paired-forme-html-benchmark) ·
[Edge raw samples](../web/assets/forme-edge.jsonl) The [form benchmark](../bench/acroforms.py), [redaction benchmark](../bench/redaction),
[signing load experiments](../bench/signing) and [agent results](agents/README.md#what-is-measured)
are separate workload families.

## Adaptive and legacy modes

These one-page trials used one worker, persistent connections and unique titles for 20 seconds per configuration. The two glibc modes ran the same executable.

| Mode | One client (PDFs/s) | Eight clients (PDFs/s) |
| --- | ---: | ---: |
| [glibc adaptive](../bench/results/adaptive-0.2.1/throughput.jsonl) | 1,682.40 | 2,077.32 |
| [glibc legacy](../bench/results/adaptive-0.2.1/throughput-final.jsonl) | 391.24 | 572.95 |
| [musl legacy](../bench/results/adaptive-0.2.1/throughput-base.jsonl) | 356.52 | 432.92 |

Across the [eleven worker cases](../bench/results/adaptive-0.2.1/workers.json), the largest adaptive peak memory increase was 0.52% over glibc legacy. Against musl legacy, eight cases exceeded 10%, with a maximum of 26.92%. The separate [gallery service test](../bench/results/adaptive-0.2.1/gallery-check.json) averaged 1,068.71 PDFs/s with adaptive reuse. Total and anonymous memory peaks rose 12.08% and 13.38% over musl legacy.

The [12-hour comparison](../bench/results/adaptive-0.2.1/README.md#sustained-load) stopped during the first musl control. Sustained adaptive throughput of 900 PDFs/s in every five-second interval remains unverified.

## Memory with many photos

A 500-page document with one 640×480 JPEG per page used 9.9 MiB of peak anonymous
memory. Total memory in that trial peaked at 151.6 MiB, including 135 MiB of file
cache. A separate CPU run measured 565.8 ms of CPU time for the 78.33 MiB request
and 58.79 MiB PDF. Peak anonymous memory at 50, 100 and 200 pages was 4.0, 4.5
and 5.9 MiB. The request and the answer are kept in files while they are handled (see
`PRESSJET_SPOOL_BYTES` in [server configuration](guides/server-configuration.md)), so the
container's page cache holds them, and the kernel reclaims it under pressure. JPEGs are written
into the PDF unchanged; PNGs are still decoded, so a document of large PNGs takes memory in
proportion to their pixels. [Method, scripts and raw data](../bench/image-memory/README.md)

## Scaling across workers

On December 20, PressJet 0.2.1 (Linux x86-64 glibc) ran on an i7-1265U with 12 logical CPUs.
Two API processes shared PostgreSQL 17 and MinIO with the workers. Each worker had one CPU.
Eight client threads submitted a batch of 10,000 one-page invoices and 2,000 individual HTML jobs
per configuration. Each trial started with an empty database. The latency columns cover individual jobs.

| MinIO storage | Workers | PDFs/s | Speed-up | p50 / p95 (s) | Lost | Duplicated | Peak DB connections |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| disk | 1 | 57.35 | 1.00 | 0.163 / 1.003 | 0 | 0 | 14 |
| disk | 2 | 115.91 | 2.02 | 0.060 / 0.934 | 0 | 0 | 16 |
| disk | 4 | 212.87 | 3.71 | 0.060 / 0.219 | 0 | 0 | 22 |
| disk | 4, one killed | 153.83 | 2.68 | 0.060 / 0.325 | 0 | 0 | 21 |
| memory | 1 | 72.60 | 1.00 | 0.111 / 0.995 | 0 | 0 | 15 |
| memory | 2 | 161.87 | 2.23 | 0.057 / 0.878 | 0 | 0 | 16 |
| memory | 4 | 266.51 | 3.67 | 0.060 / 0.166 | 0 | 0 | 22 |
| memory | 4, one killed | 249.66 | 3.44 | 0.060 / 0.167 | 0 | 0 | 22 |

All 96,000 records matched their stored artifacts. The failure trials killed a busy
worker after 31.2% of the disk run and 31.3% of the memory run. The surviving
workers completed both queues. Four workers exceeded the 3.2× scaling target
with both disk (3.71×) and in-memory objects (3.67×).

This run measured each configuration once. Host load, storage and build differences prevent
attributing the change to the release alone. In-memory storage is a diagnostic configuration.

[Reproduction](../bench/scale/README.md) · [Disk](../bench/results/adaptive-0.2.1/scale-disk.json) ·
[Memory](../bench/results/adaptive-0.2.1/scale-memory.json) ·
[December 6 disk](../bench/results/scale-2026-12-06.json) · [December 6 memory](../bench/results/scale-2026-12-06-memory-store.json)

## Reproduce and interpret a change

Run the [comparison harness](../bench/competitors/README.md#reproduce) from the repository root
on Linux with Docker, cgroup v2, Python and Poppler. Choose a real CPU with `BENCH_CPU`, build
the native binary and use the pinned adapter versions. Preserve the raw data and binary hashes.
The [December 20 instruction measurements](../bench/results/adaptive-0.2.1/perf.json) passed all 11 cases against c05ade5.
For CPU regressions, use the [instruction and peak anonymous memory gate](../bench/perf/README.md)
with its pinned processor, corpus and thresholds. That gate uses instructions and anonymous
memory to reduce wall-time noise and records wall and CPU times separately.

The [document workspace baseline](../bench/document-workspace/README.md) covers an overflowing
invoice, an agreement with annexes and a fillable intake form in the website runtime.

The [architecture](architecture.md) describes windowed pagination, reuse of resolved fonts and
decoded images, bounded per-key caching, worker isolation and deadlines. The server also warms workers
and recycles processes above the configured RSS threshold. Result caching and in-flight request
sharing can change observed latency. Disable them or classify cache and shared responses when
measuring rendering itself. [Worker configuration](guides/server-configuration.md) ·
[Allocator experiments](../bench/perf/ALLOCATOR.md)

### Compact Linux build for HTML services

On x86-64 Linux with glibc 2.36 or newer, run the following from the
repository root with the pinned Rust toolchain, its default LLD linker,
Python 3.12+ and Valgrind installed.

```sh
python3 scripts/compact-linux.py
python3 bench/fidelity/browser_gate.py target/pressjet-compact --compare-modes
python3 bench/fidelity/memory_gate.py target/pressjet-compact
```

The script links twice from the same release objects. Callgrind records
which functions run in the HTTP process and in a worker when printing a
local invoice. LLD places those functions together, so starting a worker
and printing HTML touches fewer executable pages. The final link also
packs relative relocations. The shipped binary has no profiler dependency.
The regular release remains available for older Linux installations.
The compact build needs loopback access during training and extra temporary
disk space for the linker inputs. Its code layout can vary across builds.

A local comparison alternated two development builds with two workers,
two logical CPUs and the PDF response cache disabled. Each trial warmed
the remote resource cache and printed 84 unique requests, using 20
simulated bodies plus a long report with the same remote styles and fonts.
The table shows the **largest** sampled RSS and the **median** throughput
over three CPU placements (0+1, 0+2, 4+5). CPU frequency and background
load varied. The previous build already included the print compatibility
changes. These figures do not compare against a published release.

| Clients | Trials | Prior peak MiB | Compact peak MiB | Compact idle 30s MiB | Prior PDF/s | Compact PDF/s |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 5 | 93.41 | 60.23 | 17.23 | 47.03 | 58.47 |
| 2 | 3 | 130.36 | 75.11 | 17.52 | 36.20 | 65.40 |
| 8 | 9 | 137.84 | 76.47 | 17.76 | 37.96 | 63.74 |
| 16 | 3 | 135.62 | 76.58 | 17.76 | 50.50 | 49.96 |

The sequential median fell from 13.91 to 11.98 ms. Eight-client
throughput ranged from 30.07 to 101.49 PDF/s and missed the 70 PDF/s
target at the median. The separate local invoice and table gate recorded
42.35 MiB peak, 8.00 MiB at idle and 144.56 PDF/s with eight clients.

The compact
binary measured 39.94 MiB on disk. A regular release built from the same
sources measured 41.05 MiB and peaked at 89.32 MiB in a separate run.
These are measurements of this mix. The server does not enforce a hard
80 MiB process limit. Concurrent large documents, different CPU placement
and other workloads can change both memory and throughput.

The RSS measurement sums the server and both worker processes, including
shared file pages in each. For private workloads, use the
[request replay option](../bench/fidelity/README.md#linux-memory-gate).
Check CPU topology when selecting the two CPUs. Two hardware threads of
one core can give substantially different rates from two physical cores.
