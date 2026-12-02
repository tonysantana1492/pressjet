# Performance harness

Every optimisation is checked against `baseline-c05ade5.json`: no case may execute more
instructions or use more memory than the baseline by more than 3 %, and the cases an optimisation
targets must reach its target ratio.

## Why instructions, not wall time

On the development machine (i7-1265U with other containers and the desktop running) the wall time of
the same case varied by 140 % to 390 % between passes (invoice-1650: 60 to 181 ms), even pinned to one
core with a warm-up. A 3 % wall-time gate cannot work there. Retired user-space instructions per
render are deterministic: two complete passes agreed within 0.21 % on every case. So `check.py`
gates `instructions` and `peak_kib`; `median_ms` and `cpu_ms` are recorded and printed as `info`
and never fail the check. Instructions measure work, not cache or memory behaviour, so an
optimisation that only improves locality is judged by a quiet-machine timing run (below).

## Commands

```bash
bench/perf/run.sh out.json            # build `speed`, run every case, write out.json
python3 bench/perf/check.py bench/perf/baseline-c05ade5.json out.json
python3 bench/perf/check.py bench/perf/baseline-c05ade5.json out.json --target-ratio 0.6
python3 bench/perf/test_check.py      # the checker's tests
```

`run.sh` builds the `speed` example in the dev image (`pressjet-dev:1.100`, see `CONTRIBUTING.md`)
and runs each case in its own container pinned to one P-core (`PERF_CPU`, default 2; CPUs 0 and 2
are on different physical cores of the i7-1265U, and CPU 2 is the less used by the desktop) with
`--only <case> --json`, 15 runs each (`PERF_RUNS`). Each case is its own process so `peak_kib` is
per case. Each case runs twice under `perf stat -e cpu_core/instructions/u` (the hybrid CPU needs the
`cpu_core` PMU; the container runs as root with `--cap-add PERFMON`): once with `--runs 15` and once
with `--runs 0` (setup, two warm-up renders, page count, nothing timed). `instructions` is the
difference divided by 15. A busy machine (load above 1.0) only prints a warning.

### Informational quiet-machine timing

To compare wall time, close other work, check `uptime` shows a load near 0, run
`bench/perf/run.sh a.json` before and after the change on the same machine in the same session,
repeat three times and compare the smallest `median_ms` per case (noise only adds time).
`check.py` prints the ratios as `info`; they never fail the check.

## Cases

`invoice-30|330|1650|6600` and `report-12|240` are native layout requests (the invoice repeats its
header on every page). `html-invoice-1|100|500|8000` are HTML tables compiled with `pressjet_html`
and rendered in the timed region (compile plus render, as the CLI does). `invoice-logo-png` is a
30-row HTML invoice with a 200x80 PNG logo as a `data:` URI.

## What is measured

- `instructions`: retired user-space instructions per render (see above). The gate.
- `median_ms`, `min_ms`: wall time of one render (after 2 warm-up renders). Counting the pages of the
  output is outside the timed region. Informational.
- `cpu_ms`: mean on-CPU time of the timed thread per run, from `/proc/thread-self/schedstat`.
- `peak_kib`: the process `VmHWM` read after the timed runs and before the single page count. Only
  the selected case's input is built, so it covers the binary and fonts (about 22 MB floor, the
  `--runs 0` peak), the case input, compile, render and the warm-up runs. It jitters by up to about
  1.7 % between processes on small cases (allocator and page-cache effects), inside the 3 % gate. It does not include the lopdf load used to count pages.
- `check.py` fails when `instructions` or `peak_kib` of any case is above `--max-ratio` (default
  1.03) times the baseline, or a baseline case is missing; `--target-ratio R` also fails every one
  of those metrics above `R`, one line per missed case and metric.

## The baseline

`baseline-c05ade5.json` describes the engine of `release/beta-8` (`c05ade5`). The engine and HTML
crates have not changed between `c05ade5` and the commit that recorded it (only the server, docs
and bench), so the current tree's engine is the same code. It was measured on an Intel i7-1265U, one P-core
(CPU 2). `instructions` and `peak_kib` are the minimum of two complete passes, which agreed within
0.21 %; `median_ms`, `min_ms` and `cpu_ms` are the per-case minimum over 8 passes on a busy machine
and are only indicative. Re-record with `bench/perf/run.sh bench/perf/baseline-c05ade5.json`.
