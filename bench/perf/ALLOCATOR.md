# Choosing the global allocator (plan 02 Task 15)

Measured on 2026-12-03 at `aa4844a` (Intel i7-1265U, one P-core, CPU 2). **Decision: keep the
current setup** on both non-wasm targets: dlmalloc as the global allocator of the static musl
binary, and the system allocator (glibc's malloc) on glibc. mimalloc is not adopted on either
target. It fails the memory rule on both, and in its default configuration it breaks the
worker's heap limit.

## Decision rule

Adopt mimalloc on a target only if all of these hold, compared with the current allocator on
that target:

- `invoice-1650` `cpu_ms` improves by at least 5 %;
- retired instructions are not worse by more than 3 %;
- no case's `peak_anon_kib` or `peak_kib` grows by more than 10 %.

| target | invoice-1650 `cpu_ms` | instructions | worst `peak_anon_kib` | worst `peak_kib` | result |
|---|---:|---:|---:|---:|---|
| musl: mimalloc (default options) against dlmalloc | every job aborts | | | | **fails**: the worker cannot render under the default 512 MiB heap limit |
| musl: mimalloc, eager arena commit off, against dlmalloc | −7 % | −3 to −21 % | **+45 %** (invoice-logo-png); invoice-1650 **+30 %** | **+23 %** (invoice-1650) | **fails** the memory rule |
| glibc: mimalloc (default options) against glibc malloc | −19 % | −2 to −15 % | **+114 %** (report-12) | **+43 %** | **fails**: memory rule, and html-invoice-8000 aborts under the 512 MiB limit |
| glibc: mimalloc, eager arena commit off, against glibc malloc | −42 % (noisy, see below) | −2 to −15 % | **+41 %** (report-240); invoice-1650 **+32 %** | **+34 %** (invoice-6600) | **fails** the memory rule |

The memory figures do not depend on machine load. The current allocators' peaks were the same in
every pass, within 3 %. mimalloc's varied more: invoice-1650's `peak_anon_kib` was 53 936 to
63 696 KiB on musl. Even its smallest pass is +11.7 % over dlmalloc's 48 300 KiB. So the memory
rule fails whatever the timing noise.

## mimalloc and the worker's heap limit

The worker caps its own memory with `RLIMIT_DATA` (`PRESSJET_WORKER_HEAP_MB`, default 512;
`worker::limit`). mimalloc 2.2 (libmimalloc-sys 0.1.44) reserves its arenas 1 GiB at a time and,
on Linux with overcommit, commits them at once (`arena_eager_commit`), so the reservation counts
against `RLIMIT_DATA` in full:

- static musl + mimalloc: every job aborts with
  `fatal runtime error: Failed to grow TLS destructor list` at 512 and at 1024 MiB, and
  renders at 2048 MiB. Through the HTTP server every request gets a 502.
- glibc + mimalloc: small jobs render; `html-invoice-8000` (live heap about 390 MB) aborts at
  512 and 1024 MiB, and renders at 2048 MiB.
- With `MIMALLOC_ARENA_EAGER_COMMIT=0` both render every case at 512 MiB. The pool starts workers
  with a cleared environment, so adopting mimalloc would also mean setting that option for every
  process the server limits (workers, the HTML module, redaction), or calling `mi_option_set`
  through FFI.

With `MIMALLOC_PURGE_DELAY=0` as well (memory returned to the system as soon as it is freed), the
peaks fall back to the current allocators' (invoice-1650: 44 704 / 59 820 KiB on musl against
48 300 / 63 812 KiB for dlmalloc), but `cpu_ms` rises above the current allocator on every case of
a 3-pass check (invoice-1650: 98 ms against 89 ms on musl, 119 ms against 66 ms on glibc).

## Method

`bench/perf/run.sh` measures the engine's `speed` example, which never links the server's
`#[global_allocator]` (it is in `crates/pressjet-server/src/main.rs`), so it cannot compare
allocators; it was used only as the perf gate of this change. The comparison uses
`bench/perf/allocator.py` instead: it feeds the `speed` cases as worker job frames
(`bench/perf/worker_frames.py`, also used by `profile.sh --worker`) to `<binary> worker 512`, the
process that renders in production with the default heap limit, under
`perf stat -e cpu_core/instructions/u,task-clock`, as root with `--cap-add PERFMON`, pinned to
CPU 2 like `run.sh`. Each case runs with N + 2 jobs and with 2 jobs; the difference divided by N
gives `instructions` and `cpu_ms` (on-CPU time of the worker, user plus system) per job. N is 15,
fewer for cases over 200 ms (invoice-6600: 11, html-invoice-8000: 3). `peak_kib` is the worker's
`VmHWM` after the last job and `peak_anon_kib` subtracts `RssFile` and `RssShmem`, as in `speed`.
Five passes; each pass runs every case for every binary, one container per binary, in an order
that rotates between passes. The tables give the median over the passes.

Binaries, all from `aa4844a` with only the allocator changed:

- **musl**: `scripts/build-binary.sh` (rust:1.100-alpine, static), three builds: dlmalloc (the
  shipped setup), mimalloc (`mimalloc = { version = "0.1", default-features = false }`, 0.1.48)
  and no `#[global_allocator]` (musl's own malloc).
- **glibc**: release builds of `pressjet-server` in the dev image (`pressjet-dev:1.100`, glibc),
  with and without mimalloc. The brief asked for the glibc Docker image; building images was not
  possible on this machine (disk), and the dev image's release build is the same code with the same
  profile and libc family.
- Both run in the dev image (the static binary does not depend on it).
- "eager arena commit off" is the mimalloc binary run with `MIMALLOC_ARENA_EAGER_COMMIT=0`.

Reproduce:

```bash
python3 bench/perf/allocator.py --passes 5 --out target/alloc/results.json \
  musl-dlmalloc=target/alloc/musl-dlmalloc musl-default=target/alloc/musl-default \
  musl-mimalloc=target/alloc/musl-mimalloc \
  musl-mimalloc-lazy=target/alloc/musl-mimalloc@MIMALLOC_ARENA_EAGER_COMMIT=0 \
  glibc-system=target/alloc/glibc-system glibc-mimalloc=target/alloc/glibc-mimalloc \
  glibc-mimalloc-lazy=target/alloc/glibc-mimalloc@MIMALLOC_ARENA_EAGER_COMMIT=0
```

**Timing noise.** The machine was busy during the measurement (load average 3 to 6; another
checkout's `cargo test` and the desktop were running). Instructions and memory are unaffected, but
`cpu_ms` was not stable: invoice-1650's five passes spread from 83 to 117 ms (dlmalloc), from 85 to
167 ms (glibc malloc) and from 53 to 110 ms (glibc + mimalloc, eager commit off). The `cpu_ms`
columns show direction, not a precise ratio. The decision does not depend on them: the memory rule
fails on its own.

## Worker results

Median of five passes. The first columns are the current allocator; the others are the change
against it.

### musl (static binary)

| case | dlmalloc `cpu_ms` | instr (M) | `peak_anon` / `peak` (KiB) | mimalloc, lazy: cpu | instr | peak_anon | peak | musl malloc: cpu | instr | peak_anon | peak |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| invoice-30 | 1.8 | 12.4 | 8600 / 24028 | −15 % | −11.2 % | +16 % | +5 % | +59 % | +0.9 % | −5 % | −4 % |
| invoice-330 | 18.4 | 137.8 | 16828 / 32272 | −21 % | −11.3 % | +18 % | +9 % | +45 % | −0.6 % | −9 % | −6 % |
| invoice-1650 | 93.7 | 696.9 | 48300 / 63684 | −7 % | −10.9 % | +30 % | +23 % | +38 % | −0.5 % | −3 % | −3 % |
| invoice-6600 | 303.6 | 2828.1 | 214056 / 229440 | +19 % | −10.9 % | +5 % | +5 % | +89 % | −0.5 % | −23 % | −21 % |
| report-12 | 2.7 | 17.5 | 8008 / 23264 | −7 % | −3.5 % | +22 % | +6 % | +52 % | +1.0 % | −1 % | −2 % |
| report-240 | 42.0 | 284.1 | 11440 / 26668 | −3 % | −3.0 % | +42 % | +17 % | +30 % | +0.4 % | −4 % | −4 % |
| html-invoice-1 | 1.0 | 5.4 | 7752 / 23972 | −16 % | −15.7 % | +6 % | +1 % | +89 % | +2.7 % | −1 % | −1 % |
| html-invoice-100 | 14.2 | 112.6 | 12032 / 28504 | −18 % | −20.9 % | +32 % | +12 % | +40 % | +1.2 % | −4 % | −4 % |
| html-invoice-500 | 84.0 | 573.8 | 30492 / 46968 | −23 % | −20.2 % | +22 % | +13 % | +34 % | +1.1 % | −8 % | −6 % |
| html-invoice-8000 | 1177.9 | 9315.9 | 371060 / 387636 | +27 % | −20.3 % | +5 % | +5 % | +37 % | +1.4 % | −10 % | −10 % |
| invoice-logo-png | 6.2 | 49.8 | 9264 / 25844 | −1 % | −14.9 % | +45 % | +16 % | +59 % | +1.2 % | −2 % | −2 % |

mimalloc with default options: every case failed (see above). musl's own malloc (mallocng) uses
slightly less memory but 30–89 % more CPU than dlmalloc, which confirms dlmalloc as the musl choice
among these.

### glibc (dev image release build)

| case | glibc malloc `cpu_ms` | instr (M) | `peak_anon` / `peak` (KiB) | mimalloc, lazy: cpu | instr | peak_anon | peak | mimalloc, default: cpu | instr | peak_anon | peak |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| invoice-30 | 1.8 | 12.3 | 8496 / 24468 | −44 % | −9.7 % | +19 % | +10 % | −27 % | −9.7 % | +85 % | +33 % |
| invoice-330 | 17.8 | 136.2 | 17260 / 33292 | −40 % | −9.5 % | +15 % | +11 % | −20 % | −9.5 % | +27 % | +16 % |
| invoice-1650 | 100.1 | 689.7 | 48248 / 64092 | −42 % | −9.2 % | +32 % | +26 % | −19 % | −9.2 % | +38 % | +30 % |
| invoice-6600 | 369.2 | 2795.0 | 164716 / 180632 | −29 % | −9.0 % | +37 % | +34 % | −14 % | −8.9 % | +38 % | +35 % |
| report-12 | 2.3 | 17.2 | 8284 / 24208 | +3 % | −2.8 % | +19 % | +9 % | +28 % | −2.8 % | +114 % | +43 % |
| report-240 | 35.0 | 278.6 | 11708 / 27656 | +11 % | −2.2 % | +41 % | +20 % | +27 % | −2.2 % | +69 % | +32 % |
| html-invoice-1 | 0.8 | 5.1 | 8108 / 25032 | −17 % | −11.2 % | +3 % | +5 % | −24 % | −11.2 % | +69 % | +27 % |
| html-invoice-100 | 9.5 | 103.4 | 11660 / 28632 | +1 % | −14.7 % | +37 % | +20 % | −25 % | −14.7 % | +70 % | +32 % |
| html-invoice-500 | 50.8 | 529.6 | 32000 / 48976 | −9 % | −14.3 % | +13 % | +11 % | −24 % | −14.3 % | +26 % | +19 % |
| html-invoice-8000 | 711.9 | 8592.2 | 332232 / 349200 | +29 % | −14.2 % | +18 % | +17 % | failed | | | |
| invoice-logo-png | 4.7 | 46.8 | 9624 / 26776 | −13 % | −10.2 % | +39 % | +18 % | −10 % | −10.2 % | +63 % | +28 % |

Between the two current setups, the static musl binary retires 1–9 % more instructions than glibc.
The gap is largest on HTML, where allocation is heaviest. This matches the profile
(`PROFILE-c05ade5.md`): dlmalloc's lock and musl's `memcpy`/`memset` cost the musl build cycles,
and none of the allocators measured here removes that cost without using more memory.

## HTTP throughput (`bench/bench.py throughput --clients 1 4 16 --seconds 20`)

Each binary ran as `pressjet serve` in the dev image, pinned to CPU 2 with 1 GiB
(`--cpuset-cpus 2 --memory 1g`, so one worker), `PRESSJET_MAX_PAGES=2000`,
`PRESSJET_CACHE_BYTES=0`; the client ran on the E-cores (`taskset -c 4-11`), with
`--gotenberg none --containers bench-alloc none` so CPU time comes from the container's cgroup.
One-page invoices; one run per binary (load average 2 to 6).

| binary | clients | documents/s | p50 ms | p95 ms | CPU ms per document |
|---|---:|---:|---:|---:|---:|
| musl, dlmalloc (shipped) | 1 | 437.2 | 2.0 | 3.3 | 1.8 |
| | 4 | 526.0 | 7.0 | 11.1 | 1.9 |
| | 16 | 508.8 | 29.4 | 44.5 | 2.0 |
| musl, musl malloc | 1 | 268.4 | 3.4 | 4.9 | 3.2 |
| | 4 | 307.8 | 12.3 | 17.3 | 3.2 |
| | 16 | 298.6 | 50.7 | 72.3 | 3.3 |
| musl, mimalloc | – | every request 502 (the worker aborts under its heap limit; the server clears the worker's environment, so the eager-commit option cannot be passed in) | | | |
| glibc, glibc malloc | 1 | 563.8 | 1.6 | 2.4 | 1.3 |
| | 4 | 689.6 | 5.2 | 9.1 | 1.4 |
| | 16 | 676.1 | 20.6 | 43.0 | 1.5 |
| glibc, mimalloc | 1 | 587.9 | 1.5 | 2.4 | 1.2 |
| | 4 | 662.7 | 5.7 | 8.4 | 1.5 |
| | 16 | 734.9 | 19.6 | 33.2 | 1.4 |

On glibc, mimalloc is within ±9 % of glibc's malloc on one-page invoices, which is within the run's
noise. The largest difference in the table is between the targets: the glibc server completes
about 1.3 times as many one-page documents per second as the static musl server on the same core.

## What would change the decision

- A memory budget that accepts about +30–45 % peak anonymous memory for about 10–20 % fewer
  instructions (mimalloc with eager arena commit off), together with passing that option to every
  process the server limits.
- Shipping a glibc-linked binary (for example on a distroless `cc` base) instead of the static musl
  one. This is a packaging decision outside this task, but it is where the measured gap is. Done
  in Task 19: see [glibc vs static musl](#glibc-vs-static-musl).

## glibc vs static musl

Plan 02 Task 19. Measured on 2026-12-03 at `34051ad` (same machine, CPU 2). **Decision: ship a glibc build as the
default Linux binary**, next to the static musl build, which stays for Alpine and systems with a
glibc older than 2.28. The Docker image was already a glibc build (`distroless/cc-debian13`).

### Decision rule and result

Adopt the glibc build only if, against the static musl binary (dlmalloc):

| rule | measured | result |
|---|---|---|
| one-page invoice at least 10 % faster | HTTP, one client: **+42 %** documents/s (546 against 385), CPU per document 1.3 against 2.0–2.1 ms | passes |
| `invoice-1650` `cpu_ms` at least 10 % lower | **−15 %** (72.5 against 85.4 ms; instructions −1.0 %) | passes |
| no case's `peak_anon_kib` more than 10 % higher | worst **+5.9 %** (html-invoice-1, 8164 against 7712 KiB); invoice-6600 −23 %, html-invoice-8000 −11 % | passes |
| every case renders under the worker's 512 MiB heap limit (`RLIMIT_DATA`, which glibc's thread arenas count against) | every case rendered in every pass, html-invoice-8000 included (332 MB anonymous peak) | passes |

`html-invoice-1` takes about 1 ms per job, below what `cpu_ms` per job resolves on this machine
(the five passes spread from 0.6 to 1.3 ms for glibc, 0.9 to 1.4 ms for musl); its instructions are
5.7 % lower on glibc. The one-page rule is therefore judged on the HTTP throughput, which is what
the 1.3× figure of the allocator measurement above came from.

### Binaries

- **glibc**: `scripts/build-binary.sh --gnu`: a release build of `pressjet-server` in
  `quay.io/pypa/manylinux_2_28_x86_64:2026.12.01-1`
  (`sha256:13fcfc34ebda190dc5781b8abef30bb4ebd41b947cc9e48af93a21ce73492fd4`; AlmaLinux 8,
  glibc 2.28, gcc-toolset 14) with the Rust 1.100.1 toolchain of the local `rust:1.100` image.
  Its newest glibc symbol version is `GLIBC_2.28`; it links libc, libm, libpthread, libdl and
  libgcc_s. This is the build the release workflow ships (with the runner's 1.100 toolchain; the
  aarch64 build uses `manylinux_2_28_aarch64:2026.12.01-1`,
  `sha256:05d90f7f4d0ebc1992532a5da93eaf1e513356ce6c43eed885faf773e41583d5`).
- **musl**: `scripts/build-binary.sh` (rust:1.100-alpine, static, dlmalloc), the shipped static
  binary.

Both run in the dev image (`pressjet-dev:1.100`, Debian trixie, glibc 2.41) for the measurement.

### Worker results

`bench/perf/allocator.py`, method as above, five passes, medians; the binaries' order rotates.

```bash
python3 bench/perf/allocator.py --passes 5 --out target/glibc/worker.json \
  musl=target/glibc/musl-dlmalloc gnu=target/glibc/gnu-2.28
```

| case | musl `cpu_ms` | glibc `cpu_ms` | cpu | musl instr (M) | instr | musl `peak_anon` / `peak` (KiB) | glibc `peak_anon` / `peak` (KiB) | peak_anon |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| invoice-30 | 1.4 | 1.1 | −26 % | 12.3 | −1.2 % | 8596 / 23916 | 8532 / 25256 | −1 % |
| invoice-330 | 14.1 | 11.6 | −18 % | 136.5 | −1.1 % | 16824 / 32316 | 17208 / 33912 | +2 % |
| invoice-1650 | 85.4 | 72.5 | −15 % | 690.1 | −1.0 % | 48360 / 63556 | 48376 / 65120 | +0 % |
| invoice-6600 | 415.7 | 384.1 | −8 % | 2801.8 | −1.3 % | 214052 / 229540 | 164740 / 181356 | −23 % |
| report-12 | 2.9 | 2.5 | −14 % | 16.8 | −1.9 % | 8008 / 23200 | 8324 / 24880 | +4 % |
| report-240 | 44.1 | 41.4 | −6 % | 270.5 | −2.2 % | 11440 / 26708 | 11724 / 28192 | +2 % |
| html-invoice-1 | 1.0 | 1.0 | +0 % | 4.8 | −5.7 % | 7712 / 24124 | 8164 / 26028 | +6 % |
| html-invoice-100 | 15.2 | 10.4 | −31 % | 108.6 | −7.7 % | 12352 / 28540 | 11728 / 29428 | −5 % |
| html-invoice-500 | 92.6 | 69.4 | −25 % | 557.4 | −7.7 % | 34144 / 50548 | 32628 / 50408 | −4 % |
| html-invoice-8000 | 1253.0 | 1029.5 | −18 % | 9049.3 | −7.7 % | 371888 / 388332 | 332228 / 350152 | −11 % |
| invoice-logo-png | 5.3 | 3.6 | −32 % | 37.5 | −7.1 % | 9396 / 26104 | 9524 / 27524 | +1 % |

`peak_kib` (VmHWM) is 1–8 % higher for glibc on the small cases because it includes the shared
libraries' resident pages; `peak_anon_kib` leaves them out. The load average fell from about 10 to
2.5 during the run; instructions and memory do not depend on it, `cpu_ms` does (invoice-1650's
passes: 74–94 ms musl, 62–105 ms glibc).

Before this run, `target/alloc-frames/` held job frames written before the job frame gained its
cache scope (`afde13b`); `allocator.py` reuses frames that exist, so every job was refused. Delete
that directory after a protocol change.

### HTTP throughput (`bench/bench.py throughput --clients 1 4 16 --seconds 20`)

Set up as above (one P-core, 1 GiB, one worker, cache off, client on the E-cores); two rounds per
binary in the order musl, glibc, glibc, musl. Documents per second are the mean of the two rounds;
latencies and CPU give the range over the two:

| clients | musl documents/s | glibc documents/s | glibc / musl | musl p50 / p95 ms | glibc p50 / p95 ms | CPU ms per document, musl / glibc |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 384.7 | 545.9 | 1.42 | 2.3–2.4 / 3.4–3.5 | 1.6–1.7 / 2.5 | 2.0–2.1 / 1.3 |
| 4 | 478.2 | 742.5 | 1.55 | 7.6–7.9 / 11.0–11.2 | 5.1 / 7.6–8.0 | 2.1 / 1.3–1.4 |
| 16 | 477.6 | 713.8 | 1.49 | 31.0–31.9 / 46.1–47.1 | 20.9–21.4 / 31.4–33.2 | 2.1 / 1.4 |

The gap is larger over HTTP than in the worker alone: the HTTP process is multi-threaded, and
dlmalloc's single lock and musl's `memcpy`/`memset` (see `PROFILE-c05ade5.md`) cost it more there.

### Fidelity

Gate A against the glibc binary: every fixture has the same bytes as the goldens (recorded from
the musl build), so musl's and glibc's `libm` give the same results for what the engine computes.
Gate B (Chromium ratchet) passes with the glibc binary.

## Static linking and allocator controls, December 19, 2026

The [four-build experiment](../results/linkage-2026-12-19/README.md) compared
musl + dlmalloc (`base`), dynamic glibc (`gnu`), dynamic glibc + dlmalloc (`dl`)
and static glibc (`static`). The static glibc prototype recovered throughput but
exceeded the 10% peak memory budget. Keep the production defaults.

The [static glibc follow-up](../results/static-memory-2026-12-19/README.md)
adjusted allocation by request size. At eight clients the prototype reached
940.26 one-page PDFs/s. The worst median anonymous peak rose 0.02% against
musl and every median total peak fell. The one-client rate dropped 5.5%
against unchanged static glibc. The changes only apply to Linux GNU builds
with `crt-static`. The published targets are unchanged.

The [isolated-core retest](../results/isolated-2026-12-19/README.md) used
the final build. Two low-load three-minute runs averaged 1037.47 and
910.88 PDFs/s. Only the first cleared 900 in every ten-second window.
All 11 worker cases met the 10% memory budget against musl.

The [thermal and power investigation](../results/thermal-2026-12-20/README.md)
found stable instructions per PDF as CPU cycles per second fell. Alternative
glibc thread cache settings saved at most 0.52% of worker cycles in the
one-page test. Experimental stream and font reuse saved more CPU but
exceeded the large-invoice memory budget.

The [selective reuse build](../results/selective-2026-12-20/README.md)
limited the worker cache to 64 KiB and bypassed documents of 8 KiB or more.
On variable invoices it sustained 1164.48 PDFs/s over three minutes. All 11
worker memory cases passed against musl. Three total RSS measurements
exceeded 10% when compared with the previous static GNU binary instead.
The [build](../../scripts/selective/README.md) remains opt-in.
