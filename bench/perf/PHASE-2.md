# Phase 2 exit measurements (plan 02, quick wins)

Plan 02 collected the cheap, low-risk reductions found by the Phase 0 profile (`PROFILE-c05ade5.md`):
less copying in layout and paint, work done once instead of per request, lazier font loading, a
cache for decoded images, a leaner worker protocol and worker recycling. This file records the
measurements at `b4648b6` (HEAD of `perf/quick-wins-beta-8`) against `baseline-c05ade5.json`.

## How it was measured

- Metrics: retired user-space instructions per render and `peak_anon_kib`, the two metrics the
  gate uses (see `README.md`). `peak_kib` is information only. Wall time is not used.
- Binary: the `speed` example built by `bench/perf/run.sh` (it does not link the server), run
  after `scripts/build-binary.sh` for the static musl binary. Three complete passes; the table
  uses the per-case median of each metric. Instruction counts agreed between passes within 0.02 %.
- Machine: load average 3 to 4 during the passes (instructions are not affected by load).
- The glibc build, measured separately in `ALLOCATOR.md`, gives an extra 1.29 to 1.33 times HTTP
  throughput over the static musl binary in the allocator comparison and 1.42 to 1.55 times in the glibc decision run. That is not part of this table.

Command: `python3 bench/perf/check.py bench/perf/baseline-c05ade5.json target/perf-candidate.json --target-ratio 0.85`
(no case exceeds the 3 % regression limit; the target-ratio lines list the cases above 0.85).

## Results (ratio to baseline, lower is better)

| case | instructions | peak_anon_kib | peak_kib (info) | at or under 0.85 |
|---|---|---|---|---|
| invoice-30 | 0.909 | 0.263 | 0.410 | peak_anon_kib |
| invoice-330 | 0.899 | 0.442 | 0.474 | peak_anon_kib |
| invoice-1650 | 0.897 | 0.657 | 0.617 | peak_anon_kib |
| invoice-6600 | 0.894 | 0.728 | 0.709 | peak_anon_kib |
| report-12 | 0.943 | 0.250 | 0.416 | peak_anon_kib |
| report-240 | 0.929 | 0.381 | 0.445 | peak_anon_kib |
| html-invoice-1 | 0.779 | 0.257 | 0.436 | both |
| html-invoice-100 | 0.712 | 0.497 | 0.510 | both |
| html-invoice-500 | 0.706 | 0.734 | 0.670 | both |
| html-invoice-8000 | 0.574 | 0.862 | 0.851 | instructions (peak_anon_kib 0.862 misses) |
| invoice-logo-png | 0.601 | 0.363 | 0.460 | both |

Cases above 0.85 on a gated metric: the instructions of all six native cases (invoice-30 to
invoice-6600, report-12, report-240) and the peak_anon_kib of html-invoice-8000.

## Which task moved which cases

Taken from the commit bodies of `git log aa4844a..HEAD`. HTML cases: the user-agent sheet is parsed
once per thread and repeated inline SVGs rasterise once (34051ad), the compiled tree is built by
move (f99f76b), and decoded images are cached across documents (afde13b), which is most of the
instruction drop of invoice-logo-png (to about 0.60) and, with the other two, of the HTML
cases (0.57 to 0.78). Native cases: one copy of text and broken lines (9445e3a) gave 1.2 to 2 % of
instructions and up to 1.7 % of peak_anon_kib; caching the scans behind window planning (16dfb23)
and numbering pages without laying them out again (357827f) cut layout work on long documents;
reusing the glyph buffer when painting (505db86) and HarfRust shapers and buffers across runs
(ab4009c, about 0.6 % on invoices) are small. Memory: loading built-in fonts from static data one
face at a time (8c3357c) and releasing the request tree once the layout tree exists (44a6e98) are
the main drops of peak_anon_kib, taking small and medium cases to 0.25 to 0.5 of baseline; the
large cases keep most of their memory because the output and layout tree dominate. Server and
worker (not exercised by the `speed` example): the global allocator, PDF compression level and
taffy features were measured and left as they were or trimmed by 16 KiB of binary (1a9a449,
920f524, e299605); frame writes and reads, request id and header handling, the engine probe and
worker recycling above 96 MiB resident (66b4839, ef369f0, ba82981, 6acd954) show no change in
this table and their own figures are in their commit bodies. b4648b6 only measures the plan
charge and limits which shaping buffers a thread keeps.

## What remains for plan 03

The text-heavy native cases stay near 1.0 (report-12 0.943, report-240 0.929, invoice-30 0.909 on
instructions). `PROFILE-c05ade5.md` puts 72.7 % of report-240 in glyph emission, which is krilla's
per-glyph path (`Surface::draw_glyphs` and the font subsetting behind it), not code in this
repository, and shaping is 1.8 %. Deflate is 4 to 21 % of a render and lives in krilla at a fixed
level 6; `COMPRESSION.md` shows that turning content-stream compression off saves 4 to 14 % of
instructions but fails the size and memory rules, and that no other level can be chosen without a
patched krilla. Further gains there need changes in or around krilla (emitting glyph runs
differently, or a different content-stream path), which plan 03 has to decide on. html-invoice-8000
peak_anon_kib (0.862) is dominated by the output and the compiled and layout trees at that size.
