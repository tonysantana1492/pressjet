# Static glibc worker memory on Linux x86-64

PressJet 0.1.1, a33cdcd1 plus local worker changes, Rust 1.100.0, Debian
glibc 2.41, i7-1265U, December 19, 2026. The [original experiment](../linkage-2026-12-19/README.md)
supplied the two unchanged controls. All comparisons below use fresh runs.

## Results

The adaptive build met both targets. It exceeded 900 one-page invoices/s
in every eight-client round (936.54, 943.98, 948.12 and 920.00).
Across 11 cases, the largest increase over musl in median estimated anonymous
peak was 4 KiB (+0.02%). Total peak fell in every case. Even comparing each
of 33 individual passes with the corresponding musl pass, the largest
increase was 0.38% anonymous and total peak was always lower.

| Build | 1 client PDFs/s | 8 clients PDFs/s | 8 clients p95 ms | Worst anonymous change vs musl | Worst total change vs musl |
|---|---:|---:|---:|---:|---:|
| musl + dlmalloc | 468.18 | 597.20 | 15.25 | — | — |
| Static glibc | 676.38 | 925.92 | 14.95 | +24.63% | +16.14% |
| Static glibc adaptive | 639.46 | 940.26 | 15.20 | +0.02% | −1.18% |

[HTTP measurements](adaptive-http.jsonl) are medians of four rotating
rounds, including the median of round p95s. Each build ran in a fresh
1 GiB container on CPU 2 with one worker, cache and access logging off.
Clients ran on CPUs 8–11 for 10 seconds per concurrency level. No refusals.
The one-client median fell 5.5% against unmodified static glibc. The
eight-client ranges overlap, so the small median gain is inconclusive.

[Worker measurements](adaptive-workers.json) are separate from the HTTP test.
Three rotating passes on CPU 2 with a 512 MiB worker limit completed without
errors. Each cell gives median estimated anonymous peak / median total peak
in KiB. The estimate subtracts file and shared RSS at the last response from
VmHWM. This measures a worker, not the whole server under concurrent load.

| Case | musl | Static glibc | Adaptive |
|---|---:|---:|---:|
| invoice-30 | 2892 / 22320 | 2636 / 19856 | 2260 / 20384 |
| invoice-330 | 7572 / 27256 | 7572 / 24792 | 6276 / 24400 |
| invoice-1650 | 30744 / 50428 | 31244 / 48464 | 24876 / 43000 |
| invoice-6600 | 95284 / 114968 | 115404 / 133520 | 94596 / 113616 |
| report-12 | 2644 / 22072 | 2476 / 20144 | 2064 / 20380 |
| report-240 | 5252 / 24680 | 4568 / 22236 | 3960 / 22276 |
| html-invoice-1 | 2208 / 23500 | 2416 / 23292 | 2080 / 22608 |
| html-invoice-100 | 5220 / 26512 | 6176 / 27052 | 5216 / 26004 |
| html-invoice-500 | 19048 / 40340 | 23740 / 44616 | 19052 / 39840 |
| html-invoice-8000 | 348904 / 370196 | 343240 / 364116 | 278280 / 299068 |
| invoice-logo-png | 3752 / 25300 | 3704 / 24900 | 3148 / 24212 |

Worker CPU time on invoice-1650 fell from 77.57 ms on musl to 68.76 ms
(−11.4%). The largest instruction increase was 2.90%. There are tradeoffs.
For example, report-240 took 42.72 ms against 31.64 ms on unchanged static
glibc and 42.28 ms on musl. The 900 PDFs/s target applies only to the
one-page HTTP workload.

## What changed

Only statically linked Linux GNU workers receive a fixed glibc setting
disabling the per-thread allocation cache. For requests of at least 8 KiB
or spooled input, the worker removes heap padding and sets an 8 KiB mapping
threshold. Large and spooled requests retain the existing 64 KiB override.
After writing the reply, the worker trims free pages and sets 128 KiB
padding and a 1 MiB mapping threshold for subsequent small jobs.

Two earlier experiments each ran with fresh controls. Host load varied,
so compare each candidate with the controls in its own files.

- [Fixed thresholds](fixed-http.jsonl) applied zero top padding and an
  8 KiB mapping threshold from startup with the thread cache disabled.
  [Memory](fixed-workers.json) stayed within budget, but the median was
  only 298.62 PDFs/s against 731.12 for unchanged glibc.
- [Selective trimming](http.jsonl) disabled the thread cache and trimmed
  after larger jobs without adjusting the mapping threshold. It reached
  939.33 PDFs/s with [median peaks](workers.json) in budget, but one
  invoice-330 pass was 14.81% above musl in anonymous memory.

## Reproduce

Use the [control builds](../linkage-2026-12-19/README.md) named base and
static from a33cdcd1. Build the candidate from the updated source.
The direct worker driver bypasses the pool, so pass the worker setting
explicitly. The recorded runs used python:3.13-slim with host perf and
its libraries mounted read-only. The standard driver uses the dev image.

```sh
cargo rustc --release --locked -p pressjet-server --bin pressjet \
  --target x86_64-unknown-linux-gnu -- -C target-feature=+crt-static
cp target/x86_64-unknown-linux-gnu/release/pressjet target/opt/adaptive
bench/perf/linkage.sh target/opt adaptive base static > adaptive-http.jsonl
python3 bench/perf/allocator.py --passes 3 --out adaptive-workers.json \
  base=target/opt/base static=target/opt/static \
  adaptive=target/opt/adaptive@GLIBC_TUNABLES=glibc.malloc.tcache_count=0
python3 bench/perf/check_static_memory.py adaptive-http.jsonl adaptive-workers.json adaptive
```

## Final build checks

The final source factors the size check into a shared predicate. The
[hashes](binaries.sha256) distinguish this rebuild (final) from the measured
prototype (adaptive). All 46 CLI fixtures produced identical PDF bytes on
base, static, trim, adaptive and final. A [mixed worker check](mixed.json)
sent the recorded seven-job sequence three times to each long-lived worker.
All 21 PDFs matched across base, static, adaptive and final. Peak RSS was
299,768 KiB on final and 438,180 KiB on base.

The 500-page photo test (one photo per page, 58.79 MiB PDF) measured
11.1 MiB anonymous and 153.2 MiB total on [final](photos-final.jsonl)
against 11.0 and 154.0 MiB on [base](photos-base.jsonl).
Run `python3 bench/image-memory/private_memory.py "$PWD/target/opt/final" 500`
to repeat it.

The extra HTTP checks below sampled cgroup v2 memory every 10 ms over
each eight-client test, including warm-up. These are sampled container
peaks, including the HTTP process and worker. The host had substantial
competing CPU activity during the [first check](final-http-memory.jsonl).
Final delivered 496.37, 342.06 and 907.75 PDFs/s, while musl delivered
220.90, 305.69 and 557.35. The median sampled anonymous peaks were
4,403,200 and 4,468,736 bytes respectively. These results do not support
a sustained throughput guarantee on a shared host.

The [repeat](repeat-http-memory.jsonl) included both controls. Run
`HTTP_MEMORY=1 bench/perf/linkage.sh target/opt final base static`.
Each value is the median of three rounds. All requests succeeded.

| Build | PDFs/s | Anonymous bytes | Total bytes |
|---|---:|---:|---:|
| base | 492.42 | 4460544 | 7790592 |
| static | 738.45 | 4599808 | 7761920 |
| final | 645.28 | 4415488 | 7479296 |
