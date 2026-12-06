# Agents making PDFs, with and without Pressjet

This benchmark answers one question: when an AI coding agent is asked for a PDF, what does it
cost, and is the PDF correct, with the agent as it comes and with the agent given Pressjet?

The [72-session replication](results/2026-11-28-matched/README.md) archives the task inputs,
independent checks, provider counters and generated PDFs. The [guided follow-up](results/2026-11-28-guided/README.md)
measures dispatch exports when the app supplies its installed template command.

The original study below used the native binary and project skill. The replication also makes
the template CLI available in the Pressjet condition. Its public event logs retain usage and
tool types, and omit conversation contents, local paths and account identifiers.

## Measuring template authoring

[Live model trials](template-trials/README.md) compare literal native JSON, a new template, SDK
code, and selecting an existing layout. A second task asks the model for original paragraphs.
[Scaling benchmarks](tokens/README.md) count both sides of each model payload and verify PDF
bytes, physical pages, text order and timings for documents of 1 to 200 pages.

## What is compared

| | Alone | With Pressjet |
| --- | --- | --- |
| Agent, model, prompt | the same | the same |
| Task files | the same | the same |
| Machine, installed PDF libraries | the same | the same |
| [Agent Skill](../../skills/pressjet-pdf/SKILL.md) in the project's skill folder | no | yes |
| `pressjet` binary on `PATH` | no | yes |

The prompt never mentions Pressjet. In the Pressjet arm the agent finds the skill the way it finds
any skill, and decides for itself whether to use it; the share of runs that did is reported.

The prompt, for every run:

> Read TASK.md in the current directory and produce the PDF it asks for, saved as out.pdf in this
> directory. Work only inside this directory. Meet every requirement, check your result, and when
> out.pdf is final reply with one line saying it is done.

## Tasks

Each task is a folder in [tasks](tasks) with a `TASK.md` the agent reads, its data, and a
`checks.json` the agent never sees.

| Task | The document | What makes it hard |
| --- | --- | --- |
| [invoice](tasks/invoice/TASK.md) | An A4 invoice with 140 line items | A table that spans pages: repeated header, rows kept whole, totals kept together, `Page X of Y` |
| [report](tasks/report/TASK.md) | A Letter report: title, four figure cards, six sections, a 14-row table | Mixed layout, headings that must not end a page, a header from page 2 on |
| [datasheet](tasks/datasheet/TASK.md) | A one-page A4 data sheet with three tables | Symbols (±, ≤, µ, Ω, ², ₂, →, ⌀, τ) and names in Greek, Cyrillic, Polish, Turkish and Danish, all as real text |
| [contract](tasks/contract/TASK.md) | A Letter contract with 14 clauses and a signature block | Long justified text, headings kept with their clause, a two-column block that must not split |

The replication adds [one dispatch slip](tasks/dispatch-1/TASK.md) and [200 slips](tasks/dispatch-200/TASK.md).
Their seven checks cover readability, page count, exact selectable text on each page, A4 portrait
dimensions, PDF title, text inside the page and word overlap. The measured dispatch outcome does
not test the exact font size or inset. The four general tasks retain their original checks.

The four original tasks were written before any agent ran, and are not changed after seeing results. Writing
them exposed one gap, closed before the first run: the data sheet contains `⌀` (U+2300), which
the embedded fonts did not have, so a symbol font (DejaVu Sans) was added to the engine as a
fallback. No task uses CJK or emoji, which the bundled fonts do not cover; a task that
did would fail in the Pressjet arm.

[reference/build.py](reference/build.py) builds a Pressjet document for each task, to show that
the tasks can be met and that the checks pass on a correct file.

## How a PDF is judged

[verify.py](verify.py) reads the PDF with poppler (`pdfinfo`, `pdftotext`) and nothing else. It
does not use Pressjet, so the comparison is not judged by one of its contestants. Each check is a
statement about the file that is true or false: the page count is in range, every required string
is present as text, each SKU appears once, the page numbers are right, three totals share a page,
a heading does not end a page, no word is cut off at a page edge, no two words are printed on top
of each other. The table at the top of `verify.py` defines each one.

A run is **correct** when its PDF passes every check of its task. Checks do not judge taste: a
correct PDF can still be plain. Look at the PDFs.

Known limits of the checks:

- Text comparison ignores whitespace, because poppler rebuilds spaces from the gaps between glyphs.
- Alignment (right-aligned numbers, justified text, bold headings, centered titles) is asked for
  in the tasks but not checked.
- `no_overlap` compares word boxes with a quarter of the line height trimmed from top and bottom,
  so tight leading is not reported as overlap.

## What is measured

| Measure | Claude Code | Codex |
| --- | --- | --- |
| Output tokens | `usage.output_tokens` of the result event | sum of `output_tokens` over `turn.completed` events |
| Input tokens | `input_tokens` + `cache_creation_input_tokens` + `cache_read_input_tokens` | sum of `input_tokens` (which includes cached ones) |
| Cached input tokens | `cache_read_input_tokens` | sum of `cached_input_tokens` |
| Cost | `total_cost_usd` as the agent reports it | not reported by the agent |
| Tool calls | `tool_use` blocks | completed items other than messages and reasoning |
| Time | wall clock of the whole process | the same |

Input tokens count every token the model read in every turn, so a run with more turns re-reads its
context more times. The token counts measure work processed. Cache reads, cache writes and output
can have different rates. Claude's USD figure is the CLI's estimate for the session.

## Running it

```bash
scripts/build-binary.sh
python3 bench/agents/run.py --name my-run --agents codex claude --repetitions 3
python3 bench/agents/report.py my-run
```

The agents must be installed and signed in (`claude auth login`, `codex login`). They run with
your account, on your machine, and each run costs what a short coding session costs.

| Agent | Started as |
| --- | --- |
| Claude Code | `claude -p <prompt> --model <model> --setting-sources project --strict-mcp-config --output-format stream-json --verbose --no-session-persistence --permission-mode bypassPermissions` |
| Codex | `codex exec --json --ephemeral --skip-git-repo-check --ignore-user-config -s workspace-write [-m <model>] <prompt>` |

Add `--libraries <folder>` and `--resume` as needed; `run.py --help` lists every option.

Each run gets a fresh folder outside any repository and an environment with only `HOME`, `USER`,
`PATH`, `LANG` and `TERM`. `--setting-sources project` keeps the user's own Claude Code plugins,
skills and memory out of the run. Codex keeps the plugins installed for the user; they are the
same in both arms.

`--libraries <folder>` puts a folder of Python packages on `PYTHONPATH` in both arms, to give the
agent the PDF libraries a developer machine would have. The published runs used the packages in
[requirements.txt](requirements.txt): ReportLab, fpdf2, WeasyPrint and pypdf with their
dependencies, installed with `pip install --target`.

## Results

Results are in `results/<name>/`, one folder per run:
`runs/<agent>/<arm>/<task>/<n>/` with `run.json`, `out.pdf`, `transcript.jsonl.gz` and `work/`.
A transcript is edited in three ways only: the paths of the machine are replaced, UUIDs are zeroed,
and the output of a command that printed a skill installed on the machine (not part of this
repository) is omitted.

New studies keep their run files outside Git. The harness records the source commit, Python
version and invocation arguments in `invocations.jsonl`. Keep the reviewed summary, model and
tool versions, checksum and artifact link alongside the study. To package a completed study:

```sh
study=bench/agents/results/my-run
python3 bench/agents/report.py my-run --csv > "$study/summary.csv"
tar -C "$study" -czf "$study/evidence.tar.gz" runs invocations.jsonl
(cd "$study" && sha256sum evidence.tar.gz > SHA256SUMS)
```

Review the evidence for private content before attaching it to the benchmark release. Retain
the asset for as long as its measurements are cited. The original checked-in studies remain
available for offline reproduction.

The latest tables are in the [phase 2 study](results/2026-11-29-phase2/README.md).
