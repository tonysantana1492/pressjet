# Repeatable analytics reports in pressjet-pdf

The first user is an operations lead who receives a new export every month. Measure time
to an approved second report, correction count and the ability to trace a number back to
the input. Keep a single skill. Each reader produces the same aggregate contract so a new
template, renderer or analysis engine can be tested independently.

## What to test against

- [CSV Insight Report](https://www.agensi.io/skills/csv-insight-report) advertises cleaning,
  statistical tests and four export formats. Reconcile the same data before comparing time
  to a checked PDF. Its published compute time has a different scope.
- [Data Insight Report](https://www.agensi.io/skills/data-insight-report-csv-excel-analyzer)
  highlights local calculations. Test repeatability under changed columns and 500k rows.
- [Quarto](https://quarto.org/docs/projects/code-execution.html) supports parameterized builds.
  Change one source cell and check that affected reports refresh.
- [Power BI](https://learn.microsoft.com/en-us/power-bi/paginated-reports/paginated-reports-pagination)
  and [Tableau](https://help.tableau.com/current/pro/desktop/en-us/export.htm) document export
  constraints. Compare the final PDF's page breaks, labels, totals and missing visuals.

## Delivery gates

1. **Local close.** Stream CSV, TSV and JSONL into exact additive totals by group and
   optionally two named periods. Validate shape and resource limits, fingerprint the
   bytes and count exclusions. Feed versioned aggregates into a native document. Require
   reconciliation, usable diagnostics, a checked PDF and safe concurrent output.
2. **Recurring inputs.** Store a recipe with locale, currency, business key, fiscal
   calendar and branding. Add [read-only Excel](https://openpyxl.readthedocs.io/en/stable/optimized.html)
   with sheet and range selection, decompression limits and explicit formula handling.
   Detect schema drift, mixed currencies, incomplete periods and duplicate transactions.
3. **Business metrics.** Reconcile returns, cost and contributions to the change. Compute
   margin from summed profit and revenue on the same population. Bind any generated
   narrative to metric identifiers and reject unsupported claims.
4. **Optional inference.** Require the unit of analysis, sampling design and question.
   Verify effect sizes, intervals and multiple testing against independent fixtures.
   A normality test alone cannot choose between a difference of means and a distribution
   comparison. [Welch](https://docs.scipy.org/doc/scipy/reference/generated/scipy.stats.ttest_ind.html)
   and [Mann–Whitney](https://docs.scipy.org/doc/scipy/reference/generated/scipy.stats.mannwhitneyu.html)
5. **Large workloads.** Compare [DuckDB](https://duckdb.org/docs/stable/guides/performance/how_to_tune_workloads)
   and [Polars](https://docs.pola.rs/user-guide/concepts/streaming/) on Parquet, joins and
   high cardinality. Adopt an optional backend only with exact parity, bounded memory,
   isolated spill space and a measured gain. Evaluate Rust if Python distribution is a barrier.
6. **Teams.** Reuse [durable jobs](../docs/durable-jobs.md) and [MCP](../docs/agents/README.md).
   Scope input references, caches and artifacts to the project. Include data, recipe,
   analyzer, template, fonts and renderer versions in cache keys. Test cancellation,
   crash recovery, idempotent publication, expiry and tenant isolation.

## Evidence required before claiming a lead

Use 12,003, 100k, 500k and 1M records with ten columns and 100 groups, then stress at
10M. Compare to independent integer totals and inspect extracted text and rasterized
pages. Target under 128 MiB peak analyzer RSS and less than 25% growth from 100k to
1M rows. Record environment, input hashes and versions. Separate cold and warm runs,
analysis, layout and rendering. Report median and p95 after 30 repetitions per stable
case. Treat any unexplained discrepancy or cross-project disclosure as a failed run.

Pilot two closes with five willing teams. Target four independent second closes and a
30% median reduction in time to approval with exact totals. Measure actual paid orders
and repeat use separately. Product descriptions and list prices alone cannot establish
demand or comparative performance.
