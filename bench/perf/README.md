# Performance harness

Every optimisation is checked against `baseline-c05ade5.json`: no case may be slower or use more
memory than the baseline by more than 3 %, and the cases an optimisation targets must reach its
target ratio.

## Commands

```bash
bench/perf/run.sh out.json            # build `speed`, run every case, write out.json
bench/perf/run.sh out.json --force    # run although the 1-minute load average is above 1.0
python3 bench/perf/check.py bench/perf/baseline-c05ade5.json out.json
python3 bench/perf/check.py bench/perf/baseline-c05ade5.json out.json --target-ratio 0.6
python3 bench/perf/test_check.py      # the checker's tests
```

`run.sh` builds the `speed` example in the dev image (`pressjet-dev:1.100`, see `CONTRIBUTING.md`)
and runs each case in its own container pinned to one P-core (`PERF_CPU`, default 2; CPUs 0 and 2
are on different physical cores of the i7-1265U) with `--only <case> --json`, 15 runs each
(`PERF_RUNS`). Each case is its own process so `peak_kib` is per case.

## Cases

`invoice-30|330|1650|6600` and `report-12|240` are native layout requests (the invoice repeats its
header on every page). `html-invoice-1|100|500|8000` are HTML tables compiled with `pressjet_html`
and rendered in the timed region (compile plus render, as the CLI does). `invoice-logo-png` is a
30-row HTML invoice with a 200x80 PNG logo as a `data:` URI.

## What is measured

- `median_ms`, `min_ms`: wall time of one render (after a warm-up of at least 400 ms and 2 runs, so
  the core has left its idle clock). Counting the pages of the output is outside the timed region.
- `cpu_ms`: mean on-CPU time of the timed thread per run, from `/proc/thread-self/schedstat`.
- `peak_kib`: the process `VmHWM` read after the timed runs and before the single page count. It
  includes the binary and fonts (about 85 MB for small cases), the case input, compile, render and
  the warm-up runs. It does not include the lopdf load used to count pages.
- `check.py` fails when `median_ms`, `cpu_ms` or `peak_kib` of any case is above `--max-ratio`
  (default 1.03) times the baseline, or a baseline case is missing; `--target-ratio R` also fails
  every metric above `R`, one line per missed case and metric.

## The baseline

`baseline-c05ade5.json` describes the engine of `release/beta-8` (`c05ade5`). The engine and HTML
crates have not changed between `c05ade5` and the commit that recorded it (only the server, docs
and bench), so the current tree's engine is the same code. It was measured on an Intel i7-1265U,
one P-core (CPU 2), while other containers ran on the machine (1-minute load average between 3
and 8). Because of that noise the passes did not agree within 3 %; the file holds, per case, the
smallest `median_ms`, `min_ms`, `cpu_ms` and `peak_kib` seen over 8 complete passes (the noise only
adds time). The best passes agree within 3 % on most cases but not all, so treat a baseline of
this kind as a floor: a candidate is compared with the quietest moment of the baseline. Re-record on a quiet machine when possible:
`bench/perf/run.sh bench/perf/baseline-c05ade5.json` (without `--force`).

Compare candidate and baseline on the same machine and ideally the same session; sub-3 % claims
need a quiet machine, and a failing check on a noisy run should be repeated before it is believed.
