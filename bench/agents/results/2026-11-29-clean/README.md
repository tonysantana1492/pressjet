# Clean replication with the short skill, 29 November 2026

This study repeats the four general tasks (invoice, report, data sheet, contract) after three
changes to Pressjet:

- the Agent Skill shrank: reading it adds about 1,650 tokens to Claude Code's context instead of
  about 3,600 (measured in the session transcripts), and it sends the agent to
  `pressjet guide <topic>` for details;
- `pressjet render build.py` runs the agent's script and renders what it prints;
- a clean render lists the first and last line of each page, and `--text` prints every line.

It also removes the confounder of the 28 November study: Codex ran with a home that held only its
login (`--clean-home`), so no skill installed on this machine was visible to it. Claude Code ran
with project settings only, as before.

## Results

Means per assigned attempt, five repetitions of each task in each condition. Total input includes
cache reads; fresh input excludes them. USD is Claude Code's own estimate; Codex reports none.

| Agent | Workflow | PDFs passing | Total input | Fresh input | Output | Time | USD |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Claude Code | Default | 20/20 | 130,890 | 12,414 | 2,563 | 20.2 s | $0.0871 |
| Claude Code | Pressjet | 20/20 | 108,652 | 13,587 | 1,810 | 15.2 s | $0.0819 |
| Codex | Default | 20/20 | 147,914 | 10,147 | 2,172 | 54.9 s | — |
| Codex | Pressjet | 20/20 | 87,704 | 10,526 | 1,127 | 31.7 s | — |

With Pressjet, **Claude Code used 17.0% less total input, 29.4% less output, 24.6% less time and
an estimated 6.0% less money. Codex used 40.7% less total input, 48.1% less output and 42.2% less
time.** Fresh input rose 9.5% for Claude Code and 3.7% for Codex: the savings come from fewer and
shorter turns re-reading a cached context.

| Task | Claude Code input | Claude Code output | Claude Code USD | Codex input | Codex output |
| --- | ---: | ---: | ---: | ---: | ---: |
| Invoice | −29% | −45% | −17% | −43% | −56% |
| Report | **+17%** | −7% | **+10%** | −20% | −38% |
| Data sheet | −28% | −39% | −12% | −50% | −53% |
| Contract | −32% | −34% | −7% | −47% | −43% |

## The report task

The report asks for a header on every page after the first. Pressjet's format has no way to say
"from page 2 on", and neither the skill nor the guide gives a recipe. All five Claude Code report
sessions tried a property that did not exist at the time (`minPresenceAhead`, `hideOnFirstPage`, `render`),
searched the guide, and finally split the document into two page templates, guessing how much
content fits on the first. That costs two or three turns. A first-page condition for fixed
nodes was added afterwards as `hideOnFirstPage`; see the [phase 2 study](../2026-11-29-phase2/README.md).

## Method

```bash
python3 bench/agents/run.py --name 2026-11-29-clean --agents codex claude \
  --tasks invoice report datasheet contract --repetitions 5 --jobs 2 --timeout 480 \
  --matched --clean-home --claude-model claude-sonnet-5-5 --codex-model gpt-6.1-terra \
  --libraries "$PWD/bench/agents/.pylibs"
```

Claude Code 2.1.310 with `claude-sonnet-5-5` and Codex CLI 0.164.0 with `gpt-6.1-terra`, on the
same host as the 28 November study, two sessions at a time. The first pass gave `--libraries` as
a relative path; bubblewrap, which only the Claude Code sessions use, could not find it and those
40 sessions stopped before starting. They were deleted and run again with the absolute path; the
Codex sessions of the first pass are kept. Every session's usage events and PDF are under `runs/`;
`runs.csv` lists them. The PDFs were checked with `verify.py` (poppler), which does not use
Pressjet. Five repetitions per cell on one host is limited evidence for other documents, models
or machines.
