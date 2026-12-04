# Proof and Performance Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Meet the short-document targets of gap G18, prove every new capability with a machine-checked matrix, and publish the evidence on a public conformance page.

**Architecture:** Short-document latency is attacked from a phase-timing report and profiles, with absolute targets. Each capability of `00-design.md` §2 gets one fixture and one independent check (Poppler, veraPDF, the raster), collected into a matrix. A static page under `web/conformance/` is generated from the files CI already produces, so nothing on it is typed by hand.

**Tech Stack:** Rust 1.100, Node 22, Python 3, veraPDF, Poppler, Chromium.

**Spec:** `plans/document-platform/00-design.md` (gaps G17–G18 and the gate of §7).

## Global Constraints

- G18 targets, measured as medians of paired, interleaved runs on the development host: 1-line invoice through the native CLI (process start to file written) ≤ 20 ms; the public Anvil invoice template ≤ 31 ms and the public Sparksuite invoice template ≤ 72 ms in Node/WASM. Templates: `experiments/html-invoices/references`.
- Compare CPU time and paired ratios, not wall-clock medians alone: the host is noisy (`bench/perf/README.md`).
- A performance change must keep `$GATE_A` (byte-identical fixtures) and `$PERF`.
- No claim goes into `README.md` or the site without a file under `bench/results/` or a CI check behind it.
- This branch names no other PDF product in code, comments, tests, file names, commits or documentation.
- `$CARGO`, `$BIN`, `$GATE_A`, `$GATE_B`, `$PERF` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- A fixture that renders wrongly (missing logo, wrong page count): reported as a fidelity failure and excluded from timing results.
- A capability check that crashes: the matrix cell is `unverified`, never `pass`.
- The conformance page built from a failing CI run: the build fails; a red result is never published as green.
- A timing improvement that only helps the two public templates (a fast path keyed to them): rejected; the leases and the 500-row invoice must not get slower.
- `--timings` absent: no timer is read on the render path.

---

### Task 1: Short-document startup

**Files:**
- Create: `crates/pressjet-server/src/timings.rs`
- Modify: `crates/pressjet-server/src/main.rs` (flag `--timings` on `render`), `crates/pressjet-engine/src/fonts.rs` (lazy work found by the profile), `bench/perf/README.md`

**Interfaces:**
- Produces: `pressjet render … --timings` prints one JSON line to stderr: `{ "startupMs", "parseMs", "fontsMs", "layoutMs", "paintMs", "writeMs", "totalMs" }`.

- [ ] **Step 1: Write the failing test** in `crates/pressjet-server/tests/` (CLI test style of the existing ones): `render --timings` on `spec/fixtures/invoice.document.json` writes the PDF and one stderr line that parses as JSON with the seven keys, each a non-negative number, and `totalMs` at least the sum of the others minus 0.5.
- [ ] **Step 2: Run, implement the flag, run.** Expected: FAIL then PASS. Without the flag, no timer is read on the render path.
- [ ] **Step 3: Find the cost.** Run the 1-line invoice 200 times with `--timings` and `bench/perf/profile.sh` on the CLI; write the phase medians into the task notes. Baseline: 26.33 ms; target ≤ 20 ms.
- [ ] **Step 4: Remove it.** Apply the fixes the profile supports, largest first, one commit each, re-measuring after each. Candidates to check against the profile, not to assume: parsing every bundled face at start instead of the faces a document uses; building validation tables eagerly; hyphenation tables loading without `hyphens: "auto"`; allocator warm-up. Stop when the paired median meets the target.
- [ ] **Step 5: Run** `$GATE_A` and `$PERF`. Expected: byte-identical fixtures, no tracked case above the baseline.
- [ ] **Step 6: Record** the before and after numbers, host, versions and date in `bench/results/short-documents-<date>.json` and `bench/perf/README.md`.
- [ ] **Step 7: Commit.** `perf(cli): lazy startup work; phase timings with --timings`

### Task 2: HTML tables from third-party templates

**Files:**
- Modify: `crates/pressjet-html/src/build.rs`, `crates/pressjet-html/src/css.rs`, `crates/pressjet-engine/src/layout/table.rs`, `layout/table_grid.rs` (as the profile directs)
- Create: `bench/perf/PROFILE-html-tables.md`

- [ ] **Step 1: Profile** the Anvil and Sparksuite templates (`experiments/html-invoices/references`) in Node/WASM and natively with `bench/perf/profile.sh`. Baselines: 62.58 ms and 113.92 ms; targets ≤ 31 ms and ≤ 72 ms. Write the top ten frames and the share of selector matching, cascade, table column sizing, shaping and painting into `PROFILE-html-tables.md`.
- [ ] **Step 2: Add both templates** to the `bench/perf` tracked cases (`baseline-*.json`) so later work cannot regress them.
- [ ] **Step 3: Fix the top frames**, one commit per fix, each with the paired before/after CPU time in its message. The fix must be general (the five leases and the 500-row invoice get faster or stay unchanged), not a fast path keyed to these two files.
- [ ] **Step 4: Verify fidelity.** `$GATE_A`, `$GATE_B` and `python3 bench/leases/check.py $BIN --verapdf <digest>`. Expected: Gate A and Gate B green, five leases page-for-page.
- [ ] **Step 5: Accept.** Paired Node/WASM medians meet both targets. If one template still misses after the profile is exhausted, record the remaining cause and its size in `PROFILE-html-tables.md`; `00-design.md` §7 allows a listed exception, not a silent one.
- [ ] **Step 6: Commit.** `perf(html): faster cascade and table sizing on third-party invoice templates`

### Task 3: Capability matrix, checked by machine

**Files:**
- Create: `bench/capabilities/<capability>/` — one directory per capability with its input (`document.json`, `page.html` or `template.json` + `data.json`) and `check.py`; `bench/capabilities/run.py`; `bench/capabilities/test_run.py`; `bench/results/capabilities-<date>.json`
- Modify: `.github/workflows/ci.yml` (job `capabilities`)

**Interfaces:**
- Produces: `python3 bench/capabilities/run.py --pressjet $BIN [--wasm sdks/wasm/dist] [--python] [--go]` → JSON `{ capability: { "status": "pass" | "fail" | "unsupported" | "unverified", "evidence": "…" } }`; exit code 1 when any capability is not `pass`.

Capabilities and their checks: `optimal-line-breaking` (worst space stretch of a fixed justified paragraph below 0.35 of the space width), `auto-hyphenation-en`, `auto-hyphenation-es` (extracted first line ends with `-`), `tabular-figures` (digit x positions equal per column), `text-ellipsis` (`…` in the raster's last line, full text in extraction where tagged), `gradient-native`, `gradient-html` (pixel colors at both ends), `shadow-blur` (pixel gradient below the box), `svg-use-clip-gradient`, `svg-real-text` (extractable), `chart-bar`, `chart-pie` (palette pixel and labels), `chart-accessible` (veraPDF PDF/UA-1 on a page with a chart), `template-conditions`, `template-money-sum` (`$60.27`), `html-liquid`, `tailwind`, `pdf-ua-1`, `pdf-ua-2`, `pdf-a-2b`, `pdf-a-3b`, `factur-x`, `forms`, `redaction`, `certification`, `pades-lta`, `encryption`, `batch-render`, `python-in-process`, `go-in-process`, `workers-128mb`, `rtl`, `barcode-qr`, `barcode-pdf417`.

- [ ] **Step 1: Write the runner's unit test** `test_run.py`: a capability whose check exits 0 is `pass`, 1 is `fail`, 2 is `unsupported` (the engine refused or warned by name), and a crash of the check itself is `unverified`; the runner exits 1 unless every capability passes.
- [ ] **Step 2: Run** `python3 -m pytest bench/capabilities/test_run.py`. Expected: FAIL.
- [ ] **Step 3: Implement the runner and the fixtures.** Each `check.py` uses only Poppler, veraPDF and the raster; it never trusts the engine's own report.
- [ ] **Step 4: Run it.** Expected: `pass` on every capability. Any other value is a bug in the corresponding plan: fix it there, rerun.
- [ ] **Step 5: CI.** The `capabilities` job runs it with the release binary and uploads the JSON as an artifact.
- [ ] **Step 6: Commit.** `bench: machine-checked capability matrix`

### Task 4: Public conformance page

**Files:**
- Create: `tools/site/build-conformance.mjs`, `tools/site/build-conformance.test.mjs`, `web/conformance/index.html` (generated), `web/conformance/data.json` (generated)
- Modify: `.github/workflows/ci.yml` (upload the inputs as artifacts), `.github/workflows/pages.yml` (build the page from the artifacts of the same commit), `scripts/check-site.py`, `web/sitemap.xml`, `README.md` (link)

**Interfaces:**
- Produces: `node tools/site/build-conformance.mjs --inputs <dir> --out web/conformance`. Inputs: veraPDF reports of the gallery and the profile corpus, the runtime-parity hashes (plan 05 Task 7), test counts per crate and SDK (from each suite's machine-readable report), the capability matrix, the short-document results, the scale run, the WASM sizes. The page shows, for each section, the commit, the date and the tool versions.

- [ ] **Step 1: Write the failing tests** `build-conformance.test.mjs` (`node --test`): with a complete input directory the output contains the count of validated documents and every gallery id; with a veraPDF report holding one failure the build exits non-zero and names the document; with a missing input the build exits non-zero and names the file.
- [ ] **Step 2: Run** `node --test tools/site/build-conformance.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement** the builder. The page reuses `web/assets/site.css` and the existing site header and footer; read them before writing markup.
- [ ] **Step 4: Look at it.** Serve `web/` locally, open `/conformance/` at desktop and phone widths with the pre-installed Chromium, capture both, and fix what the captures show (tables that overflow, unreadable hashes).
- [ ] **Step 5: Run** `python3 scripts/check-site.py`. Expected: PASS.
- [ ] **Step 6: Commit.** `feat(site): conformance page generated from CI evidence`

### Task 5: Final documentation and whole-branch review

**Files:**
- Modify: `README.md`, `docs/roadmap.md`, `docs/capabilities.json` and `docs/capabilities.md` (regenerate), `docs/release-notes.md`, `llms.txt`, `crates/pressjet-server/src/guide.md` then `scripts/sync-skill.sh`, `CHANGELOG.md`

- [ ] **Step 1: Regenerate** the capability catalog; remove from `docs/roadmap.md` what this branch delivered; add the release notes.
- [ ] **Step 2: Run every gate once** on the final tree: `$CARGO fmt --all --check`, `$CARGO clippy --workspace --all-targets -- -D warnings`, `$CARGO test --workspace`, `$CARGO deny check`, `$GATE_A`, `$GATE_B`, `$PERF`, the four SDK suites, `scripts/check-engine-features.sh`, `scripts/check-wasm-size.py`, `scripts/check-runtime-parity.py`, `scripts/check-template-gallery.py`, `scripts/check-artifact-store.py`, `scripts/check-batches.py`, `scripts/check-tenancy.py`, `scripts/check-durable-jobs.py`, `bench/capabilities/run.py`, `python3 scripts/check-spec.py`, `python3 scripts/check-docs.py`, `python3 scripts/check-site.py`. Expected: all green. Record the commands and results in the pull request description.
- [ ] **Step 3: Review the branch as its user.** Render the 36 gallery samples and page through them; run the Workers example; create a project in the console and render a batch. Fix what this finds.
- [ ] **Step 4: Request a whole-branch code review** from a fresh reviewer before marking the pull request ready.
- [ ] **Step 5: Commit.** `docs: capabilities, roadmap and release notes for the document platform work`
