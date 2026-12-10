# Phase 0: fixtures and scoreboard

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or
> superpowers:executing-plans. Read `README.md` in this folder first.

**Goal:** Every behaviour of phases 1 to 4 has an HTML fixture with a Chromium reference and a
recorded score on `main`, so each later PR is measured and none can regress unseen.

**Architecture:** Only `bench/fidelity` changes: new files in `fixtures/html`, entries in
`corpus.json`, references in `reference/`, records in `golden.json` and
`chromium-baseline.json`. No engine code.

**Tech stack:** HTML, `bench/fidelity/{chromium,golden}.py`, Docker (Gotenberg 9.10.3).

**Spec:** `plans/chromium-parity/README.md`, `bench/fidelity/README.md`.

## Global constraints

- Fixtures use only the bundled fonts (Archivo, Liberation Sans/Serif/Mono, DejaVu Sans regular) and
  embed images as `data:` URIs. No CJK.
- One feature per fixture, one or two A4 pages, `@page { size: A4; margin: 15mm }`.
- Standards mode (`<!doctype html>`) unless the fixture's name says `quirks`.
- Text is distinct per box (`Cell A1`, `Float 2`), so `pdftotext` shows a misplaced box.

## Review focus

- A fixture that Chromium itself renders differently between runs (web fonts, dates): none may
  use `Date`, animation or system fonts — `pdffonts reference/<id>.pdf` lists bundled faces only.
- A fixture so far from today's output that its score hides later regressions: that is expected
  for floats and columns; the score only has to be recorded, not good.
- A fixture that passes today for the wrong reason (falls into one of the three float special
  cases in `build.rs`): each float fixture has at least three floats or text longer than the float.

---

### Task 1: The twelve fixtures

**Files:**
- Create: `bench/fidelity/fixtures/html/<id>.html` for each id below
- Modify: `bench/fidelity/corpus.json` (append `{"id", "kind": "html", "path", "data": null, "chromium": true}`)
- Modify: `bench/fidelity/test_corpus.py` (the fixture count, 34 → 46)

| id | Phase | What it holds |
| --- | --- | --- |
| `line-height-normal` | 1 | Paragraphs at 9, 10.5, 11, 12, 13.5 and 16 px in each bundled family with `line-height: normal`, 20 lines each, so rounding error accumulates visibly |
| `table-quirks-font` | 1 | No doctype; `body { font: italic bold 12px/2 Liberation Serif }` and a table whose cells must come out normal weight, upright, 16 px, normal line height |
| `table-auto-min-max` | 1 | Three `width: auto` tables: one long-word column beside short ones; one that must shrink below max-content; one with `colspan=2` over unequal columns |
| `table-long-cells` | 1 | A 60-row table where every tenth row has a cell of 12 lines, with `thead` and `tfoot`, across three pages |
| `break-hyphen-digit` | 1 | Narrow columns of `E-302`, `12-34`, `A4-size`, `pre-2020`, `well-known` |
| `grid-tracks` | 2 | `grid-template-columns: 120px 1fr auto minmax(80px, 2fr)`, `gap`, an item with `grid-column: 2 / 4` and one with `grid-row: span 2` |
| `grid-areas` | 2 | `grid-template-areas` page layout (header, sidebar, main, footer) with `grid-auto-rows` and an `aspect-ratio: 16 / 9` box |
| `grid-page-break` | 2 | A 3-column grid of 40 cards that runs over two pages |
| `float-wrap` | 3 | A left float and a right float at different heights with a paragraph of 25 lines that wraps both and continues full width below |
| `float-clear` | 3 | Five floats that stack and wrap to a second row, then `clear: left`, `clear: both` and a `display: flow-root` box beside a float |
| `multicol-balance` | 4 | `column-count: 3; column-gap: 24px; column-rule: 1px solid` over six paragraphs and a heading with `break-after: avoid`; a second block with `column-width: 150px` |
| `multicol-page-break` | 4 | A two-column article of three pages with a `column-span: all` heading in the middle |

- [ ] **Step 1:** Write the twelve HTML files to the constraints above.
- [ ] **Step 2:** Append them to `corpus.json` and update the count asserted in `test_corpus.py`.
- [ ] **Step 3:** Run `python3 -m unittest bench/fidelity/test_corpus.py` — expected: `OK`.
- [ ] **Step 4:** Commit: `test(fidelity): fixtures for line metrics, tables, grid, floats and columns`.

### Task 2: References and the record of where main stands

**Files:**
- Create: `bench/fidelity/reference/<id>.pdf` (twelve)
- Modify: `bench/fidelity/golden.json`, `bench/fidelity/chromium-baseline.json`, `bench/fidelity/reference/VERSION.json`

- [ ] **Step 1:** `bench/fidelity/chromium.py reference` — expected: 46 references, `VERSION.json`
      still `"chromium": "156.0.8078.108"`. If the Chromium version changed, stop and report:
      every baseline would move.
- [ ] **Step 2:** `pdffonts` on each new reference lists only bundled faces; fix a fixture that
      pulled a system font.
- [ ] **Step 3:** Open each new reference and check it shows what the table says (a float fixture
      whose text does not wrap in Chromium is a broken fixture).
- [ ] **Step 4:** Build `main`'s binary (`bench/fidelity/golden.py baseline $(git rev-parse --short=7 origin/main)`)
      and record the new fixtures only: `golden.py record <bin>` and `chromium.py record <bin>`.
      `git diff bench/fidelity/golden.json` must show additions only; an existing fixture's hash
      that changes means the binary is not `main`'s.
- [ ] **Step 5:** A fixture the engine refuses today (a hard error, not a bad render) is recorded
      in `corpus.json` with `"chromium": true` and listed in this folder's `SCOREBOARD.md` as
      `refused`; `golden.py record` skips nothing silently — if it cannot record a refusal, add the
      fixture in the phase that makes it render and say so in `SCOREBOARD.md`.
- [ ] **Step 6:** Write `plans/chromium-parity/SCOREBOARD.md`: one row per HTML fixture with
      `pages`, `text`, `tolerant` from `chromium.py score <bin>`, and a `main` column dated today.
      Each phase adds a column.
- [ ] **Step 7:** Gate A and Gate B `check` pass for all 46. Commit:
      `test(fidelity): Chromium references and baselines for the parity fixtures`.
- [ ] **Step 8:** Open the PR (`test/chromium-parity-fixtures`); CI's
      `Visual equivalence and Chromium ratchet` job must pass.
