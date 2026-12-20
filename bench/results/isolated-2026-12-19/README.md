# PressJet static glibc on an isolated physical core

December 19, 2026, i7-1265U, Linux x86-64. Same [binaries](binaries.sha256)
as the [static memory study](../static-memory-2026-12-19/README.md).
The final binary cleared 900 PDFs/s on average in both low-load runs.
Only the first stayed above 900 in every ten-second window. The second
averaged 883.28 PDFs/s over its last 150 seconds. The 10% memory budget
held throughout the measured workloads.

## Three-minute runs after waiting for low background activity

AC power, balanced profile, one worker, eight concurrent clients, different
one-page invoices, cache and access logs off, 1 GiB container. No refusals.
The Linux cpuset partition reserved both SMT threads (2 and 3) for the
benchmark. The server used CPU 2, leaving CPU 3 idle (at most 0.01% busy
in these runs). Clients ran on CPUs 8–11. Other host processes remained
running outside the partition. No process was suspended.

| Run in order | PDFs | PDFs/s | p95 ms | Lowest 10 s rate | Windows ≥900 | Anonymous bytes | Total bytes |
|---|---:|---:|---:|---:|---:|---:|---:|
| [Static GNU final](quiet-final.jsonl) | 186752 | 1037.47 | 8.7 | 987.0 | 18/18 | 4567040 | 7553024 |
| [musl base](quiet-repeat.jsonl) | 116230 | 645.68 | 14.5 | 605.6 | 0/18 | 4595712 | 7606272 |
| [Static GNU final repeat](quiet-repeat.jsonl) | 163965 | 910.88 | 11.3 | 857.0 | 5/18 | 4562944 | 7639040 |

The two final builds in this table are the same executable. The highest
sampled anonymous peak was 0.62% below musl. The highest total was 0.43%
above it. Memory comes from cgroup v2 memory.stat (anon) and memory.current
sampled every 10 ms. Brief peaks between samples may be missed.

The start condition was at least 15 one-second samples with llama-server
below 0.05 CPU per sample and estimated background activity below 0.75 CPU
on average. [Activity](activity.csv) is approximate process CPU time from
/proc, excluding PressJet, Python and Docker helpers. The phases are
quiet-final, quiet-base and repeat-final. The activity estimate includes
llama-server. It averaged 0.15, 0.40 and 0.33 CPU respectively. The musl
control had two brief spikes of llama-server activity. The two GNU runs
saw at most 0.01 CPU from it. The desktop remained active.

[Telemetry](telemetry.csv) records the isolated partition, AC, energy
preference, sampled frequency, package temperature and throttle counters
roughly once per second. Phase labels can include startup and cleanup.
Package temperature reached 100 °C and 98 °C in the two low-load GNU runs.
Throttling counters advanced in both. These data cannot separate the effects
of power limits, temperature and activity elsewhere on the laptop.

## Other measurements

| Earlier HTTP series | musl PDFs/s | Original static GNU PDFs/s | Final PDFs/s |
|---|---:|---:|---:|
| [Battery, 3 × 30 s medians](battery-http.jsonl) | 506.58 | 749.49 | 721.24 |
| [AC balanced, 3 × 30 s medians](ac-http.jsonl) | 575.56 | 871.88 | 846.40 |
| [AC balanced, 180 s](ac-sustained.jsonl) | 420.14 | — | 783.36 |
| [AC performance, 180 s](performance.jsonl) | 415.88 | — | 724.68 |

These earlier series had no idle start condition. The 30-second tests rotated
build order. The long runs were sequential. The balanced musl run was
interrupted and repeated in full (balanced-retry-base). Competing workloads
varied substantially, so these results cannot establish a causal effect of
power profile. Telemetry started during the [first worker series](workers.json)
when the laptop switched to AC. Detailed process sampling started during
performance-base.

[AC worker results](ac-workers.json) cover 11 allocator cases, three rotating
passes per binary, 512 MiB worker limit, all successful. Against musl, the
largest median total RSS increase was 0.51% (invoice-logo-png). The largest
median estimated anonymous change was −0.15% (html-invoice-500). The largest
individual increases were 1.36% total and 0.06% anonymous. These tests used
the isolated core with other host activity, so use them for memory comparisons.

## Method

Use the [linkage harness](../../perf/linkage.sh) with HTTP_MEMORY=1, CPU 2
inside a dedicated isolated cgroup v2 partition for CPUs 2–3. This run used
a temporary top-level Docker slice and checked cpuset.cpus.partition and
cpuset.cpus.isolated every 250 ms during HTTP. Use 30 seconds per round,
then 180 seconds per build with one uninterrupted client session. The local
throughput driver counted successful completions by elapsed ten-second window
from thread launch, excluding completions after the deadline from the buckets.
Overall throughput includes the final in-flight requests and actual elapsed
time. Divide windows_10s by ten for PDFs/s. Run the [worker driver](../../perf/allocator.py)
in the same partition with three passes and GLIBC_TUNABLES=glibc.malloc.tcache_count=0
for direct final workers. The pool supplies this setting itself over HTTP.
