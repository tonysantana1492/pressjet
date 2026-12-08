# Validation of recurring PressJet reports

Run all commands from the repository root. The [plan](analytics-plan.md) defines the
release gates. The [recipe reference](../skills/pressjet-pdf/references/recurring.md)
covers installation and supported calculations. This is a local engineering evaluation
on a shared Linux x86-64 laptop with an Intel Core i7-1265U. The system was also running
builds during parts of the test. Latencies will vary. Each benchmark launches new
processes with ordinary OS page caching. No disk cache was flushed.

## Reconciliation and memory

[analytics.py](../bench/agents/analytics.py) builds a deterministic ten-column CSV,
cycles through 100 regions, generates signed cents and omits the amount every 97th row.
It compares every group to independent integer sums and checks accepted counts. Times
include CPython 3.14.4 startup, hashing, analysis and writing summary and layout JSON.
They exclude data generation and PDF rendering. RSS is the analyzer child high-water
mark. Median and nearest-rank p95 use 30 trials except the single stress observation.

| Rows | Bytes | Median seconds | p95 seconds | Max MiB |
| ---: | ---: | ---: | ---: | ---: |
| 12,003 | 490,911 | 0.083 | 0.093 | 26.93 |
| 100,000 | 4,170,891 | 0.331 | 0.626 | 26.86 |
| 500,000 | 21,298,646 | 1.838 | 2.323 | 27.13 |
| 1,000,000 | 42,708,338 | 3.687 | 6.244 | 27.10 |
| 10,000,000 | 437,082,864 | 113.265 once | — | 27.13 |

All 121 runs reconciled. Peak RSS grew 0.9% from 100k to 1M. This meets the 128 MiB and
25% growth targets for the fixed-group analyzer. Excel, statistical libraries and
Parquet have their own memory costs. Each output line records SHA-256 and environment.

```sh
for size in 12003 100000 500000 1000000
do
  for trial in $(seq 1 30)
  do
    python3 bench/agents/analytics.py "$size"
  done
done
python3 bench/agents/analytics.py 10000000
```

## Joins and many groups

Run `python bench/agents/readers.py --repeat 30` with the optional CPython 3.12
environment. The same 100,000 rows join to 20,000 labels. Each path uses the same
SQLite index, disk sort, decimal reconciliation and JSONL export. The harness checks
each group against integer cents and rejects missing or repeated groups. All 90 runs
matched. The cumulative child RSS statistic is a high-water mark across readers and
cannot establish a separate memory advantage for any engine.

| Reader | Input bytes excluding lookup | Median seconds | p95 seconds |
| --- | ---: | ---: | ---: |
| CSV | 4,633,517 | 1.882 | 3.935 |
| DuckDB 2.0.1 | 203,817 | 2.824 | 3.943 |
| Polars 2.2.0 | 203,817 | 2.191 | 4.083 |

Use spill to exceed the 10,000-group in-memory guard. Parquet saves about 95.6% of
source bytes on this repetitive fixture and avoids a conversion for existing Parquet
users. Keep both readers optional. Neither improved median analysis time over CSV here.

## Time to a checked artifact

Run `python bench/agents/close.py /absolute/path/to/pressjet` with the optional environment.
The 24-row sample includes SciPy tests and a chart. Each trial uses a fresh process.
The first team invocation has an empty artifact cache and the second has the same source
and recipe. Independent PDF readback uses pypdf. Each phase is timed separately and the
last two rows are full invocations. Use the native 0.1.0-beta.10 binary for this local test.

| Component | Median ms | p95 ms |
| --- | ---: | ---: |
| Python startup alone | 19.24 | 33.97 |
| Analysis including interpreter and layout JSON | 1,184.05 | 2,233.96 |
| Layout check | 11.26 | 20.11 |
| Render with text readback | 22.01 | 39.38 |
| Independent extraction and checks | 24.72 | 52.26 |
| Team build with empty cache | 1,420.47 | 2,530.58 |
| Team build with validated cache hit | 211.43 | 329.27 |

The median paired time reduction for 30 identical reruns was 85.3%. Changing a source
cell or recipe forces a rebuild. These timings exclude human review.

## Correctness and recovery

Run `python scripts/check-analytics-advanced.py skills/pressjet-pdf ./pressjet` on
Linux with a native binary built from this branch. Supply a disposable local
`PRESSJET_JOBS_DATABASE_URL` to include the PostgreSQL checks. CI supplies one.
The test independently derives Pearson and Welch reference values with stdlib
sample moments, Simpson integration of Student's t density and Fisher intervals.
Tolerance is 1e-8 absolute or 1e-9 relative. Forecasts are rolling baseline comparisons.
The synthetic close has two A4 pages. Check both rasterized pages and extracted totals.
It contains no real customer data.

The test also rejects formula cells, conflicting transactions, missing coverage,
mixed currencies and join fan-out. It exercises MCP over stdio, repeated builds,
damaged artifacts, interrupted staging, contention, timeout, cancellation, symlinks,
separate project roots, retention, job replay and key permissions. Remote publication
requires direct PDF downloads. Test redirects and alternative stores separately before
expanding support.

## Source-only refresh

Run `python bench/agents/refresh.py /path/to/quarto /path/to/pressjet` with Quarto
1.11.9 and a Python Jupyter kernel in the environment. The same source changes from
10.21 to 24.08 on build three. Both paths returned 10.21 on builds one and two.
PressJet reused its checked artifact on build two and recomputed 24.08 on build three.
The Quarto project with [freeze auto](https://quarto.org/docs/projects/code-execution.html)
still showed 10.21 on build three. An explicit Quarto document render produced 24.08.
This demonstrates a freshness advantage over that project setting. It compares
the computed value across HTML and PDF, without drawing conclusions about speed or
other Quarto configurations.

## Pilot and commercial evidence

The [CSV Insight Report listing](https://www.agensi.io/skills/csv-insight-report)
describes a broader analysis pipeline. The [Data Insight Report listing](https://www.agensi.io/skills/data-insight-report-csv-excel-analyzer)
also describes a different workflow. No licensed head-to-head results, order counts,
blind PDF comparisons with Power BI or Tableau, or customer timings are included.
Do not compare unrelated runtimes as speedups.

With permission, enroll five teams. Use the same scope and source snapshot for
both methods, alternate method order and time from receiving the export to reviewer
approval. Count manual corrections. Give each team the same introduction for close
one and record any help on close two. Keep anonymous records locally with this header.

```csv
team,close,baseline_minutes,pressjet_minutes,corrections,independent,reconciled,isolation_ok
```

Use a pseudonym, close 1 or 2, positive minutes, nonnegative integer corrections and
yes/no for each remaining field. Run `python3 bench/agents/pilot.py pilot.csv`.
Require all ten closes to reconcile with no disclosures. Require at least four
independent second closes and a median paired time reduction of at least 30% on
the second close. Collect paid orders separately. A cache hit is not an approval.
