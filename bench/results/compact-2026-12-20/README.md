# PressJet | Memory and throughput investigation

December 20, 2026. These local measurements used the experimental build before the version bump to 0.2.0. The single-worker variable workload missed the throughput threshold in eight windows. Reuse remains opt-in. Raw samples are in [single](single/) and [dual](dual/). The [dedicated-server validation](../../production/README.md) is still pending.

Local diagnostic on Linux x86-64, Intel Core i7-1265U. One HTTP container with one rendering worker pinned to logical CPU 2. Eight HTTP clients on CPU 6. 1 GiB container memory limit. Access logs and response cache disabled. The laptop remained available to other processes. Each load used a fresh container, five seconds of warm-up and 24 consecutive five-second samples. A passing run requires 900 PDFs/s in every interval and at most 10% additional total and anonymous peak memory relative to musl.

The final candidate uses adaptive stream and font reuse, compact lookup tables, one HTTP arena for a single-worker server and no worker glibc thread cache. The intermediate candidate used two cached chunks per small size class. Measured in separate runs on the same laptop, intermediate first, then musl, then final after rebuilding. Changes in CPU frequency and host load can affect ordering. Absolute rates are local observations. No dedicated 12-hour release validation or customer traffic replay was performed.

## Sustained HTTP results

| Load | Build | PDFs | Mean/s | Min/s | Below 900 | Total MiB | vs musl | Anon MiB | vs musl | CPU µs/PDF |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| variable | musl | 65431 | 545.2 | 397.4 | 24/24 | 6.609 | +0.0% | 4.203 | +0.0% | 1795 |
| variable | intermediate | 145959 | 1216.3 | 1110.9 | 0/24 | 6.031 | -8.7% | 3.25 | -22.7% | 820 |
| variable | final | 111435 | 928.6 | 767.3 | 8/24 | 5.926 | -10.3% | 3.371 | -19.8% | 1031 |
| standard | musl | 72851 | 607.1 | 584.4 | 24/24 | 6.707 | +0.0% | 4.211 | +0.0% | 1644 |
| standard | intermediate | 280714 | 2339.1 | 1762.3 | 0/24 | 6.504 | -3.0% | 3.18 | -24.5% | 418 |
| standard | final | 221885 | 1848.9 | 1628.8 | 0/24 | 6.195 | -7.6% | 3.086 | -26.7% | 535 |

Total memory uses the maximum sampled cgroup memory.current. Anonymous memory uses memory.stat anon. The peaks can occur at different times. The CPU measurement divides the change in cgroup usage_usec by the number of responses. Every response was checked for HTTP success and PDF framing. Byte-for-byte comparisons ran separately.

## Process and thermal measurements

| Load | Build | First / last 30 s median peak KiB | HTTP anon start → end KiB | Worker anon start → end KiB | Mean GHz | Max °C | Core throttle counter change | AC |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| variable | musl | 6432 / 6500 | 1552 → 1964 | 1920 → 2344 | 3.69 | 90.0 | 0 | True |
| variable | intermediate | 5670 / 5748 | 1080 → 1492 | 1444 → 1816 | 3.7 | 89.0 | 0 | True |
| variable | final | 5712 / 5434 | 1084 → 1516 | 1400 → 1696 | 3.12 | 86.0 | 0 | True |
| standard | musl | 6314 / 6360 | 1560 → 1976 | 1920 → 2344 | 3.91 | 93.0 | 63 | True |
| standard | intermediate | 6356 / 6436 | 1080 → 1536 | 1444 → 1720 | 3.33 | 85.0 | 0 | True |
| standard | final | 6086 / 6176 | 1084 → 1540 | 1396 → 1620 | 2.8 | 76.0 | 0 | True |

CPU frequency, package temperature and AC power were sampled once per second. The throttle counter is a count, not a duration.

## Memory diagnosis

The previous adaptive build allocated private pages during relocation of pointer tables for glyph names, metrics and entity names. Compact tables store integer offsets and use binary search. Both builds retain position independence and GNU RELRO. Anonymous bytes in the executable mappings were measured from /proc/PID/smaps after rendering.

### Allocator experiment

Only the worker thread-cache count changed in this test. Three requests per process. Two fresh processes each at zero and two slots, one at one slot. Values show the median of the per-process RSS high-water marks.

| Case | 2 slots KiB | 1 slot KiB | 0 slots KiB | 0 vs 2 |
| --- | --- | --- | --- | --- |
| invoice-6600 | 126104 | 126024 | 107916 | -14.4% |
| invoice-1650 | 42546 | 42436 | 37940 | -10.8% |
| html-invoice-8000 | 302944 | 302916 | 293552 | -3.1% |

## Long invoices

Six HTTP requests per size and build. Rotating order. Three separate single-worker servers, one active request at a time. Each set of three responses must have identical SHA-256 digests. The long-document latency target allows up to 5% over musl.

| Pages | musl ms | Previous adaptive ms | Final ms | Final vs musl | Final vs previous |
| --- | --- | --- | --- | --- | --- |
| 100 | 271.9 | 256.9 | 260.3 | -4.3% | +1.3% |
| 200 | 370.1 | 409.8 | 373.5 | +0.9% | -8.9% |
| 500 | 1163.5 | 1056.8 | 1190.3 | +2.3% | +12.6% |

## Direct workers

One fresh process per case and build. Three consecutive renders, all checked for identical output. Peak RSS includes file-backed pages. This diagnostic is separate from the production multi-pass allocator gate.

| Case | musl peak KiB | Previous peak KiB | Final peak KiB | vs musl | vs previous | Previous → final anon after render KiB | Previous → final private executable KiB |
| --- | --- | --- | --- | --- | --- | --- | --- |
| invoice-30 | 21892 | 16356 | 15152 | -30.8% | -7.4% | 1604 → 1092 | 1420 → 904 |
| invoice-330 | 26872 | 20408 | 19204 | -28.5% | -5.9% | 1648 → 1132 | 1420 → 904 |
| invoice-1650 | 44216 | 39020 | 37764 | -14.6% | -3.2% | 1648 → 1132 | 1420 → 904 |
| invoice-6600 | 144824 | 109132 | 107852 | -25.5% | -1.2% | 1648 → 1128 | 1420 → 904 |
| report-12 | 21584 | 16240 | 14904 | -30.9% | -8.2% | 1612 → 1096 | 1420 → 904 |
| report-240 | 24240 | 18164 | 16824 | -30.6% | -7.4% | 1660 → 1140 | 1420 → 904 |
| html-invoice-1 | 22852 | 18836 | 17636 | -22.8% | -6.4% | 2076 → 1564 | 1420 → 904 |
| html-invoice-100 | 25884 | 21812 | 20672 | -20.1% | -5.2% | 1752 → 1236 | 1420 → 904 |
| html-invoice-500 | 39660 | 35704 | 34508 | -13.0% | -3.3% | 1776 → 1264 | 1420 → 904 |
| html-invoice-8000 | 366288 | 294944 | 293804 | -19.8% | -0.4% | 1780 → 1264 | 1420 → 904 |
| invoice-logo-png | 25032 | 20136 | 18800 | -24.9% | -6.6% | 1844 → 1324 | 1420 → 904 |

## Correctness and binary SHA-256

The build checks all glyph and metric mappings and 9,854 entity entries. Fidelity logs follow. The old adaptive executable is named before. The intermediate executable is named compact-two. The final executable is named selective.

```text
target/opt/base: 616 matching PDFs
target/selective/pressjet: 616 matching PDFs
Matching fixtures 46
c5005cca8c43e261b94bad02897c8d7b8a76ecdfb9bca80103a4108c417e7039  target/opt/base
266c08d094f67215afeb81edb7f1c2847a12f0d67dd75a7e8bc1fd9e434d914c  target/opt/selective
90b21a71dda9295fbf77681910d38ee8a1613bd2dd5cf6b7bce7d0b1516eccf7  target/deep/before
8139567464c7ba809e4a1b077c6114c896c9b5ecfddd3d66f0526b234445bcc6  target/deep/compact-two
```

## Two-worker capacity

Both builds used a fresh two-worker HTTP container pinned to CPUs 2 and 4. Memory limit 2 GiB. Two clients on CPUs 6 and 8 drove eight HTTP connections each. Each test excluded a five-second warm-up. Variable invoices ran for two minutes per build. Standard invoices ran for 30 seconds per build. The total throughput target applies across the two workers. Aggregate peak memory is compared with musl at the same worker count and duration. These results do not establish single-worker throughput.

| Load | Build | PDFs | Mean/s | Min/s | Below 900 | Total MiB | vs musl | Anon MiB | vs musl | CPU µs/PDF | First / last 15 s median peak KiB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| variable | musl | 86897 | 724.1 | 582.0 | 24/24 | 10.082 | +0.0% | 6.793 | +0.0% | 2426 | 10180 / 10208 |
| variable | final | 148043 | 1233.6 | 1138.5 | 0/24 | 9.117 | -9.6% | 5.727 | -15.7% | 1395 | 8884 / 8836 |
| standard | musl | 23727 | 790.8 | 747.3 | 6/6 | 9.977 | +0.0% | 6.711 | +0.0% | 2257 | 10000 / 9988 |
| standard | final | 74241 | 2474.5 | 2368.2 | 0/6 | 8.641 | -13.4% | 5.383 | -19.8% | 671 | 8516 / 8784 |
