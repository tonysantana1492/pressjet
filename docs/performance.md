# Performance and benchmarks

The numbers below come from recorded repository runs. Each study pins a workload, build,
runtime and run configuration. The tables describe those samples and do not define production
capacity, minimum memory requirements or latency guarantees.

## Warm HTTP renders

The November 30, 2026 invoice run pinned each container to logical CPU 2 of an Intel Core
i7-1265U Linux host with a 1 GiB limit. It used one warm-up and 21 sequential timed requests
per input and engine at each size, with caching disabled. Poppler checked line items, amounts,
totals and page footers for all 504 measured PDFs. Pressjet used the static binary with SHA-256
`c375141db2bb89c2e569e30b47f723f2c13d2245e9e6df4e436c9353b7f73257`.

| 500-item invoice | Median HTTP | p95 HTTP | Median CPU | Median sampled peak RAM |
| --- | ---: | ---: | ---: | ---: |
| Pressjet JSON | 52.73 ms | 92.91 ms | 51.97 ms | 25.65 MiB |
| Pressjet HTML | 108.21 ms | 192.86 ms | 107.26 ms | 25.65 MiB |
| jsPDF 4.2.1 | 133.56 ms | 206.17 ms | 130.26 ms | 47.01 MiB |
| Gotenberg 9.10.3 | 536.87 ms | 666.30 ms | 534.96 ms | 573.20 MiB |
| Browserless Chromium 2.64.4 | 804.84 ms | 1,225.72 ms | 800.47 ms | 817.73 MiB |
| Dompdf 3.1.6 | 902.41 ms | 1,647.87 ms | 897.26 ms | 94.64 MiB |
| WeasyPrint 70.0 | 2,419.25 ms | 4,225.06 ms | 2,405.10 ms | 117.82 MiB |
| react-pdf 4.9.2 | 2,524.93 ms | 3,872.35 ms | 2,469.60 ms | 173.69 MiB |

HTTP time ends after reading all PDF bytes. CPU is the cgroup v2 usage delta, including
subprocesses. RAM is the maximum `memory.current` observed per request, sampled every 5 ms
and summarized across requests. It includes service and charged file cache. The services
render equivalent invoice content through different authoring inputs and adapters. They can
produce different geometry, file sizes and structure. [Method and reproduction](../bench/competitors/README.md) ·
[Summary CSV](../bench/results/competitors-2026-11-30-summary.csv) ·
[Per-request CSV](../bench/results/competitors-2026-11-30.csv)

## Startup, scale and concurrency

| Study | Observed result and scope |
| --- | --- |
| Startup and idle, Nov 29 | Seven measured starts took 6.2–6.8 ms from launching `pressjet serve` to the first local health response, polled every millisecond. The one-worker comparison container reported 2.8 MiB idle after 10 seconds. This was a historical static development build on the i7-1265U host and precedes the current worker warm-up behavior. [Raw measurements and method](../bench/results/startup-idle-2026-11-29.json) |
| Page scaling, Nov 29 | One, 50, 200 and 500 pages rendered in median 1.7, 86.6, 416.9 and 1,360.0 ms, respectively, on the tested native JSON invoice with five distinct requests per size. CPU per page rose from 1.3 to 2.6 ms. One worker used a 100,000 node cap. The 500-page case needed a 900 MiB worker heap, above the historical 512 MiB setting, and page caps must also accommodate the request. [Raw scaling data](../bench/results/page-scaling-2026-11-29.jsonl) · [Driver](../bench/bench.py) |
| One-page throughput, Nov 29 | In separate 20-second local trials, Pressjet served 592.8 PDFs/s with one client (p95 2.2 ms) and 791.0 with eight (p95 13.7 ms). Gotenberg 9.10.3 served 3.52 and 2.59 PDFs/s, respectively. [Recorded results and settings](../bench/results/page-scaling-2026-11-29.jsonl) · [Self-hosting context](self-hosting.md#sizing-and-scaling) |
| Invoice batch | Twenty pages took median 36.6 ms and 200 pages took 276.1 ms over seven samples on one pinned logical CPU, with one invoice per page and an embedded logo. Gotenberg 9.10.3 took 425.2 and 1,453.5 ms for equivalent HTML. [Versions, validation and reproduction](../bench/invoice-batch/README.md) |
| Mixed workers, Nov 30 | One pinned CPU, eight closed-loop clients, short invoices mixed with 47-page leases. A paired rerun compared an earlier build with one FIFO worker and a later build with two workers and a 115 ms wait for small jobs. Measured 64.7 and 80.5 PDFs/s. All twelve later rounds kept invoice p95 under 150 ms. Code changes and queue settings both contribute. [Raw results](../web/assets/pressjet-mixed-rerun.jsonl) · [Driver and checks](../bench/competitors/README.md) |
| Forme lanes, Nov 30 | Published Beta 6 and Forme HTML 0.34.1 on native CLI, Node/WASM and Chrome. The 500-item Node/WASM warm p50 was 70.58 versus 309.69 ms. Other fixtures favor Forme or have intervals covering parity. CLI includes process startup and output writes. An SVG fixture was excluded after the published version missed its logo. [Per-fixture numbers and caveats](../bench/results/forme-2026-11-30/README.md) · [Reproduction](../bench/competitors/forme/README.md) |
| In-process PAdES | On the documented Rust 1.100 release build, the 30-run median for RSA-2048 PKCS#1 B-B on a 10-page fixture was 5.32 ms. P-256 B-B was 0.87 ms. Offline P-256 LTA validation was 19.26 ms. The fixture TSA and revocation sources run in memory. [Full setup and reproduction](../plans/digital-signatures/benchmarks.md) |

In Edge 158.0.4370.45 the one-line invoice first-PDF medians were 151.1 ms for the
staged Pressjet WASM SDK and 147.6 ms for Forme 0.34.1. The driver used nine fresh browser
contexts per engine with caching disabled over loopback and checked the first output from each
context. This timer includes loading, compilation and rendering. Browser process launch is
outside it. The raw browser samples identify the browser version but do not record a Pressjet
binary digest. [Driver and reproduction](../bench/competitors/README.md#paired-forme-html-benchmark) ·
[Edge raw samples](../web/assets/forme-edge.jsonl) The [form benchmark](../bench/acroforms.py), [redaction benchmark](../bench/redaction),
[signing load experiments](../bench/signing) and [agent results](agents/README.md#what-is-measured)
are separate workload families.

## Scaling across workers

The December 6, 2026 run moved one workload across 1, 2 and 4 one-CPU `worker` processes, with two
`api` processes, PostgreSQL 17.12 and MinIO 2025.7.23 (artifacts in the bucket). From eight client
threads it submitted one batch of 10,000 one-page records of the gallery `invoice` template and 2,000
single HTML jobs, and every run started on a fresh database. The host was an Intel Core i7-1265U
(12 logical CPUs, 30.5 GiB, Linux 7.0.0, Docker 29.1.3) that also ran the clients, the two api
processes, PostgreSQL and MinIO, and some unrelated containers of another project, so the load
average before each run (2.4 to 5.3, partly the previous run's tail) is in the result file. The server
binary was built from commit `2c074a4` (release profile, glibc). The row `4, one killed` stopped one
worker with `SIGKILL` when four were busy and about half the documents were done; the other three
finished its work once its claim ran out.

| Workers | PDFs/s | Speed-up | p50 / p95 of a single job | Lost | Duplicated | Peak PostgreSQL connections |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| 1 | 37.95 | 1.00 | 0.22 s / 1.03 s | 0 | 0 | 14 |
| 2 | 57.67 | 1.52 | 0.16 s / 0.94 s | 0 | 0 | 18 |
| 4 | 77.58 | 2.04 | 0.12 s / 0.95 s | 0 | 0 | 23 |
| 4, one killed | 74.57 | 1.96 | 0.12 s / 0.48 s | 0 | 0 | 23 |

Zero documents were lost or duplicated in all four runs: after each, every job and batch record had
one distinct artifact, and the objects in MinIO (12,000) matched the keys in the database one for
one. In the killed run one job was run a second time (its attempt count is 2) and wrote the same key.
The 12,000 PDFs per run are 10,000 batch records and 2,000 single jobs; the 10,000 records took 316,
208, 155 and 161 seconds.

**The target of 3.2 times at four workers was not met: the speed-up was 2.04 (51 % efficiency).** The
claim query is not the cause: it took 0.36 to 0.44 ms per claim and 4.3 to 5.3 s in all at every
size (`pg_stat_statements`, recorded in the result file). Two things limit it on this host:

* *Upload to the artifact store.* A sequential 14.5 KB `PUT` to this MinIO took about 15 ms (one
  single-disk volume, every object synced), more than half of the 26 ms one worker needs per
  document, and 1, 2 and 4 concurrent uploaders reached only 61, 74 and 93 `PUT`s per second. With
  MinIO's objects in memory (the diagnostic run below) one worker did 52.6 PDFs/s instead of 38.0.
* *Settling a batch record.* Every finished record runs one transaction that locks the batch's row
  and counts the batch's 10,000 job rows, 4.8 to 5.2 ms each time, so 10,000 records spend about 50
  seconds in a section that only one worker can be in at a time, whatever the number of workers. That
  is a sixth to a fifth of one worker's time and, by Amdahl's law, caps four workers near 2.5 to 2.7
  times before any other cost. With four workers, only 2.7 of 4 had a job running on average while 10,000 were
  queued.

The same run with MinIO's objects on a memory volume (`--objects-tmpfs`, a diagnostic and not a
deployment) took the disk out of the upload:

| Workers | PDFs/s | Speed-up | p50 / p95 of a single job | Lost | Duplicated | Peak PostgreSQL connections |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| 1 | 52.62 | 1.00 | 0.16 s / 0.99 s | 0 | 0 | 13 |
| 2 | 94.13 | 1.79 | 0.07 s / 1.00 s | 0 | 0 | 17 |
| 4 | 121.14 | 2.30 | 0.06 s / 1.00 s | 0 | 0 | 25 |
| 4, one killed | 117.01 | 2.22 | 0.07 s / 0.38 s | 0 | 0 | 21 |

That is 2.30 times at four workers, still short of 3.2, close to what 50 seconds of serialized
settling predicts (50 s plus a quarter of the remaining 178 s is 95 s; 99 s was measured). Eight
Python client threads, two api processes, PostgreSQL (up to 1.4 cores) and MinIO shared the 12
logical CPUs with the workers, but the host was about 25 % busy on average, so it was not
CPU-bound. The result is for this host and this storage: a production object store with
parallel durable writes, or a settle step that does not count the whole batch for each record, would
change it. [Method, containers and raw per-second series](../bench/scale/README.md) ·
[Raw results](../bench/results/scale-2026-12-06.json) ·
[In-memory objects](../bench/results/scale-2026-12-06-memory-store.json)

## Reproduce and interpret a change

Run the [comparison harness](../bench/competitors/README.md#reproduce) from the repository root
on Linux with Docker, cgroup v2, Python and Poppler. Choose a real CPU with `BENCH_CPU`, build
the native binary and use the pinned adapter versions. Preserve the raw data and binary hashes.
For CPU regressions, use the [instruction and peak anonymous memory gate](../bench/perf/README.md)
with its pinned processor, corpus and thresholds. That gate uses instructions and anonymous
memory to reduce wall-time noise and records wall and CPU times separately.

The [document workspace baseline](../bench/document-workspace/README.md) covers an overflowing
invoice, an agreement with annexes and a fillable intake form in the website runtime.

The [architecture](architecture.md) describes windowed pagination, reuse of resolved fonts and
decoded images, bounded per-key caching, worker isolation and deadlines. Main also warms workers
and recycles processes above the configured RSS threshold. Result caching and in-flight request
sharing can change observed latency. Disable them or classify cache and shared responses when
measuring rendering itself. [Worker configuration](guides/server-configuration.md) ·
[Allocator experiments](../bench/perf/ALLOCATOR.md)
