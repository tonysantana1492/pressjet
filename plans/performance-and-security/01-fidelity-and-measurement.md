# Phase 0: Fidelity Gates and Measurement Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build the gates that prove output looks the same as `c05ade5` and no further from Chromium, and record the performance baseline every later task is checked against.

**Architecture:** A fixture corpus rendered by the `pressjet` CLI; Gate A compares the candidate with the baseline binary's output, PDF bytes first and then visual equivalence (page count, text, word boxes, visible pixel difference at 144 ppi); Gate B compares against Chromium PDFs produced by a pinned Gotenberg image carrying the engine's fonts. Both run in one pinned container so poppler is identical everywhere. Perf numbers come from an extended `speed` example run on one pinned core.

**Tech Stack:** Python 3 (stdlib only, as the existing `bench/` and `scripts/` tools), poppler-utils (`pdftoppm`, `pdftotext`), Docker, Rust example `speed`.

**Spec:** `plans/performance-and-security/00-design.md`

## Global Constraints

- No engine, html or server source changes in this phase except `crates/pressjet-engine/examples/speed.rs`.
- Rasterization is `pdftoppm -r 144` (PPM output).
- **Visually equivalent** means, per fixture against its baseline render: same page count; same `pdftotext` text in the same order; every word box within 0.5 pt; and on every page at most 0.05 % of pixels differ by more than 32 in any channel, with no 16×16 tile in which more than 25 % of pixels differ by more than 32. Antialiasing and sub-pixel rounding stay inside these bounds; a moved line, a changed wrap, a missing border or a different colour does not. These are starting values, calibrated in Task 3.
- Every page that fails a visual check gets a review image `<id>-p<n>-diff.png` (baseline, candidate, differences in red, side by side) in `$FIDELITY_OUT`.
- All tools exit non-zero on failure and print one line per fixture: `id status detail`.
- Python: stdlib only, no pip dependencies; hashes are taken over the raw PPM bytes.
- Chromium references are produced by Gotenberg `9.10.3` (the version pinned in `bench/competitors/compose.yaml`), image pinned by digest, with the fonts from `crates/pressjet-engine/fonts/*.ttf` installed in `/usr/local/share/fonts`.
- Goldens are generated on x86_64 only.

## Review Focus

- A fixture whose page count differs between candidate and golden: report `pages N != M`, never index past the shorter list.
- A fixture the candidate refuses to render (non-zero exit): status `error` with stderr's first line, counted as failure.
- poppler version drift between machines: the tools refuse to run outside the pinned container unless `--allow-host-poppler` is passed, and print the poppler version in the report header.
- A fixture rendering differently across two runs of the same binary (non-determinism): `golden.py record` renders twice and refuses to record when the two differ.
- Chromium reference missing for an HTML fixture: Gate B fails that fixture rather than skipping it.

---

### Task 1: Fidelity corpus

**Files:**
- Create: `bench/fidelity/corpus.json`, `bench/fidelity/build_corpus.py`, `bench/fidelity/fixtures/html/*.html`, `bench/fidelity/README.md`
- Test: `bench/fidelity/test_corpus.py`

**Interfaces:**
- Produces: `corpus.json` = `{"fixtures": [{"id": str, "kind": "json"|"html"|"template", "path": str, "data": str|null, "chromium": bool}]}`; `build_corpus.py <outdir>` materializes generated fixtures and returns the same list with absolute paths via `load(outdir) -> list[dict]`.

Corpus content (ids fixed here):
- `json`: `spec/fixtures/invoice.document.json`, `lease.document.json`, `verified.document.json`, `defects.document.json`; synthetic `invoice-1`, `invoice-100`, `invoice-500`, `invoice-6600`, `report-240` generated with the same shapes as `examples/speed.rs`.
- `template`: `docs/agents/examples/invoice.template.json` with `invoice.data.json`.
- `html` existing (`chromium: true`): the five leases from `bench/leases/build.py` (`notice`, `addendum`, `lease10`, `lease20`, `lease50`), the 80-row table from `bench/leases/invoice_check.py`, `tools/site/features/html.html`, `docs/examples/files/statement.html`, `examples/forms/intake.html`, `experiments/html-invoices/simple.html`.
- `html` new, one feature each, Archivo/Liberation/DejaVu only, A4, `@page` margins set in CSS: `table-auto-widths`, `table-rowspan`, `table-page-break`, `mixed-font-baseline`, `inline-image`, `inline-svg`, `floats`, `margin-boxes`, `lists-nested`, `justify-hyphenate`, `rtl-arabic-hebrew`, `borders-radius-backgrounds`.

- [ ] **Step 1:** Write `test_corpus.py::test_every_fixture_exists_and_ids_are_unique` (asserts each `path` exists after `build_corpus.py`, ids unique, every `html` fixture has `chromium: true`) and `test_generation_is_deterministic` (two builds give identical bytes for generated fixtures).
- [ ] **Step 2:** Run `python3 -m unittest bench/fidelity/test_corpus.py`; expect failure (no corpus).
- [ ] **Step 3:** Implement `build_corpus.py` and write the twelve new HTML fixtures and `corpus.json`.
- [ ] **Step 4:** Run the tests; expect pass.
- [ ] **Step 5:** Commit `Add the rendering fidelity corpus`.

### Task 2: Pinned tool container

**Files:**
- Create: `bench/fidelity/Dockerfile`, `bench/fidelity/run.sh`

**Interfaces:**
- Produces: `bench/fidelity/run.sh <tool.py> [args...]` runs the tool inside the image `pressjet-fidelity` (Debian trixie pinned by digest, `python3`, `poppler-utils`), mounting the repo read-only at `/repo` and `$FIDELITY_OUT` (default `target/fidelity`) read-write.

- [ ] **Step 1:** Write the Dockerfile and `run.sh`; `run.sh` builds the image on first use.
- [ ] **Step 2:** Verify: `bench/fidelity/run.sh -c 'pdftoppm -v'` prints the same version on two invocations; record it in `README.md`.
- [ ] **Step 3:** Commit `Pin the poppler toolchain used by fidelity checks`.

### Task 3: Gate A, same output or same look

**Files:**
- Create: `bench/fidelity/golden.py`, `bench/fidelity/golden.json`
- Test: `bench/fidelity/test_golden.py`

**Interfaces:**
- Consumes: `build_corpus.load`.
- Produces:
  - `golden.py record <pressjet-bin>` writes `golden.json` = `{"poppler": str, "fixtures": {id: {"baseline": commit, "pdf": sha256}}}` with every `baseline` set to `c05ade5`.
  - `golden.py baseline <commit>` builds that commit with `scripts/build-binary.sh` in a temporary worktree and caches it at `target/fidelity/bin/<commit>/pressjet` (CI caches the same path by commit).
  - `golden.py check <pressjet-bin> --require bytes|visual` exits 0 only when every fixture meets the level: `bytes` needs the `pdf` hash equal; `visual` renders the fixture with its baseline binary and with the candidate and applies the visual-equivalence rule from Global Constraints, writing review images for failing pages.
  - `golden.py accept-bytes <pressjet-bin>` rewrites `pdf` hashes only for fixtures that pass `visual`.
  - `golden.py accept-visual <pressjet-bin> --fixture <id> --reason <text>` sets that fixture's `baseline` to the current commit; used only by Phase F and by tasks that state it.
- Render commands: `json`/`template` via `pressjet render <file> [--data <file>] -o out.pdf`; `html` via `pressjet render <file.html> -o out.pdf` (check `pressjet render --help` for the exact flags and record them in `README.md`).

- [ ] **Step 1:** Write tests with a fake renderer script and synthetic PPMs: `test_check_passes_on_identical_output`, `test_bytes_level_fails_when_pdf_hash_differs`, `test_visual_level_passes_on_antialiasing_noise` (scattered single-pixel edge differences), `test_visual_level_fails_on_a_moved_word` (0.6 pt shift), `test_visual_level_fails_on_a_missing_border` (a 1 pt × 40 pt line removed), `test_visual_level_fails_on_a_colour_change`, `test_page_count_mismatch_is_reported_not_raised`, `test_record_refuses_nondeterministic_renderer`, `test_accept_bytes_refuses_a_visible_change`.
- [ ] **Step 2:** Run; expect failure.
- [ ] **Step 3:** Implement `golden.py` (PPM parsing and PNG writing with the stdlib: `zlib`, `struct`).
- [ ] **Step 4:** Run tests; expect pass.
- [ ] **Step 4b: Calibrate.** Render the corpus with the baseline and with two harmless variants (all content offset by 0.01 pt; text drawn with a 0.001 pt larger font size) and two real defects (one table border removed; one word moved 1 pt). Harmless variants must pass `visual` and defects must fail; adjust the thresholds until that holds and record the final values and the measured margins in `README.md`.
- [ ] **Step 5:** Build the baseline binary with `scripts/build-binary.sh` at `c05ade5`, run `bench/fidelity/run.sh golden.py record target/static/release/pressjet`, then `check --require bytes`; expect all `ok`.
- [ ] **Step 6:** Commit `Record golden output hashes for the fidelity corpus`.

### Task 4: Gate A, HTML tree equality

**Files:**
- Modify: `bench/fidelity/golden.py`, `bench/fidelity/golden.json`
- Test: `bench/fidelity/test_golden.py`

**Interfaces:**
- Produces: for `html` fixtures `golden.json` gains `"tree": sha256` of `pressjet compile <file.html>` stdout; `golden.py check --require tree` compares only that, for tasks that touch `pressjet-html` alone.

- [ ] **Step 1:** Add `test_tree_level_ignores_pdf_and_fails_on_tree_change`.
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. **Step 4:** Pass; re-record.
- [ ] **Step 5:** Commit `Add a compiled-tree gate for HTML fixtures`.

### Task 5: Gate B, Chromium references and ratchet

**Files:**
- Create: `bench/fidelity/chromium/Dockerfile` (FROM `gotenberg/gotenberg:9.10.3@sha256:<digest>`, copies `crates/pressjet-engine/fonts/*.ttf` to `/usr/local/share/fonts`, runs `fc-cache`), `bench/fidelity/chromium.py`, `bench/fidelity/reference/<id>.pdf`, `bench/fidelity/reference/VERSION.json`, `bench/fidelity/chromium-baseline.json`
- Test: `bench/fidelity/test_chromium.py`

**Interfaces:**
- Produces:
  - `chromium.py reference` renders every `chromium: true` fixture through `POST /forms/chromium/convert/html` with `preferCssPageSize=true`, `printBackground=true`, all margins `0`, and writes `reference/<id>.pdf` plus `VERSION.json` (`{"gotenberg": str, "chromium": str, "image": digest}`).
  - `chromium.py score <pressjet-bin>` prints and returns per fixture `{"pages": [candidate, reference], "strict": float, "tolerant": float, "word_delta_pt": float}` where `strict` = fraction of pixels with any channel different, `tolerant` = fraction with any channel differing by more than 32, both over the pages both have, at 144 ppi; `word_delta_pt` = maximum over words matched in reading order of the largest box-edge difference in points (`inf` when the word sequences differ).
  - `chromium.py record <pressjet-bin>` writes `chromium-baseline.json`.
  - `chromium.py check <pressjet-bin>` fails any fixture that looks further from Chromium than its baseline: page counts or text were equal and now differ, `word_delta_pt` grew by more than 0.25 pt, or `tolerant` grew by more than 0.02 percentage points. `strict` is reported for information only.
  - `chromium.py ratchet <pressjet-bin>` rewrites the baseline only for fixtures where none of those got worse and at least one of `tolerant` or `word_delta_pt` improved beyond the same margins.

- [ ] **Step 1:** Tests with synthetic PPMs and bbox files: `test_identical_pages_score_zero`, `test_one_pixel_changes_strict_only`, `test_extra_page_counts_as_page_mismatch`, `test_check_fails_on_worse_score`, `test_ratchet_refuses_mixed_improvement`.
- [ ] **Step 2:** Run; fail. **Step 3:** Implement. **Step 4:** Pass.
- [ ] **Step 5:** Build the Chromium image, run `reference`, then `record` with the baseline binary. Write the per-fixture table to `bench/fidelity/README.md` with the worst five fixtures named; this is the input to Phase F.
- [ ] **Step 6:** Commit `Record Chromium references and the fidelity baseline`.

### Task 6: CI gates

**Files:**
- Modify: `.github/workflows/ci.yml` (new job `fidelity`, `needs: binary`, after the existing `leases` job)

- [ ] **Step 1:** Add the job: download `pressjet-binary`, restore the baseline binaries from the cache (`golden.py baseline` on a miss), run `bench/fidelity/run.sh golden.py check ./pressjet --require visual` and `bench/fidelity/run.sh chromium.py check ./pressjet`, append both reports to `$GITHUB_STEP_SUMMARY`, and upload `$FIDELITY_OUT/*-diff.png` as an artifact when either fails. `--require bytes` is run locally per task as each task states.
- [ ] **Step 2:** Verify locally with `act` or by pushing the branch; expect green at `c05ade5`.
- [ ] **Step 3:** Commit `Gate CI on visual equivalence and the Chromium ratchet`.

### Task 7: Performance harness

**Files:**
- Modify: `crates/pressjet-engine/examples/speed.rs`
- Create: `bench/perf/run.sh`, `bench/perf/check.py`, `bench/perf/baseline-c05ade5.json`, `bench/perf/README.md`
- Test: `bench/perf/test_check.py`

**Interfaces:**
- `speed` gains: `--only <name>` (run one case), `--json` (one object per case: `{"name", "pages", "median_ms", "min_ms", "cpu_ms", "peak_kib"}`), `--html <file>` cases compiled through `pressjet_html` (already a dev-dependency), and reads `VmHWM` from `/proc/self/status` after the runs. Cases: `invoice-30`, `invoice-330`, `invoice-1650`, `invoice-6600`, `report-12`, `report-240`, `html-invoice-1`, `html-invoice-100`, `html-invoice-500`, `html-invoice-8000`, `invoice-logo-png` (30 rows plus a 200×80 PNG logo).
- `bench/perf/run.sh <out.json>`: builds `speed` in the Rust image used by `CONTRIBUTING.md`, then runs each case in its own process under `taskset -c 0` (so `peak_kib` is per case), 15 runs each, and refuses to start when the 1-minute load average is above 1.0 unless `--force`.
- `bench/perf/check.py <baseline.json> <candidate.json> [--max-ratio 1.03] [--target-ratio R]`: fails when any case's `median_ms`, `cpu_ms` or `peak_kib` ratio exceeds `--max-ratio`; with `--target-ratio` also fails when any exceeds `R`.

- [ ] **Step 1:** Tests: `test_regression_over_three_percent_fails`, `test_target_ratio_reports_each_missed_case`, `test_missing_case_fails`.
- [ ] **Step 2:** Run; fail. **Step 3:** Implement `check.py`, extend `speed.rs`, write `run.sh`.
- [ ] **Step 4:** Tests pass; `cargo test -p pressjet-engine` still passes.
- [ ] **Step 5:** Record `baseline-c05ade5.json` on a quiet machine; run twice and confirm every case agrees within 3 %.
- [ ] **Step 6:** Commit `Record the performance baseline for release/beta-8`.

### Task 8: Stage profile and memory attribution

**Files:**
- Create: `bench/perf/profile.sh`, `bench/perf/PROFILE-c05ade5.md`

- [ ] **Step 1:** `profile.sh <case>` runs `perf record -F 1500 -g --call-graph dwarf` on `speed --only <case>` inside a container started with `--cap-add PERFMON` (the host has `perf_event_paranoid=4`), with `CARGO_PROFILE_RELEASE_DEBUG=1` and `CARGO_PROFILE_RELEASE_STRIP=false`, and prints self time by crate and inclusive time for `tree::build`, `run_pass`, `Shaped::new`, `paint_text`, `draw_glyphs`, `serde_json`, `deflate`.
- [ ] **Step 2:** Run it for `invoice-1650`, `report-240`, `html-invoice-500`, `invoice-30`, `invoice-logo-png`, on glibc and on the musl static binary. Run `dhat` (dev-dependency behind a `dhat` feature of the example only) on `invoice-6600` for bytes at peak by call site.
- [ ] **Step 3:** Write `PROFILE-c05ade5.md` with the tables. If any stage share differs from `00-design.md` §5 by more than 10 points, stop and re-rank plans 02 and 03 before starting them.
- [ ] **Step 4:** Commit `Profile release/beta-8 by stage`.
