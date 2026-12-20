# Performance and benchmarks

PressJet renders a 500-item invoice over HTTP in a median 25.90 ms from JSON and 49.31 ms from
HTML, with about 17 MiB of memory, about 12 times faster than Gotenberg and 21 to 63 times faster
than Browserless, WeasyPrint and react-pdf in the same run. It reached the first health response in a median 5.13 ms and serves
516 one-page PDFs per second on one client with the static build. Every study below publishes its workload,
versions, settings and raw data so you can reproduce it.

Each study pins a workload, build, runtime and run configuration. The tables describe those
samples; measure your own documents and hardware before sizing a production deployment.

## Warm HTTP renders

The December 19, 2026 invoice run pinned each container to logical CPU 2 of an Intel Core
i7-1265U Linux host with a 1 GiB limit. It used one warm-up and 21 sequential timed requests
per input and engine at each size, with caching disabled. Poppler checked line items, amounts,
totals and page footers for all 504 measured PDFs. PressJet used the static 0.1.1 Linux x86_64 musl binary with SHA-256
`180d02e7062869d3829582a53e7fffc5340089c8abd63dc01817290fedd630ac`.

| 500-item invoice | Median HTTP | p95 HTTP | Median CPU | Median sampled peak RAM |
| --- | ---: | ---: | ---: | ---: |
| PressJet JSON | 25.90 ms | 26.24 ms | 25.21 ms | 17.26 MiB |
| PressJet HTML | 49.31 ms | 50.69 ms | 48.68 ms | 17.12 MiB |
| jsPDF 4.2.1 | 98.02 ms | 117.59 ms | 97.34 ms | 61.38 MiB |
| Gotenberg 9.10.3 | 306.34 ms | 313.53 ms | 305.96 ms | 271.40 MiB |
| Browserless Chromium 2.64.4 | 535.64 ms | 542.46 ms | 532.91 ms | 469.50 MiB |
| Dompdf 3.1.6 | 632.47 ms | 650.17 ms | 630.08 ms | 82.41 MiB |
| react-pdf 4.9.2 | 1,416.94 ms | 1,532.92 ms | 1,413.87 ms | 140.93 MiB |
| WeasyPrint 70.0 | 1,627.75 ms | 1,700.45 ms | 1,588.98 ms | 85.89 MiB |

HTTP time ends after reading all PDF bytes. CPU is the cgroup v2 usage delta, including
subprocesses. RAM is the maximum `memory.current` observed per request, sampled every 5 ms
and summarized across requests. It includes service and charged file cache. The services
render equivalent invoice content through different authoring inputs and adapters. They can
produce different geometry, file sizes and structure. [Method and reproduction](../bench/competitors/README.md) ·
[Summary CSV](../bench/results/competitors-2026-12-19-summary.csv) ·
[Per-request CSV](../bench/results/competitors-2026-12-19.csv)

## Startup, scale and concurrency

| Study | Observed result and scope |
| --- | --- |
| Startup and idle, Dec 19 | Static 0.1.1 reached the first HTTP 200 from /health in 4.61–6.07 ms (median 5.13 ms, seven launches, 1 ms polling). The one-worker container used 4.00 MiB after ten seconds before any request. [Samples](../bench/results/performance-2026-12-19/startup.json) |
| Page scaling, Dec 19 | Static 0.1.1 rendered 1, 50, 200 and 500 pages in median 2.4, 100.9, 375.4 and 937.1 ms. [Raw data](../bench/results/performance-2026-12-19/pages.jsonl) |
| One-page throughput, Dec 19 | With one and eight clients, static 0.1.1 served 516 and 620 PDFs/s, glibc 649 and 926, and Gotenberg 3.57 and 2.85. Each trial lasted 20 seconds. [Builds, p95 and raw results](../bench/results/performance-2026-12-19/README.md) |
| 500 independent PDFs | Static 0.1.1 generated 500 distinct one-page invoices in 1.016 s with one client and 0.814 s with eight, opening a connection per PDF. [Driver](../bench/independent.py) · [Timings](../bench/results/performance-2026-12-19/independent.jsonl) |
| Invoice batch | Twenty pages took median 17.7 ms and 200 pages took 192.8 ms over seven samples on one pinned logical CPU, with one invoice per page and an embedded logo. Gotenberg 9.10.3 took 333.3 and 1,198.8 ms for equivalent HTML. [Versions, validation and reproduction](../bench/invoice-batch/README.md) |
| Mixed workers, Dec 19 | Eight clients sent short invoices and 47-page leases on one CPU. With 0.1.1, one FIFO worker delivered 98.1 PDFs/s and two workers with a 115 ms reservation delivered 99.7. Invoice p95 was below 150 ms in 12/12 and 11/12 rounds respectively. The worst two-worker round reached 154.62 ms. Median lease p95 also rose from 134.77 to 139.74 ms. [Paired measurements](../web/assets/pressjet-mixed-rerun.jsonl) |
| Signing load | Three 60-second runs with two workers, eight view clients and four generation clients gave median rates of 4,484.51 views/s and 755.45 PDFs/s. Median run p95 was 3.35 ms for views and 7.13 ms for generation. [Data](../bench/results/performance-2026-12-19/signing.jsonl) |
| Forme, Dec 19 | PressJet 0.1.1 and Forme HTML 0.34.1 rendered the 500-line invoice in 40.77 and 186.10 ms warm p50 on Node/WASM. [CLI, Node, Chrome and mixed load](../bench/results/performance-2026-12-19/README.md) |
| In-process PAdES | On the documented Rust 1.100 release build, the 30-run median for RSA-2048 PKCS#1 B-B on a 10-page fixture was 1.91 ms. P-256 B-B was 0.35 ms. Offline P-256 LTA validation was 9.50 ms. The fixture TSA and revocation sources run in memory. [Full setup and reproduction](../plans/digital-signatures/benchmarks.md) |

In Edge 159.0.4402.72 the one-line invoice first-PDF medians were 146.5 ms for
PressJet WASM 0.1.1 and 100.1 ms for Forme 0.34.1. The driver used nine fresh browser
contexts per engine with caching disabled over loopback and checked the first output from each
context. This timer includes loading, compilation and rendering. Browser process launch is
outside it. The raw browser samples identify the browser version but do not record a PressJet
binary digest. [Driver and reproduction](../bench/competitors/README.md#paired-forme-html-benchmark) ·
[Edge raw samples](../web/assets/forme-edge.jsonl) The [form benchmark](../bench/acroforms.py), [redaction benchmark](../bench/redaction),
[signing load experiments](../bench/signing) and [agent results](agents/README.md#what-is-measured)
are separate workload families.

## Memory with many photos

A document's private memory stays near its size without photos. With one 640×480 JPEG on each of
500 pages (a 78 MiB request, a 59 MiB PDF), a render took 10.7 MiB of private memory and 489 ms of
CPU on one core, against about 500 MiB and 1.56 s in Beta 12. At 50, 100 and 200 pages it took
4.8, 5.8 and 7.6 MiB. The request and the answer are kept in files while they are handled (see
`PRESSJET_SPOOL_BYTES` in [server configuration](guides/server-configuration.md)), so the
container's page cache holds them, and the kernel reclaims it under pressure. JPEGs are written
into the PDF unchanged; PNGs are still decoded, so a document of large PNGs takes memory in
proportion to their pixels. [Method, scripts and raw data](../bench/image-memory/README.md)

## Scaling across workers

On December 19, PressJet 0.1.1 (Linux x86-64 glibc) ran on an i7-1265U with 12 logical CPUs.
Two API processes shared PostgreSQL 17 and MinIO with the workers. Each worker had one CPU.
Eight client threads submitted a batch of 10,000 one-page invoices and 2,000 individual HTML jobs
per configuration. Each trial started with an empty database. The latency columns cover individual jobs.

| MinIO storage | Workers | PDFs/s | Speed-up | p50 / p95 (s) | Lost | Duplicated | Peak DB connections |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| disk | 1 | 71.74 | 1.00 | 0.108 / 0.984 | 0 | 0 | 12 |
| disk | 2 | 129.08 | 1.80 | 0.058 / 0.989 | 0 | 0 | 16 |
| disk | 4 | 233.22 | 3.25 | 0.058 / 0.160 | 0 | 0 | 23 |
| disk | 4, one killed | 178.28 | 2.49 | 0.059 / 0.212 | 0 | 0 | 22 |
| memory | 1 | 87.24 | 1.00 | 0.108 / 0.987 | 0 | 0 | 16 |
| memory | 2 | 143.02 | 1.64 | 0.060 / 0.893 | 0 | 0 | 16 |
| memory | 4 | 243.88 | 2.80 | 0.059 / 0.890 | 0 | 0 | 23 |
| memory | 4, one killed | 227.86 | 2.61 | 0.059 / 0.229 | 0 | 0 | 23 |

All 96,000 records matched their stored artifacts. The failure trials killed a busy worker after
30.3% of the disk run and 32.9% of the memory run. The surviving workers completed both queues.

Four workers reached the 3.2× target on disk (3.25×) and fell short with in-memory objects (2.80×).
Memory had a higher single-worker baseline. The December 6 disk trials reached 1.69× and 2.14×.
This run measured each configuration once. Host load, storage and build differences prevent
attributing the change to the release alone. In-memory storage is a diagnostic configuration.

[Reproduction](../bench/scale/README.md) · [Disk](../bench/results/performance-2026-12-19/scale-disk.json) ·
[Memory](../bench/results/performance-2026-12-19/scale-memory.json) ·
[December 6 disk](../bench/results/scale-2026-12-06.json) · [December 6 memory](../bench/results/scale-2026-12-06-memory-store.json)

## Reproduce and interpret a change

Run the [comparison harness](../bench/competitors/README.md#reproduce) from the repository root
on Linux with Docker, cgroup v2, Python and Poppler. Choose a real CPU with `BENCH_CPU`, build
the native binary and use the pinned adapter versions. Preserve the raw data and binary hashes.
The [December 19 instruction measurements](../bench/results/performance-2026-12-19/perf.json) passed all 11 cases against c05ade5.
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
