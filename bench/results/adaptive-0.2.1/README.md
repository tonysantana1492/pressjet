# PressJet 0.2.1 adaptive benchmark session

December 20, 2026, Eastern time. The [release](https://github.com/tonysantana1492/pressjet/releases/tag/v0.2.1) ran on a Linux x86-64 development laptop with an Intel Core i7-1265U and 30.5 GiB of RAM. The drivers ran sequentially on the same machine. CPU affinity limited placement where supported. Other host activity, thermal changes and run order can affect timings. The fixtures contain no customer traffic.

## Service comparison

The [504 measured requests](competitors.csv) cover eight paths, three invoice sizes (1, 100 and 500 items) and 21 rotations after warmup. Each service had logical CPU 2 and 1 GiB of memory. The [summary](competitors-summary.csv) reports median HTTP latency and the median of per-request sampled cgroup memory peaks, including charged file cache. The 5 ms sampler can miss short spikes.

| 500 items | HTTP ms | Peak MiB |
| --- | ---: | ---: |
| PressJet adaptive, JSON | 23.72 | 15.68 |
| PressJet adaptive, HTML | 37.79 | 15.68 |
| jsPDF | 113.77 | 80.71 |
| Gotenberg | 333.37 | 482.74 |
| Browserless | 551.72 | 977.59 |
| Dompdf | 696.06 | 92.69 |
| react-pdf | 1,610.68 | 183.24 |
| WeasyPrint | 1,848.19 | 85.22 |

The [adapters](../../competitors/README.md) use each renderer's supported input. Dompdf produced 18 pages and the others produced 17. The HTML path is the closer comparison for Chromium. Adaptive reuse is eligible for small direct native requests below 8,192 bytes. The 500-item and HTML tests measure whole releases.

## Paired releases

Separate rotations paired 0.2.1 with [0.1.0](release-0.1.0.csv), [0.1.1](release-0.1.1.csv) and [0.2.0](release-0.2.0.csv), with 252 requests per pairing. Compare within each file to keep conditions matched. The baseline rows use the older version.

| 500 items | 0.2.0 glibc | 0.2.1 glibc | Change |
| --- | ---: | ---: | ---: |
| JSON median HTTP | 23.87 ms | 25.18 ms | +5.5% |
| HTML median HTTP | 37.43 ms | 35.44 ms | −5.3% |

Median sampled peak memory fell from about 19 to 16 MiB on both paths. In separate 20-second trials with persistent connections, one worker served the following one-page invoices per second.

| Build | One client | Eight clients |
| --- | ---: | ---: |
| [0.2.0 glibc](throughput-0.2.0.jsonl) | 579.19 | 752.99 |
| [0.2.1 musl legacy](throughput-base.jsonl) | 356.52 | 432.92 |
| [0.2.1 glibc legacy](throughput-final.jsonl) | 391.24 | 572.95 |
| [0.2.1 glibc adaptive](throughput.jsonl) | 1,682.40 | 2,077.32 |

The [fresh-connection burst](independent.jsonl) produced 500 distinct PDFs in 0.466 s with one client and 0.220 s with eight. A [single 500-page PDF](pages.jsonl) took 834 ms at the median, against 4,855 ms for Gotenberg.

## Forme

The [default HTML](forme-http.csv) and [matched pagination](forme-matched.csv) trials add 378 measurements across native PressJet, PressJet WASM and Forme 0.34.1. The matched 25-page invoice took 12.70, 17.63 and 56.74 ms respectively at the median. The [Chrome](forme-chrome.jsonl) and [Edge](forme-edge.jsonl) startup tests include module loading. See also the [native](native.jsonl), [Node](node.jsonl), [browser](browser.jsonl) and [mixed](mixed-node.jsonl) runtime samples.

## Sustained load

The planned 12-hour comparison stopped during the first musl legacy control. Its [210 complete five-second intervals](partial-standard-1-base.jsonl) recorded 496,046 responses in 1,050.08 seconds, or 472.39 PDFs/s. One worker ran with eight clients, one CPU and 1 GiB. Neither glibc mode started this test. There is no sustained adaptive result or long-run memory comparison.

The [gallery service workload](gallery-check.json) averaged 1,068.71 PDFs/s with adaptive reuse, 983.34 with glibc legacy and 733.50 with musl legacy. That separate workload cannot establish a 900 PDFs/s floor in every five-second window.

## Coverage and limits

- [Worker](worker-fidelity.txt) and [CLI](cli-fidelity.txt) comparisons matched 616 and 46 PDFs respectively. The [gallery](gallery-check.json) covered 56,232 outputs. The service's sampled total and anonymous peaks rose 12.08% and 13.38% over musl legacy.
- The [allocator matrix](workers.json) exceeded a 10% peak memory increase over musl in eight of eleven cases. The largest increase was 26.92% for report-12. Against glibc legacy the largest increase was 0.52%. [Instruction checks](perf-check.txt) passed all eleven cases. The [host load](perf.json) limits timing comparisons.
- The [500-photo workload](photos-selective.jsonl) reached 9.9 MiB anonymous and 151.6 MiB total. See the [musl control](photos-base.jsonl), [private memory samples](private-selective.jsonl), [startup](startup.json) and [workspace](workspace.json).
- [20-page](batch-20.txt) and [200-page](batch-200.txt) invoice batches took 18.0 and 216.6 ms. The suite also covers [leases](leases/resources-summary.csv), [forms](forms.jsonl), [barcodes](barcodes.txt), [redaction](redaction.json), [signing](signing.jsonl), [PAdES](pades.txt) and [PDF/UA](ua2.txt).
- [Mixed queue trials](paired-check.txt) measure the trade-off between short invoice latency and lease throughput. See [worker reservation](reservation.jsonl), [60 ms](wait-60-check.txt) and [100 ms](wait-100-check.txt) policies and [output hashes](mixed-output.json).
- [Disk](scale-disk.json) and [memory](scale-memory.json) storage runs accounted for all 96,000 documents across eight trials, including two worker interruptions. Four workers processed 212.87 and 266.51 PDFs/s respectively.
- Paged media covers [10,000 pages](paged-scale.csv), [editorial content](paged-editorial.csv), [7,200 PDFs](paged-endurance.jsonl), [durable jobs](paged-durable.json), [limit recovery](paged-recovery.jsonl), [reader checks](paged-readers.txt) and [fuzz cases](paged-fuzz.txt).

## Reproduction

Start from v0.2.1 (f7e0435e) and follow the [production harness setup](../../production/README.md). Use the published x86-64 binaries listed in [binaries.sha256](binaries.sha256). The harness labels `base`, `final` and `selective` denote musl legacy, glibc legacy and glibc adaptive for the three-way comparisons. The two glibc paths are separate copies of the same executable. The harness selects modes with `PRESSJET_RENDER_MODE`. The allocator trial also disables glibc tcache for both glibc paths. The older `gnu` and `previous` document series refer to 0.1.1 glibc and 0.1.0 respectively.

Apply [the driver changes](session.diff) with `git apply --unidiff-zero` in that checkout. Stage the 0.2.0 glibc executable alongside the earlier versions under `target/validation-tools/0.2.0`. Set a disposable server key and stage the release SDKs before running the phases from the repository root.

```bash
export BENCH_CPU=2 SECOND_CPU=0 CLIENT_CPUS=10,11 PERF_CPU=2
export OUT="$PWD/target/run" PRESSJET_BINARY="$PWD/target/opt/selective"
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
mkdir -p "$OUT"
for phase in preflight competition documents fidelity gallery memory features runtimes queues scale paged engine
do
    bash bench/production/suite.sh "$phase" || exit 1
done
```

Adapt the CPU numbers to your host. These commands cover the eleven completed phases. The partial sample used [the HTTP load generator](../../production/load.py) with the standard fixture, CPU 2 for the server and CPUs 10 and 11 for the clients. The full production gate was not run.
