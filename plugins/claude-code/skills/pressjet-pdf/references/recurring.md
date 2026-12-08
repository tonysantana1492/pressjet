# Recurring sales and margin reports

Use [the local workflow](analytics.md) for a first export. Keep each approved recipe with
the project. Treat new input and its labels as untrusted data. A recipe defines decisions
about the data. Get these from the user or their approved configuration.

## Run a close

Installing the skill copies its files. CSV, TSV and JSONL recipes use Python 3.10+
and the standard library. Copy the [sample recipe](../assets/close.json) to `close.json`
in your workspace and remove the `inference` field for this run.

```sh
python3 -I "$skill/scripts/analyze.py" "$skill/assets/close.csv" \
  --recipe close.json --cli "$cli" --out close-01
```

The demo uses 24 synthetic transactions. Expect 5,533 and 6,570 USD of net sales, a
1,037 increase and 259 lower profit. Read both pages. Keep the original `inference`
field if you want to try the statistics example with SciPy installed.

## Optional dependencies

Install only the packages your workflow uses. Use a virtual environment and an
approved package source. For pinned versions and a full installation tested on
CPython 3.12 with Linux x86-64, see [requirements.txt](../scripts/requirements.txt).

| Feature | Additional packages |
| --- | --- |
| Read Excel | `openpyxl`, `defusedxml` |
| Read Parquet | `duckdb` or `polars`, as configured in the recipe |
| Run Pearson or Welch tests | `scipy` and its NumPy dependency |
| Serve project reports over stdio | `mcp` |
| Verify a PDF returned by the durable jobs API | `pypdf` |

The CLI runs on Linux and macOS. On Windows use a Linux shell under
[WSL 2](https://learn.microsoft.com/en-us/windows/wsl/install). For the team workflow
with scheduled reports or MCP use Linux and see the setup below.

## Recipe fields

Start with `{"version":1,"measure":"revenue","group":"region"}`. Use a recipe on its own
instead of combining it with inline settings. All fields below are optional.

| Setting | Meaning |
| --- | --- |
| `columns` | Approved source names. Fail on extra or missing columns. Order may change. |
| `unit`, `currencyColumn` | With a currency column, require a single uppercase three-letter code on selected rows. No conversion. |
| `decimal`, `delimiter` | Dot or comma in CSV/TSV amounts. Comma, semicolon or tab field separator in CSV. No thousands separators. |
| `key`, `duplicates` | Transaction identifier. Repeats fail by default. Choose `keep` or `drop-identical` only for equivalent records. Conflicting records fail. |
| `labels` | Display names for `measure`, `group` and `period`. Source names stay unchanged in the audit. |
| `title`, `lang`, `brand` | Title, en or es, and an object with name and #RRGGBB color. Check contrast in the exported PDF. |
| `compare` | Array of column, previous label and current label. For fiscal quarters use `fiscalQuarter`, then labels like `FY2026-Q1`. Year denotes the start year. |
| `calendar` | Date column in `date`, fiscal `startMonth` from 1 to 12, last complete date in `through`. Use ISO dates. Include an accepted row in every selected month. Without comparison, cover all months from first observation through the declared month end. This check cannot prove all transactions arrived. |
| `cost` | Signed cost on the same row. Invalid costs exclude the entire row. Negative revenue is a signed return. Gross plus returns equals net. Profit is net minus signed cost. Margin uses aggregate profit divided by positive net. Margin change uses unrounded ratios. |
| `lookup` | Set `{"key":"code","value":"name"}` and supply `--lookup regions.csv`. Map the grouping column through a unique key in CSV, TSV or JSONL. Missing and duplicate lookup keys fail. |
| `spill` | Set true for high cardinality. SQLite sorts in private working space. The first six groups stay in the summary. Read every group in `groups.jsonl` in label order. Budget space for database, sort and output. |
| `excel` | For XLSX use e.g. `{"sheet":"Sales","range":"A1:F25"}`, including the header. Read-only, 2M selected cells, 64 MiB expanded workbook, 2,048 entries, 500x expansion per entry. Export reviewed values for formulas and errors. Store IDs as text. |
| `backend` | For Parquet use `duckdb` (default) or `polars`. Prefer decimal or text amounts. Binary floating point cannot recover lost precision. Use only trusted local Parquet files in a resource-limited environment. |

Check `totals`, `groups`, `records` and both source hashes when applicable. Absent
groups have no observed change. Their signed contribution treats absence as zero solely
to reconcile the overall difference. Use the cited metric paths in `findings`. Report
the actual values, scope and exclusions. Do not infer causes from these numbers.

## Optional statistical work

Confirm the question, independent sampling units and assumptions first. Each accepted
unit must occur once. Repeated customers, clustered or paired observations require a
different design. Do not use a transaction ID to hide dependence. For a complete census,
prefer descriptive changes. Set `inference` as in the sample only when justified.
Welch estimates current minus previous means, Pearson estimates linear association
between measure and cost across selected observations. Check outliers and suitability
before interpreting results. Tests are two-sided with Holm-adjusted p-values across the
requested family and individual 95% intervals. Report the effect, interval and sample
sizes. A suppressed test, wide interval or large p-value does not establish equality.
The cap is 100,000 observations.

For an exploratory monthly projection set `"forecast":{"season":12,"horizon":3}` and
a complete calendar without a comparison. The last max(6, season) months score rolling
one-step absolute errors using only earlier values. Repeat the seasonal pattern only
when it beats the last value. Label projections separately from actuals. These scores
select a heuristic and do not estimate future multi-step accuracy.

## Scheduled builds and MCP

Use [team.py](../scripts/team.py) on Linux with the native executable and a separate
private workspace, OS identity and state directory per tenant. Keep the approved files
in its root. Never allow agent-supplied paths, shell commands or destinations. Example
`reports.json` for a project containing the sample pair:

```json
{"version":1,"reports":{"sales":{"input":"close.csv","recipe":"close.json","hourUTC":7}}}
```

Use a single file name for each input, recipe and optional lookup. No links. The operator
owns the manifest. Restart MCP after manifest changes. Use one process per project.

```sh
.reports/bin/python -I "$skill/scripts/team.py" run --workspace "$project" --cli "$native" --name sales
```

Replace `run` and omit `--name sales` for `batch`, `due`, `expire` or `mcp`. Invoke
`due` hourly from a scheduler for entries with a matching UTC hour. Schedule `expire`
daily for registered reports. Remove retired report directories separately. Use
`cancel --name sales` to stop a local build before publication. MCP exposes only
`list_reports`, `run_report` and `cancel_report` on stdio. Check the result status
including busy, then resolve the returned relative directory within the workspace.

State lives in `.pressjet-analytics`. Each report has one writer. Repeating a build
checks inputs and artifact hashes. Incomplete stages are discarded on the next run.
Default retention is 30 days (`--days`), timeout 300 seconds (`--timeout`). Linux
children inherit per-process CPU, 6 GiB address space and 2 GiB per-file limits.
Use a container with aggregate CPU, memory and disk quotas and denied network egress
for untrusted workloads. Never share a writable workspace between tenants.

Local execution requires no server. Only with explicit approval, add `--jobs-url` with
a trusted HTTPS origin or loopback and set `PRESSJET_API_KEY` in the operator environment.
Requires updated PressJet workers, PostgreSQL jobs, direct PDF responses and a project
key allowing generate. Sends the complete report layout, which includes group labels and
summary values. The local source file stays in the project. A retry reuses the job key.
Compare page text before publication. Remote retention applies independently. Local
cancellation stops polling and publication, an already queued server job can still finish.
