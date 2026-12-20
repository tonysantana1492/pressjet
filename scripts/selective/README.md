# Selective reuse for static GNU workers

See [usage and rollback](USAGE.md) for the opt-in runtime setting.
The release workflow attaches a separate experimental tarball and checksum to
the same GitHub release. Standard SDKs, images and installers keep their existing builds.

Run from the repository root on Linux x86-64 with Docker, Python 3, Bash, tar and patch.

```sh
scripts/selective/build.sh --test
scripts/selective/build.sh
python3 scripts/selective/test_mode.py target/selective/pressjet
scripts/selective/package.sh
python3 scripts/selective/verify.py target/opt/final target/selective/pressjet --enable target/selective/pressjet
```

The final command uses the previous static glibc binary as the reference.
Substitute its path if needed. See the [measurements](../../bench/results/selective-2026-12-20/README.md)
for the tested binaries and baseline.

The builder applies [a small patch](krilla.patch) to an isolated copy of
krilla 0.8.2 from the locked Cargo registry. The copy is selected only for
this build through Cargo's path override. It exposes two points inside the
renderer that are private upstream. The registry source stays untouched.
The build-only cfg `pressjet_selective` makes the hooks available. Each worker
requires `PRESSJET_EXPERIMENTAL_REUSE=true` to activate them.
Normal Cargo builds and published targets keep the upstream implementation.
Review the hooks before upgrading krilla.

## Memory layout

The experimental binary stores HTML entity names, glyph names and standard
font metrics in sorted read-only arrays. Integer offsets replace per-entry
pointers that would otherwise require private relocations in each process.
The lookup uses binary search with full key comparisons. Position-independent
code, RELRO and worker isolation stay enabled.

The [generator](pack_tables.py) verifies source digests before changing private
copies of hayro-font 0.6.0 and web_atoms 0.3.0. The [standalone check](check_tables.rs)
compares every mapping with the original Rust literals, including partial HTML
entity names and reverse glyph mappings. Review both the generated tables and
their callers before upgrading either crate. Only the experimental archive uses
these tables, even when runtime reuse is off.

With reuse enabled, a single-worker server shares one glibc arena across
its HTTP threads. Servers with more workers retain glibc's arena policy.
Workers keep glibc's thread cache disabled. Even one free chunk per size
class raised peak RSS for large invoices in local trials. The renderer's
reuse budget is independent of the allocator.

## What is retained

Only direct native generation requests with a body below 8192 bytes are
eligible. The worker drops its working set before reading a larger or
spooled body, a different operation or a request for another cache scope.
The renderer enables reuse only inside the render call. Each sequential
worker has an independent thread-local LRU cache.

The first miss records a fingerprint. A matching fingerprint from a different
render within the previous 32 eligible renders allows the worker to store
the newly encoded result. The next exact match can reuse it. Stream and
font histories each track the last 32 eligible misses independently. For
example, a recurring font subset can still benefit when each invoice has
different line items. Entries expire after 32 renders without a hit.
A fingerprint collision can admit an extra entry. Only full key comparisons
can return cached bytes.

- Stream lookup compares the complete uncompressed bytes of content and
  character maps. It retains both those keys and the deflated bytes.
- Font lookup uses a weak reference to the exact face and compares the
  ordered glyph IDs. It retains the compressed subset, its glyph count
  and bounding box. PDF object references, character maps and validation
  remain document-specific. ASCII-compatible font streams bypass reuse.
- The budget is 64 KiB of charged cache storage, including both histories,
  the full 24-slot table, keys, weak face charges and encoded buffers. The limit
  per entry is 16 KiB. Allocator overhead and transient render buffers are
  outside this accounting. No completed PDF is cached here.

## Repeat the benchmarks

Use the [isolated-core setup](../../bench/results/isolated-2026-12-19/README.md)
and the server settings from [linkage.sh](../../bench/perf/linkage.sh).
Start a fresh server for each binary and export its PRESSJET_API_KEY to the
client. Each command below records one run and needs a new output file.
Use the same server for both loads, then repeat with the other binaries.
Set `label` to `selective`, `final` or `base`. Pass `-e PRESSJET_EXPERIMENTAL_REUSE=true`
only to the selective server container.

```sh
python3 bench/perf/selective.py record "$container" "$origin" "$dir/$label.jsonl" >>"$dir/http.jsonl"
python3 bench/perf/selective.py record "$container" "$origin" "$dir/varied-$label.jsonl" --vary >>"$dir/http.jsonl"
python3 bench/perf/allocator.py --passes 3 --out "$dir/workers.json" \
  base=target/opt/base \
  final=target/opt/final@GLIBC_TUNABLES=glibc.malloc.tcache_count=0 \
  selective=target/selective/pressjet@PRESSJET_EXPERIMENTAL_REUSE=true,GLIBC_TUNABLES=glibc.malloc.tcache_count=0
python3 bench/perf/selective.py check "$dir"
```

The HTTP driver expects a pre-existing isolated 2–3 partition, CPU 2 for
the server, CPUs 8–11 for clients, and the same Intel counters and power
sensors as [thermal.py](../../bench/perf/thermal.py). For an isolated run,
place allocator.py's worker containers under the same cgroup parent too.
The recorded allocator run used python:3.13-slim with host perf and its
libraries mounted read-only. Direct workers need the glibc setting above
because they bypass the server pool.

See the [compact table and allocator measurements](../../bench/results/compact-2026-12-20/README.md) for the local comparison and its limitations.
