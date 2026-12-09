# Performance and benchmarks

PressJet renders a 500-item invoice over HTTP in a median 52.73 ms from JSON and 108.21 ms from
HTML, with about 26 MiB of memory, about 10 times faster than Gotenberg and 15 to 48 times faster
than Browserless, WeasyPrint and react-pdf in the same run. It starts in under 7 ms and serves
about 590 one-page PDFs per second on one client. Every study below publishes its workload,
versions, settings and raw data so you can reproduce it.

Each study pins a workload, build, runtime and run configuration. The tables describe those
samples; measure your own documents and hardware before sizing a production deployment.

## Warm HTTP renders

The November 30, 2026 invoice run pinned each container to logical CPU 2 of an Intel Core
i7-1265U Linux host with a 1 GiB limit. It used one warm-up and 21 sequential timed requests
per input and engine at each size, with caching disabled. Poppler checked line items, amounts,
totals and page footers for all 504 measured PDFs. PressJet used the static binary with SHA-256
`c375141db2bb89c2e569e30b47f723f2c13d2245e9e6df4e436c9353b7f73257`.

| 500-item invoice | Median HTTP | p95 HTTP | Median CPU | Median sampled peak RAM |
| --- | ---: | ---: | ---: | ---: |
| PressJet JSON | 52.73 ms | 92.91 ms | 51.97 ms | 25.65 MiB |
| PressJet HTML | 108.21 ms | 192.86 ms | 107.26 ms | 25.65 MiB |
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
| Page scaling, Nov 29 | One, 50, 200 and 500 pages rendered in median 1.7, 86.6, 416.9 and 1,360.0 ms, respectively, on the tested native JSON invoice. CPU per page rose from 1.3 to 2.6 ms. Page caps must accommodate the request. [Raw scaling data](../bench/results/page-scaling-2026-11-29.jsonl) · [Driver](../bench/bench.py) |
| One-page throughput, Nov 29 | In separate 20-second local trials, PressJet served 592.8 PDFs/s with one client (p95 2.2 ms) and 791.0 with eight (p95 13.7 ms). Gotenberg 9.10.3 served 3.52 and 2.59 PDFs/s, respectively. [Recorded results and settings](../bench/results/page-scaling-2026-11-29.jsonl) · [Self-hosting context](self-hosting.md#sizing-and-scaling) |
| Invoice batch | Twenty pages took median 36.6 ms and 200 pages took 276.1 ms over seven samples on one pinned logical CPU, with one invoice per page and an embedded logo. Gotenberg 9.10.3 took 425.2 and 1,453.5 ms for equivalent HTML. [Versions, validation and reproduction](../bench/invoice-batch/README.md) |
| Mixed workers, Nov 30 | One pinned CPU, eight closed-loop clients, short invoices mixed with 47-page leases. A paired rerun compared an earlier build with one FIFO worker and a later build with two workers and a 115 ms wait for small jobs. Measured 64.7 and 80.5 PDFs/s. All twelve later rounds kept invoice p95 under 150 ms. Code changes and queue settings both contribute. [Raw results](../web/assets/pressjet-mixed-rerun.jsonl) · [Driver and checks](../bench/competitors/README.md) |
| Forme lanes, Nov 30 | Published Beta 6 and Forme HTML 0.34.1 on native CLI, Node/WASM and Chrome. The 500-item Node/WASM warm p50 was 70.58 versus 309.69 ms. Other fixtures favor Forme or have intervals covering parity. CLI includes process startup and output writes. An SVG fixture was excluded after the published version missed its logo. [Per-fixture numbers and caveats](../bench/results/forme-2026-11-30/README.md) · [Reproduction](../bench/competitors/forme/README.md) |
| In-process PAdES | On the documented Rust 1.100 release build, the 30-run median for RSA-2048 PKCS#1 B-B on a 10-page fixture was 5.32 ms. P-256 B-B was 0.87 ms. Offline P-256 LTA validation was 19.26 ms. The fixture TSA and revocation sources run in memory. [Full setup and reproduction](../plans/digital-signatures/benchmarks.md) |

In Edge 158.0.4370.45 the one-line invoice first-PDF medians were 151.1 ms for the
staged PressJet WASM SDK and 147.6 ms for Forme 0.34.1. The driver used nine fresh browser
contexts per engine with caching disabled over loopback and checked the first output from each
context. This timer includes loading, compilation and rendering. Browser process launch is
outside it. The raw browser samples identify the browser version but do not record a PressJet
binary digest. [Driver and reproduction](../bench/competitors/README.md#paired-forme-html-benchmark) ·
[Edge raw samples](../web/assets/forme-edge.jsonl) The [form benchmark](../bench/acroforms.py), [redaction benchmark](../bench/redaction),
[signing load experiments](../bench/signing) and [agent results](agents/README.md#what-is-measured)
are separate workload families.

## Memory with many photos

A document's private memory stays near its size without photos. With one 640×480 JPEG on each of
500 pages (a 78 MiB request, a 59 MiB PDF), a render took 10.6 MiB of private memory and 609 ms of
CPU on one core, against about 500 MiB and 1.56 s in Beta 12. At 50, 100 and 200 pages it took
4.7, 5.5 and 6.5 MiB. The request and the answer are kept in files while they are handled (see
`PRESSJET_SPOOL_BYTES` in [server configuration](guides/server-configuration.md)), so the
container's page cache holds them, and the kernel reclaims it under pressure. JPEGs are written
into the PDF unchanged; PNGs are still decoded, so a document of large PNGs takes memory in
proportion to their pixels. [Method, scripts and raw data](../bench/image-memory/README.md)

## Scaling across workers

The December 6, 2026 run moved one workload across 1, 2 and 4 one-CPU `worker` processes, with two
`api` processes, PostgreSQL 17.12 and MinIO 2025.7.23 (artifacts in the bucket). From eight client
threads it submitted one batch of 10,000 one-page records of the gallery `invoice` template and 2,000
single HTML jobs, and every run started on a fresh database. The host was an Intel Core i7-1265U
(12 logical CPUs, 30.5 GiB, Linux 7.0.0, Docker 29.1.3) that also ran the clients, the two api
processes, PostgreSQL and MinIO, and some unrelated containers of another project, so the load
average before each run (2.7 to 5.9 over one minute, partly the previous run's tail) is in the result file. The
server binary was built from commit `8ab9949` (release profile, glibc), which settles a batch with
one index probe while any of its records is still queued or running; the first run of this
workload, on commit `2c074a4`, measured 2.04 times at four workers because every finished record
locked and counted the whole batch (about 5 ms each, 50 seconds per 10,000 records, one worker at a
time). The row `4, one killed` stopped one worker with `SIGKILL` once 30 % of the documents were
done and the victim was working; the kill landed at 30.9 % (disk) and 31.9 % (memory), and the
other three finished its work once its claim ran out.

| Workers | PDFs/s | Speed-up | p50 / p95 of a single job | Lost | Duplicated | Peak PostgreSQL connections |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| 1 | 42.12 | 1.00 | 0.21 s / 1.01 s | 0 | 0 | 15 |
| 2 | 62.64 | 1.49 | 0.12 s / 0.73 s | 0 | 0 | 17 |
| 4 | 71.03 | 1.69 | 0.11 s / 0.53 s | 0 | 0 | 22 |
| 4 (repeat of the same run) | 90.29 | 2.14 | 0.12 s / 0.94 s | 0 | 0 | 21 |
| 4, one killed (at 30.9 %) | 91.64 | 2.18 | 0.11 s / 0.63 s | 0 | 0 | 21 |

Zero documents were lost or duplicated in all five runs: after each, every job and batch record had
one distinct artifact, and the objects in MinIO (12,000) matched the keys in the database one for
one. In the killed run one job was run a second time (its attempt count is 2) and wrote the same key.
The 12,000 PDFs per run are 10,000 batch records and 2,000 single jobs.

**The target of 3.2 times at four workers was not met: 1.69 and 2.14 times in two identical runs
(42 to 54 % efficiency).** The two runs differ by 27 % on a host that was shared with other
containers, so the spread is as large as the gain from the settle fix and the table cannot say
that 4 is better than 2.04 of the first run with any confidence; the single-worker figure (42.1,
against 38.0 before) did improve. What the runs show:

* *The settle step is gone as a limit.* `SELECT EXISTS …` takes 0.8 to 1.2 ms per call in the two four-worker disk runs that were not interrupted, 7.9 to 11.7 s
  over 10,000 records and spread over four workers, against 48 to 52 s serialized before; the claim
  query takes 0.41 to 0.47 ms per claim in the disk runs (`pg_stat_statements`, in the result file). The remaining
  locked count runs once or a few times per batch (5 ms each).
* *The object store's disk is still the largest cost on this host.* The same four workers on
  MinIO's objects in memory (table below) did 165 to 175 PDFs/s, 1.8 to 2.4 times the disk
  runs. Measured alone on the same volume, MinIO took 11.5 ms for a sequential 14.5 KB `PUT` (87 per
  second) and reached 98, 266 and 383 `PUT`s per second with 2, 4 and 8 concurrent uploaders, more than the 71 to 92
  per second the four workers write, so the disk is not the ceiling when MinIO is alone; in the run
  it shares one NVMe device with PostgreSQL's write-ahead log and the other containers' load, and
  that contention is the likely difference between the disk and memory runs (not isolated here).
  An earlier measurement of 61, 74 and 93 `PUT`s per second for 1, 2 and 4 uploaders was lower, so
  this figure varies with what else the host is doing.
* *Workers are idle part of the time while 10,000 records are queued.* The average number of jobs
  running was 2.9 to 3.1 of four on disk and 2.1 to 2.4 on memory (it includes the ramp while the
  batch is being submitted and the tail of the singles), and the host was 22 to 39 % busy, so it
  was not CPU-bound. The claim and the settle account for about 2 ms of the 50 ms a document
  takes, so the rest of the gap is in the worker's own cycle and was not profiled here.

The same run with MinIO's objects on a memory volume (`--objects-tmpfs`, a diagnostic and not a
deployment) took the disk out of the upload:

| Workers | PDFs/s | Speed-up | p50 / p95 of a single job | Lost | Duplicated | Peak PostgreSQL connections |
| --- | ---: | ---: | --- | ---: | ---: | ---: |
| 1 | 63.58 | 1.00 | 0.16 s / 1.04 s | 0 | 0 | 14 |
| 2 | 93.07 | 1.46 | 0.07 s / 1.00 s | 0 | 0 | 18 |
| 4 | 164.66 | 2.59 | 0.06 s / 0.44 s | 0 | 0 | 22 |
| 4, one killed (at 31.9 %) | 174.50 | 2.74 | 0.06 s / 1.00 s | 0 | 0 | 21 |

That is 2.59 to 2.74 times at four workers (2.30 before the settle fix), still short of 3.2 and
with the workers idle 40 to 48 % of the time as described above. Eight Python client threads, two
api processes, PostgreSQL and MinIO shared the 12 logical CPUs with the workers.
The result is for this host and this storage; a production object store with parallel durable
writes would change the disk figures. [Method, containers and raw per-second series](../bench/scale/README.md) ·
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
decoded images, bounded per-key caching, worker isolation and deadlines. The server also warms workers
and recycles processes above the configured RSS threshold. Result caching and in-flight request
sharing can change observed latency. Disable them or classify cache and shared responses when
measuring rendering itself. [Worker configuration](guides/server-configuration.md) ·
[Allocator experiments](../bench/perf/ALLOCATOR.md)
