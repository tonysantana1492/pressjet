# Proof and Performance Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Win the fixtures Forme wins today, prove feature parity with a machine-checked matrix, and publish the evidence on a public conformance page.

**Architecture:** The existing paired runner in `bench/competitors/forme/` is extended with Forme's own public fixtures and with one capability fixture per gap of `00-design.md` §2. A static page under `web/conformance/` is generated from the files CI already produces, so nothing on it is typed by hand.

**Tech Stack:** Node 22, Python 3, the Forme packages pinned in `bench/competitors/forme/package.json`, veraPDF, Poppler, Chromium.

**Spec:** `plans/surpass-forme/00-design.md` (gaps G17–G18 and the gate of §7).

## Global Constraints

- Comparisons are paired, interleaved, same machine, same fonts, sample medians with a bootstrap interval, as `bench/results/forme-2026-11-30/README.md` describes. A result is published with its raw data.
- Forme is measured at its latest release on the day of the run; the version is recorded in the result.
- A performance change must keep Gate A (byte-identical fixtures) and the 3 % perf rule.
- No claim goes into `README.md`, `docs/comparison.md` or the site without a file under `bench/results/` or a CI check behind it.
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- A fixture one engine renders wrongly (missing logo, wrong page count): it is reported as a fidelity failure and excluded from speed ratios, for either engine.
- Forme releases a version that changes a result between runs: the page shows the version and date of each number.
- A capability Forme supports and Pressjet's check does not detect correctly: the matrix cell is "unverified", never "no".
- The conformance page built from a failing CI run: the build fails; a red result is never published as green.
- Timings on the noisy development host: compare CPU time and paired ratios, not wall-clock medians alone.

---

### Task 1: Refresh the paired baseline and add Forme's public fixtures

**Files:**
- Modify: `bench/competitors/forme/package.json` (latest Forme packages), `bench/competitors/forme/corpus.mjs`, `bench/competitors/forme/measure.mjs`, `bench/competitors/forme/README.md`
- Create: `bench/results/forme-<date>-baseline/` (raw JSONL and `README.md`)

**Interfaces:**
- Produces: corpus entries `receipt`, `invoice-50p`, `ledger-500p` built from the same HTML Forme's parity page uses (sizes: 1, 50 and 500 pages), and a `peakRssBytes` field per sample in the Node lane.

- [ ] **Step 1: Add the three fixtures** and the memory sample (`process.resourceUsage().maxRSS` in a fresh child process per engine and fixture).
- [ ] **Step 2: Run** the native CLI, Node/WASM and Chrome lanes as the runner's README states, with the binary and WASM package built from this branch. Expected: a result for every fixture and engine; fidelity failures listed separately.
- [ ] **Step 3: Write the baseline README** with one table: fixture, runtime, Pressjet p50, Forme p50, paired ratio with interval, peak memory of both. Mark every row where Forme's p50 is lower: these are the targets of Tasks 2 and 3.
- [ ] **Step 4: Commit.** `bench(forme): baseline on Forme's public fixtures with memory`

### Task 2: Short-document startup

**Files:**
- Create: `crates/pressjet-server/src/timings.rs`
- Modify: `crates/pressjet-server/src/main.rs` (flag `--timings` on `render`), `crates/pressjet-engine/src/fonts.rs` (lazy work found by the profile), `bench/perf/README.md`

**Interfaces:**
- Produces: `pressjet render … --timings` prints one JSON line to stderr: `{ "startupMs", "parseMs", "fontsMs", "layoutMs", "paintMs", "writeMs", "totalMs" }`.

- [ ] **Step 1: Write the failing test** in `crates/pressjet-server/tests/` (CLI test style of the existing ones): `render --timings` on `spec/fixtures/invoice.document.json` writes the PDF and one stderr line that parses as JSON with the seven keys, each a non-negative number, and `totalMs` at least the sum of the others minus 0.5.
- [ ] **Step 2: Run, implement the flag, run.** Expected: FAIL then PASS. Without the flag, no timer is read on the render path.
- [ ] **Step 3: Find the cost.** Run the 1-line invoice 200 times with `--timings` and `bench/perf/profile.sh` on the CLI; write the phase medians into the task notes. Baseline to beat: 26.33 ms against Forme's 20.59 ms (process start to file written).
- [ ] **Step 4: Remove it.** Apply the fixes the profile supports, largest first, one commit each, re-measuring after each. Candidates to check against the profile, not to assume: parsing every bundled face at start instead of the faces a document uses; building validation tables eagerly; the hyphenation tables of plan 01 loading without `hyphens: "auto"`; allocator warm-up. Stop when the paired native CLI median is at or below Forme's on `receipt` and the 1-line invoice.
- [ ] **Step 5: Run** Gate A and `$PERF`. Expected: byte-identical fixtures, no tracked case slower.
- [ ] **Step 6: Commit.** `perf(cli): lazy startup work; phase timings with --timings`

### Task 3: HTML tables from third-party templates

**Files:**
- Modify: `crates/pressjet-html/src/build.rs`, `crates/pressjet-html/src/css.rs`, `crates/pressjet-engine/src/layout/table.rs`, `layout/table_grid.rs` (as the profile directs)
- Create: `bench/perf/PROFILE-html-tables.md`

- [ ] **Step 1: Profile** the Anvil and Sparksuite templates (`experiments/html-invoices/references`) in the Node/WASM lane and natively with `bench/perf/profile.sh`. Baselines to beat: Anvil 62.58 ms against 31.08 ms, Sparksuite 113.92 ms against 72.05 ms. Write the top ten frames and the share of selector matching, cascade, table column sizing, shaping and painting into `PROFILE-html-tables.md`.
- [ ] **Step 2: Add both templates** to `bench/perf` tracked cases (`baseline-*.json`) so later work cannot regress them.
- [ ] **Step 3: Fix the top frames**, one commit per fix, each with the paired before/after CPU time in its message. The fix must be general (it must also speed up or leave unchanged the five leases and the 500-row invoice), not a fast path keyed to these two files.
- [ ] **Step 4: Verify fidelity.** `$GATE_A`, `$GATE_B` and `python3 bench/leases/check.py $BIN --verapdf <digest>`. Expected: Gate A and Gate B green, five leases page-for-page.
- [ ] **Step 5: Accept.** Paired Node/WASM run: Pressjet p50 at or below Forme's on both templates, interval excluding parity or covering it. If one template still trails after the profile is exhausted, record the remaining cause and its size in `PROFILE-html-tables.md`; `00-design.md` §7 allows a listed exception, not a silent one.
- [ ] **Step 6: Commit.** `perf(html): faster cascade and table sizing on third-party invoice templates`

### Task 4: Capability matrix, checked by machine

**Files:**
- Create: `bench/competitors/forme/features/` — one directory per capability with `pressjet.json|html`, `forme.jsx|html` and `check.py`; `bench/competitors/forme/features.py` (runner); `bench/results/forme-features-<date>.json`
- Modify: `docs/comparison.md` (generated table between markers), `scripts/check-docs.py` (fails when the table is stale)

**Interfaces:**
- Produces: `features.py --pressjet $BIN --forme bench/competitors/forme/node_modules` → JSON `{ capability: { "pressjet": "pass" | "fail" | "unsupported" | "unverified", "forme": … , "evidence": "…" } }`.

Capabilities and their checks: `optimal-line-breaking` (worst space stretch of a fixed justified paragraph below 0.35 of the space width), `auto-hyphenation-en`, `auto-hyphenation-es` (extracted first line ends with `-`), `tabular-figures` (digit x positions equal per column), `text-ellipsis` (`…` in the raster's last line, full text in extraction where tagged), `gradient-native`, `gradient-html` (pixel colors at both ends), `shadow-blur` (pixel gradient below the box), `svg-use-clip-gradient`, `svg-real-text` (extractable), `chart-bar`, `chart-pie` (palette pixel and labels), `chart-accessible` (veraPDF PDF/UA-1 on a page with a chart), `template-conditions`, `template-money-sum` (`$60.27`), `html-liquid`, `tailwind`, `pdf-ua-1`, `pdf-ua-2`, `pdf-a-2b`, `pdf-a-3b`, `factur-x`, `forms`, `redaction`, `certification`, `pades-lta`, `encryption`, `batch-render`, `python-in-process`, `go-in-process`, `workers-128mb`, `rtl`, `barcode-qr`, `barcode-pdf417`.

- [ ] **Step 1: Write the runner's unit test** `bench/competitors/forme/test_features.py`: a capability whose check script exits 0 is `pass`, 1 is `fail`, 2 is `unsupported` (the engine refused or warned by name), and a crash of the check itself is `unverified`.
- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement the runner and the fixtures.** Each `check.py` uses only Poppler, veraPDF and the raster; it never trusts an engine's own report.
- [ ] **Step 4: Run it.** Expected: `pass` for Pressjet on every capability. Any other value is a bug in the corresponding plan: fix it there, rerun.
- [ ] **Step 5: Generate the table** into `docs/comparison.md` and make `scripts/check-docs.py` compare it with the newest result file.
- [ ] **Step 6: Commit.** `bench(forme): machine-checked capability matrix`

### Task 5: Public conformance page

**Files:**
- Create: `tools/site/build-conformance.mjs`, `tools/site/build-conformance.test.mjs`, `web/conformance/index.html` (generated), `web/conformance/data.json` (generated)
- Modify: `.github/workflows/ci.yml` (upload the inputs as artifacts), `.github/workflows/pages.yml` (build the page from the artifacts of the same commit), `scripts/check-site.py`, `web/sitemap.xml`, `README.md` (link)

**Interfaces:**
- Produces: `node tools/site/build-conformance.mjs --inputs <dir> --out web/conformance`. Inputs: veraPDF reports of the gallery and the profile corpus, the runtime-parity hashes (plan 05 Task 7), test counts per crate and SDK (from each suite's machine-readable report), the capability matrix, the paired Forme results, the scale run, the WASM sizes. The page shows, for each section, the commit, the date and the tool versions.

- [ ] **Step 1: Write the failing tests** `build-conformance.test.mjs` (`node --test`): with a complete input directory the output contains the count of validated documents and every gallery id; with a veraPDF report holding one failure the build exits non-zero and names the document; with a missing input the build exits non-zero and names the file.
- [ ] **Step 2: Run** `node --test tools/site/build-conformance.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement** the builder. The page reuses `web/assets/site.css` and the existing site header and footer; read them before writing markup.
- [ ] **Step 4: Look at it.** Serve `web/` locally, open `/conformance/` at desktop and phone widths with the pre-installed Chromium, capture both, and fix what the captures show (tables that overflow, unreadable hashes).
- [ ] **Step 5: Run** `python3 scripts/check-site.py`. Expected: PASS.
- [ ] **Step 6: Commit.** `feat(site): conformance page generated from CI evidence`

### Task 6: Final documentation and whole-branch review

**Files:**
- Modify: `README.md`, `docs/comparison.md`, `docs/migrations/forme.md`, `docs/roadmap.md`, `docs/capabilities.json` and `docs/capabilities.md` (regenerate), `docs/release-notes.md`, `llms.txt`, `crates/pressjet-server/src/guide.md` then `scripts/sync-skill.sh`, `CHANGELOG.md`

- [ ] **Step 1: Regenerate** the capability catalog and rewrite the Forme row and closing paragraph of `docs/comparison.md` from the matrix and the paired results; remove from `docs/roadmap.md` what this branch delivered.
- [ ] **Step 2: Run every gate once** on the final tree: `$CARGO fmt --all --check`, `$CARGO clippy --workspace --all-targets -- -D warnings`, `$CARGO test --workspace`, `$CARGO deny check`, Gate A and B, `$PERF`, the four SDK suites, `scripts/check-engine-features.sh`, `scripts/check-wasm-size.py`, `scripts/check-runtime-parity.py`, `scripts/check-template-gallery.py`, `scripts/check-artifact-store.py`, `scripts/check-batches.py`, `scripts/check-tenancy.py`, `scripts/check-durable-jobs.py`, `python3 scripts/check-spec.py`, `python3 scripts/check-docs.py`, `python3 scripts/check-site.py`. Expected: all green. Record the commands and results in the pull request description.
- [ ] **Step 3: Review the branch as its user.** Render the 36 gallery samples and page through them; run the Workers example; create a project in the console and render a batch. Fix what this finds.
- [ ] **Step 4: Request a whole-branch code review** from a fresh reviewer before opening the pull request to `main`.
- [ ] **Step 5: Commit.** `docs: comparison, migration guide and release notes for the Forme parity work`
