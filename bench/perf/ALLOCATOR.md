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
  one. This is a packaging decision outside this task, but it is where the measured gap is.
