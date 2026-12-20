# Linux x86-64 linking and allocation experiment

PressJet 0.1.1, commit a33cdcd1, Rust 1.100.0, i7-1265U, December 19, 2026.
These are local builds. The GNU build environment uses Debian glibc 2.41;
the published GNU package targets glibc 2.28. Compare within this session.

## HTTP

One-page invoices. Four rounds with rotating order, fresh container for each
variant in each round, CPU 2, one worker, 1 GiB, cache and access log disabled.
Clients ran on CPUs 8–11. Each client count ran for 10 seconds. Values are
medians of round results, including the median of the four p95s. No refusals.

| Binary | Linux target and allocator | 1 client PDFs/s | 8 clients PDFs/s | 8 clients p95 ms | CPU ms/PDF at 8 |
|---|---|---:|---:|---:|---:|
| base | musl static, dlmalloc | 431.87 | 615.94 | 14.30 | 1.60 |
| gnu | glibc dynamic, system | 668.36 | 876.27 | 15.00 | 1.15 |
| dl | glibc dynamic, dlmalloc | 585.92 | 909.61 | 14.75 | 1.10 |
| static | glibc static, system | 651.20 | 921.47 | 15.55 | 1.10 |

Static glibc served 49.6% more PDFs/s at eight clients than static musl,
with a slightly higher p95. Static glibc ranged from 761 to 948 PDFs/s and
dynamic glibc from 820 to 939. The ranges overlap. This experiment does
not establish a speed advantage of static over dynamic glibc.

Keeping dlmalloc and changing the target recovered most of the throughput.
The allocator alone cannot explain the difference. This comparison changes
libc, its mutex and memory routines, the target and linkage together.
The [earlier cycle profile](../../perf/PROFILE-c05ade5.md#allocator-glibc-against-the-static-musl-binary)
points to mutex and memory primitives. The new counters do not separate their costs.

## Worker and memory

Three rotating passes of the [allocator driver](../../perf/allocator.py) on CPU 2,
512 MiB worker limit. All 11 cases completed on all variants.

| Case | musl CPU ms | GNU CPU ms | GNU + dlmalloc CPU ms | Static GNU CPU ms |
|---|---:|---:|---:|---:|
| invoice-1650 | 77.33 | 56.64 | 61.49 | 58.32 |
| report-240 | 36.17 | 30.66 | 31.00 | 30.46 |
| html-invoice-500 | 73.86 | 48.61 | 56.56 | 54.27 |

Static GNU reduced median CPU time in all 11 cases. The worst instruction
increase was 0.9%. On invoice-1650, estimated anonymous peak rose from 24,912
to 31,244 KiB (+25.4%). On invoice-6600, total peak rose from 115,160 to
134,424 KiB (+16.7%). Both exceed the [allocator decision rule](../../perf/ALLOCATOR.md#decision-rule).
The separate 500-photo trial showed little change in private memory (10.6 to 10.8 MiB).

Keep the current release targets. For throughput-sensitive deployments that
support glibc, use the existing GNU package. For a static-only deployment,
test heap retention on medium invoices before promoting the prototype.
A follow-up should vary the worker's glibc mmap threshold and measure the
CPU cost of additional mappings. Recheck DNS, TLS, user lookup, signing,
worker limits, distribution requirements and other architectures before shipping.

## Reproduction

Use a disposable checkout and the rust:1.100-slim-trixie image with musl-tools
installed and the x86_64-unknown-linux-musl Rust target available. Set the output
directory before building. The final two sed commands change only the disposable
checkout for the allocator control.

```bash
export CARGO_TARGET_DIR="$PWD/target"
mkdir -p target/opt
cargo build --release --locked -p pressjet-server --target x86_64-unknown-linux-musl
cp target/x86_64-unknown-linux-musl/release/pressjet target/opt/base
build_gnu() {
  cargo rustc --release --locked -p pressjet-server --bin pressjet \
    --target x86_64-unknown-linux-gnu -- "$@"
}
bin=target/x86_64-unknown-linux-gnu/release/pressjet
build_gnu && cp "$bin" target/opt/gnu
build_gnu -C target-feature=+crt-static && cp "$bin" target/opt/static
sed -i '/^\[target.*musl.*dependencies\]/d' crates/pressjet-server/Cargo.toml
sed -i '/^#\[cfg(target_env = "musl")\]/d' crates/pressjet-server/src/main.rs
build_gnu && cp "$bin" target/opt/dl
bench/perf/linkage.sh target/opt > http.jsonl
python3 bench/perf/allocator.py --passes 3 --out workers.json \
  base=target/opt/base gnu=target/opt/gnu dl=target/opt/dl static=target/opt/static
```

The worker run used python:3.13-slim with host perf and its libraries mounted
read-only, with the same counter and worker logic as allocator.py.
The static candidate had no ELF NEEDED entries, rendered the sample invoice in
Alpine, and produced byte-identical PDFs to the three other builds across the
46 fixtures loaded by bench/fidelity/build_corpus.py and rendered by golden.py.
This compares the builds with one another, independently of historical goldens.

[HTTP rounds](http.jsonl) · [Worker samples](workers.json) · [Binary hashes](binaries.sha256) ·
[Photo memory, musl](photos-base.jsonl) · [Photo memory, static GNU](photos-static.jsonl)
