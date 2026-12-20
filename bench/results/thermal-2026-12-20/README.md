# What limits sustained PressJet throughput?

Linux x86-64, i7-1265U, December 20, 2026. PressJet 0.1.1 at a33cdcd1
with the [static GNU memory changes](../static-memory-2026-12-19/README.md).
All HTTP series here ran on AC. The [binary hashes](binaries.sha256) identify
each local build. No release settings changed.

## Why the original build slowed down

![Throughput, core cycles, temperature and instructions during restart and idle tests](thermal.png)

| Phase | PDFs/s | Billion cycles/s | Million cycles/PDF | Million instructions/PDF | Mean package °C |
|---|---:|---:|---:|---:|---:|
| [First 30 s](continuous.jsonl) | 1087.44 | 4.52 | 4.154 | 8.289 | 91.9 |
| Last 30 s of the same 180 s | 895.17 | 3.67 | 4.105 | 8.291 | 78.7 |
| [Fresh container, first 30 s](restart.jsonl) | 876.48 | 3.62 | 4.129 | 8.291 | 79.4 |
| [Same worker after 60 s idle, first 30 s](resume.jsonl) | 1052.25 | 4.39 | 4.175 | 8.290 | 95.0 |
| Next 30 s | 851.03 | 3.54 | 4.161 | 8.291 | 79.7 |
| Last 30 s | 862.42 | 3.59 | 4.164 | 8.291 | 79.9 |

The same PID served the restart and resume tests. A fresh process failed to
restore throughput. Resting that process restored it briefly. Across the
first 180 seconds, cycles per second and PDFs/s had Pearson r = 0.997.
The first and last 30 seconds differed by less than 0.03% in instructions
per PDF. The worker accounted for about 90% of container CPU time. Cgroup
quota throttling totaled 0.21 s in 180 s. No HTTP requests were refused.

The fast initial 30 seconds included 10.9 s on the core thermal throttle
counter. The slower final 30 seconds recorded zero. On resumption, the
reported long-term package limit changed from 20 W to alternating readings
of 12 W and 20 W near second 26. The drop in throughput followed. Package
energy readings imply roughly 25.6 W during seconds 94–119 of the independent
[energy log](energy.csv), then 16.0 W during seconds 125–182. The log starts
during the hot restart, spans the rest and ends after resumption. Columns
are Unix time, elapsed seconds, package joules per interval, MMIO long-term
power limit in µW and package temperature in m°C.

This points to a reduced sustained CPU power budget. The measurements do
not separate firmware, chassis cooling policy and other package consumers.
No thermal or power limits were overridden. At 4.12 million cycles/PDF, 900
PDFs/s requires about 3.71 billion cycles/s. At 3.54 billion cycles/s, the
same goal requires at most 3.93 million cycles/PDF.

## Where PressJet can save cycles

- [Five worker allocator settings](allocator.jsonl), five rotating rounds of
  1,200 one-page jobs each. Median cycles per PDF fell from 3,534,111 with
  glibc tcache disabled to 3,515,639 with count 7, a 0.52% saving. Counts
  1 and 2 and count 7 capped at 128 bytes also failed to deliver a 5% saving.
- [Native CPU build](native.jsonl), 240 seconds between two 120-second
  controls ([before](control.jsonl), [after](after.jsonl)). It averaged
  901.05 PDFs/s and 4.132 million cycles/PDF against 4.125 and 4.112 for
  the controls. It missed 900 in 24 of 48 five-second intervals.
- [Worker profile](worker-profile.txt), 14,302 user-cycle samples across
  12,000 one-page jobs with the native build. Functions in zlib-rs account
  for 49.88% of samples in the displayed rows (0.3% cutoff). This is a
  worker-only profile. The HTTP layer is outside the sample.

## Experimental reuse of compressed streams and font subsets

The [experimental patch](memo.patch) enables krilla's comemo feature, evicts
old entries after each job and clears entries when the key scope changes.
The response cache remains off. The standard HTTP benchmark changes the
title while the visible page is repeated. It reached [1214.52 PDFs/s](memo.jsonl)
for 120 seconds with a minimum five-second rate of 1134.99. Varying the
description and price as well yielded [906.73 PDFs/s](varied-memo.jsonl)
over 180 seconds, with 17 of 36 intervals below 900. The first
[variable control](varied-native.jsonl) saw substantial unrelated CPU load
and is excluded from the speed comparison below.

Four additional 45-second runs used fresh containers in reverse order for
the second pair. This reduces the effect of changing package power.

| Variable invoices | PDFs/s | Million cycles/PDF | Lowest 5 s rate |
|---|---:|---:|---:|
| [Native](pair-1-native.jsonl) | 891.95 | 4.204 | 860.50 |
| [Reuse](pair-2-memo.jsonl) | 965.69 | 3.827 | 927.40 |
| [Reuse](pair-3-memo.jsonl) | 969.37 | 3.829 | 942.50 |
| [Native](pair-4-native.jsonl) | 889.82 | 4.195 | 853.95 |

The paired runs saved about 8.8% of cycles per variable PDF. This is a
narrow workload with a shared template and fonts. It gives no guarantee
for unrelated documents.

The first prototype failed the [worker memory budget](workers.json).
Median estimated anonymous peaks exceeded musl by 18.24% on invoice-6600,
17.24% on invoice-1650 and 11.33% on html-invoice-100. Total RSS rose 14.84%
on invoice-6600. A [five-job diagnostic](retention.jsonl) shows the rise
on the second large document. Rotating the scope on each frame also showed
the increase. Each pair of KiB values is estimated anonymous peak and VmHWM.

The second prototype called `comemo::evict(if trim { 0 } else { 1 })`
after writing each response, before glibc trimming. Here `trim` is the
existing static GNU predicate for at least 8 KiB or streamed or spooled
jobs. This [early eviction run](early.jsonl) reached 1191.80 PDFs/s on
the standard workload. [Variable invoices](varied-early.jsonl) averaged
951.01 over 180 seconds. All six 30-second intervals exceeded 900, but
three of 36 five-second intervals missed it, with a minimum of 868.14.
Different CPU budgets make the two prototypes' raw rates hard to compare.
Both needed about 3.84 million cycles per varied PDF under light load.

[Early eviction memory](early-workers.json) recovered the HTML case but
still cost 18.28% more anonymous and 15.38% more total peak memory on
invoice-6600 compared with musl. Both prototypes produced identical bytes
to the original on 46 CLI fixtures and a 64-job worker sequence with scope
changes. This does not qualify them for release. The patch is for synthetic
worker tests only. It enables process-wide memoization in the engine,
including entry points outside the worker loop that lack these eviction
calls. Neither the entry count nor the retained bytes have a hard limit.

The next experiment should restrict reuse to small, same-scope jobs,
bypass memoization before allocating large inputs and enforce a byte cap.
Test mixed job sizes and unrelated documents before evaluating a rollout.
Keep the existing allocator and release builds.

## Reproduction notes

All server runs used the [isolated-core setup](../isolated-2026-12-19/README.md)
with one worker, one CPU, a 1 GiB container, eight clients and no response
cache or access log. The server runs on CPU 2 in a cgroup v2 partition
isolating 2–3, leaving the SMT sibling free. The host remained available
for other tasks. The helper checks the partition, samples the Intel CPU
counters using perf and groups five one-second intervals after warm-up.
Cycles and instructions include kernel work on the isolated CPU. Worker
CPU time is the change in the worker main thread's schedstat. The external
load estimate subtracts the client and the isolated core from host CPU
usage. Endpoint memory samples are not peak measurements. Use the worker
JSON files for the 10% criterion. MMIO limit samples begin with resume.
The original control used the same static GNU build as the preceding study.

Build the native control using Rust 1.100.0 on this machine. To reproduce
the first prototype, apply memo.patch in a separate copy of the same tree
and repeat this build. The early variant changes the eviction call as above.
Only use these binaries on compatible CPUs.

```sh
CARGO_PROFILE_RELEASE_STRIP=false \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C target-cpu=native" \
cargo rustc --release --locked -p pressjet-server --bin pressjet \
  --target x86_64-unknown-linux-gnu -- -C target-feature=+crt-static
# Keep a copy with symbols for profiling, strip the benchmark copy.
strip -o target/opt/native target/x86_64-unknown-linux-gnu/release/pressjet
# With the container running and PRESSJET_API_KEY exported to the client
taskset -c 8-11 python3 bench/perf/thermal.py "$container" "$origin" 180
taskset -c 8-11 python3 bench/perf/thermal.py "$container" "$origin" 180 --vary
```

Use [allocator.py](../../perf/allocator.py) with three rotating passes, the
musl control, the final static GNU binary and one prototype per comparison.
Set GLIBC_TUNABLES=glibc.malloc.tcache_count=0 for direct GNU workers.
All 11 cases ran under a 512 MiB worker limit. The memory comparison uses
per-case medians and the same-session musl control.
