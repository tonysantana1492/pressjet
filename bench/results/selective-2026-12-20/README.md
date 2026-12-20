# Selective reuse of PDF streams and font subsets

December 20, 2026. Linux x86-64, i7-1265U, Rust 1.100.0, Debian glibc 2.41.
The [selective worker](../../../scripts/selective/README.md) met the 900 PDFs/s
and 10% memory targets against the existing musl reference in this session.
It is an experimental static GNU build. These numbers do not describe a
published binary or guarantee throughput for other templates or hardware.

## Sustained HTTP

One isolated physical core (server CPU 2, sibling CPU 3 idle), one worker,
1 GiB, response cache and access logs off, clients on CPUs 8–11, AC power.
Each build ran a standard one-page invoice for three minutes, then varied
the line item and amount for three more minutes in the same container.
Both loads change the document title on every request. Build order was
selective, original static GNU, musl. Each build used a fresh container.
The 36 consecutive five-second intervals per load exclude the initial warm-up.
All requests succeeded.

| Build | Standard PDFs/s | Lowest 5 s | Variable PDFs/s | Lowest 5 s | Variable M cycles/PDF |
|---|---:|---:|---:|---:|---:|
| musl | [534.38](base.jsonl) | 294.73 | [531.34](varied-base.jsonl) | 308.65 | 6.596 |
| Static GNU | [819.64](final.jsonl) | 450.23 | [688.97](varied-final.jsonl) | 403.97 | 4.410 |
| Selective GNU | [2408.17](selective.jsonl) | 1729.18 | [1164.48](varied-selective.jsonl) | 1002.79 | 3.037 |

[HTTP summary](http.jsonl) and [binary hashes](binaries.sha256). The standard
invoice repeats the visible page and is especially favorable to stream reuse.
On variable invoices the original GNU run saw about 2.18 additional CPU cores
busy outside the isolated core, versus 0.66 for selective. The raw rate ratio
therefore overstates the speedup attributable to the code.

A [second comparison](pairs.jsonl) reversed order for the second pair. Each
45-second run used variable invoices and a fresh container. The original
build delivered [882.15](pair-1-final.jsonl) and [839.36](pair-4-final.jsonl)
PDFs/s. Selective delivered [1202.35](pair-2-selective.jsonl) and
[1187.21](pair-3-selective.jsonl). Across each build's two runs, selective
reduced CPU cycles per PDF from 4.217 million to 3.064 million (−27.4%).
Every five-second interval for selective exceeded 900 in these runs too.

## Memory

Cgroup v2 memory.stat anon and memory.current sampled every 10 ms throughout
each 180-second HTTP test. Shorter peaks can fall between samples.

| Workload | musl anonymous / total bytes | Selective anonymous / total bytes | Change vs musl |
|---|---:|---:|---:|
| Standard | 4509696 / 7671808 | 4657152 / 7901184 | +3.27% / +2.99% |
| Variable | 4526080 / 7897088 | 4677632 / 7983104 | +3.35% / +1.09% |

The [worker tests](workers.json) used the same isolated core and a 512 MiB
worker limit. All 11 cases completed in three rotating passes. Against musl,
the worst changes in per-case median peaks were −0.08% estimated anonymous
and +0.66% total. Comparing individual passes, the largest increases were
+0.34% and +0.72%. The [previous prototype](../thermal-2026-12-20/README.md)
exceeded 18% anonymous on invoice-6600. The selective build used 94,596 KiB
versus 95,508 KiB on musl in this run.

**The reference matters.** Against the original static GNU binary, the largest
median anonymous increase was 3.39%, but total worker RSS rose 10.33% on
invoice-30, 12.52% on report-12 and 11.31% on report-240. In a separate
[diagnostic](rss.jsonl) after 17 jobs per worker, report-12 showed 2,044 KiB
more file RSS out of a 2,056 KiB VmHWM difference. The same executables
copied to tmpfs showed 14,052 KiB total for selective versus 14,292 KiB
for the original GNU binary. This is sensitive to file-backed pages and
placement. The primary results above remain the measurements from disk.

The [500-page photo document](photos-selective.jsonl) measured 10.7 MiB
anonymous and 153.1 MiB total, versus [11.6 and 153.4 MiB](photos-base.jsonl)
on musl. This separate image-memory test ran after releasing the CPU partition.

## Fidelity and checks

The 46 CLI fixtures produced identical bytes across the three builds.
[Worker verification](../../../scripts/selective/verify.py) also matched
all 116 outputs across repeated jobs, scope changes, 8191/8192/8193-byte
requests, native and HTML inputs, images and large invoices.

From the repository root, check the stored measurements with
`python3 bench/perf/selective.py check bench/results/selective-2026-12-20`.
This checks both sustained workloads and all 11 worker medians against
musl. The short paired comparison and RSS diagnostic are supplementary.
