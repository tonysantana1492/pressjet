# Inspection Report Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On request, a render returns a versioned JSON inspection report with the box tree,
source locations, pagination decisions, phase timings, fonts used and diagnostics. It is
reachable from Rust, `pressjet inspect`, `pressjet dev` and WebAssembly, and costs nothing when
not requested.

**Architecture:** A thread-local recorder in `pressjet-engine` is switched on only for the
duration of an inspected render, by an RAII guard. Shared code (fonts, images, build, layout,
pagination, paint) calls cheap hooks that do nothing when the recorder is off. `inspect()` runs
the generate path, then turns the laid-out pages, the recording and the checker's diagnostics into
the report. `pressjet-html` records element lines and its own phase times; its callers (server
and WASM crate) pass them to the engine as plain data.

**Tech Stack:** Rust 1.100 (workspace lints), serde_json, html5ever 0.40, the JS WASM renderer
(`sdks/wasm`), JSON Schema 2020-12.

**Spec:** `plans/developer-experience/01-inspection-design.md`

## Global Constraints

- Builds, tests, fmt and clippy run only in Docker, in the `pressjet-dev:1.100` image. Cache: `-v $HOME/.cache/pressjet-signing-library:/cache -e
  CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target`, with the worktree mounted at its real
  path. Never create another target directory: the disk is nearly full.
  Test command:
  `docker run --rm -v "$PWD":"$PWD" -w "$PWD" -v $HOME/.cache/pressjet-signing-library:/cache -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target pressjet-dev:1.100 cargo test -p <crate> <filter>`
- Gates before every commit: `cargo fmt --all -- --check` and
  `cargo clippy --workspace --all-targets -- -D warnings`.
- Report key names, reason codes, phase names and shapes are exactly as in the spec's "Report
  shape" and "Pagination reasons" sections. `inspection.version` is `1`.
- Off is free: no new allocation and no clock read when inspection is off. Output stays
  byte-identical: an uninspected render's PDF must not change.
- Caps: 20,000 boxes (`omittedBoxes`) and 5,000 breaks (`omittedBreaks`). The optional page range
  is `pages: {from, to}`, 1-based and inclusive.
- Phase names, in this order: `htmlParse`, `css`, `htmlBuild` (HTML input only), then `fonts`,
  `images`, `build`, `layout`, `pagination`, `paint`. Each phase reports exclusive time.
- The production HTTP API (`/v1/*`) does not change.
- The repo is public: no internal plan paths in user docs, and no secrets.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **The recorder is left switched on after an error or panic.** Every later uninspected render
   would then record and slow down. Expect it to be off after any outcome. Pinned in Task 1.
2. **A forced break as the first child, or a page with only fixed nodes.** Expect no empty-page
   loop, no duplicate break entries, and `repeated` listing the fixed nodes. Pinned in Task 3.
3. **Transformed and absolutely positioned nodes.** Expect boxes before the transform, `transform`
   in `style`, and no panic. Pinned in Task 2.
4. **A paragraph split across three or more pages.** Expect parts with `index` 0..n-1, the same
   `count` on every part, and a `split`/`text_lines` entry on each page it leaves. Pinned in
   Task 3.
5. **Inspecting a request that generate refuses** (bad JSON shape, page budget exceeded). Expect
   the same error as generate, no panic, and the recorder off afterwards. Pinned in Task 2.

---

### Task 1: The recorder and phase timings

**Files:**
- Create: `crates/pressjet-engine/src/inspect/mod.rs` (recorder), `crates/pressjet-engine/src/inspect/tests.rs`
- Modify: `crates/pressjet-engine/src/lib.rs` (add `mod inspect;`), `fonts.rs` (`with_request_fonts`, `with_font_catalog`), `images.rs` (the decode path around `ImageReader`), `layout/mod.rs` (`generate_with_fonts`, `lay_out`, `paint_document`), `layout/check.rs` (the `build_with_pointers` call), `layout/engine.rs` (`layout_page`, `layout_remaining`), `layout/paginate.rs` (`paginate_with`, `number_pages`)

**Interfaces:**
- Produces (crate-private, `crate::inspect`):
  - `pub(crate) enum Phase { HtmlParse, Css, HtmlBuild, Fonts, Images, Build, Layout, Pagination, Paint }`, with `fn name(self) -> &'static str` giving the camelCase names in Global Constraints.
  - `pub(crate) fn span<T>(phase: Phase, work: impl FnOnce() -> T) -> T`: exclusive time. A span nested inside another subtracts its time from the outer one.
  - `pub(crate) fn is_on() -> bool`
  - `pub(crate) struct Recording { pub phases: Vec<(Phase, f64 /*ms*/)>, pub total_ms: f64, pub fonts: Vec<FontUse>, pub breaks: Vec<BreakEntry>, pub repeated: Vec<(usize /*page*/, u32 /*node id*/)> }`. `FontUse` and `BreakEntry` are defined here and filled in by Tasks 2 and 3. Start with `fonts` and `breaks` empty.
  - `pub(crate) fn record<T>(work: impl FnOnce() -> T) -> (T, Recording)`: switches recording on for `work` and switches it off again on return and on unwind (RAII guard). A nested `record` call is a programming error: `debug_assert!`, and the inner call records into the outer one.

- [ ] **Step 1: Write the failing tests** in `inspect/tests.rs`:
  - `off_by_default`: `assert!(!is_on())`; `span(Phase::Layout, || 1) == 1`.
  - `record_switches_on_and_off`: inside `record`, `is_on()` is true; afterwards it is false.
  - `off_after_panic`: `std::panic::catch_unwind(|| record(|| panic!()))`; then `assert!(!is_on())`.
  - `exclusive_time`: in `record`, `span(Pagination, || { sleep(20ms); span(Layout, || sleep(30ms)) })`. Expect layout ≥ 25 ms, pagination ≥ 15 ms and < 28 ms, and `total_ms` ≥ the sum of the phases.
  - `phases_in_fixed_order`: a recorded generate of `spec/fixtures/invoice.document.json` through `crate::layout::generate` lists phases that are a subsequence of the Global Constraints order. It includes `build`, `layout`, `pagination` and `paint`, all ≥ 0.
- [ ] **Step 2: Run them and see them fail.** Command: the test command with `-p pressjet-engine inspect::`. Expected: they fail to compile, because `inspect` does not exist.
- [ ] **Step 3: Implement `inspect/mod.rs`** with a `thread_local!` `Cell<bool>` flag and a `RefCell<State>`. When the flag is off, `span` calls `work()` directly and reads no clock. Exclusive time keeps a stack of child-time accumulators.
- [ ] **Step 4: Wrap the phases.**
  - `fonts`: the loading inside `with_request_fonts`/`with_font_catalog`, not the closure they run.
  - `images`: each decode in `images.rs`.
  - `build`: `tree::build`/`build_with_pointers`.
  - `layout`: the bodies of `layout_page` and `layout_remaining`.
  - `pagination`: the loop in `paginate_with`, and `number_pages`.
  - `paint`: `paint::write`.
- [ ] **Step 5: Run the engine tests.** All `inspect::` tests and the full `pressjet-engine` suite pass, including `the_same_layout_gives_the_same_bytes`.
- [ ] **Step 6: Commit:** `feat(engine): record phase timings during an inspected render`

### Task 2: The box tree and the `inspect` entry point

**Files:**
- Create: `crates/pressjet-engine/src/inspect/report.rs` (builds the `inspection` JSON), tests in `inspect/tests.rs`
- Modify: `layout/tree.rs` (`Frame`: replace `margin_bottom: f32` with `margin: [f32; 4]`, keep a `margin_bottom()` accessor for existing callers), `layout/engine.rs` (store all four resolved margins), `layout/mod.rs` (an `inspected` path next to `generate_with_fonts`), `layout/check.rs` (make the diagnostics pass reusable on already-laid pages), `fonts.rs` (record face use), `job.rs` and `lib.rs` (public API)

**Interfaces:**
- Consumes: Task 1's `record`, `Recording`, `FontUse`.
- Produces (public, re-exported from `lib.rs`):
  - `pub struct InspectOptions { pub pages: Option<(usize, usize)>, pub html: Option<HtmlSources> }` (derive `Default`).
  - `pub struct HtmlSources { pub sources: serde_json::Map<String, Value>, pub phases: Vec<(&'static str, f64)> }`. Task 5 fills it.
  - `pub struct Inspected { pub pdf: Vec<u8>, pub inspection: Value }`
  - `pub fn inspect(request: &Value, limits: &Limits, options: &InspectOptions) -> Result<Inspected, Error>`. It returns exactly the `Err` that `generate_request` returns for the same input. Otherwise `pdf` is byte-identical to `generate_request`'s output.
  - `FontUse { family: String, weight: f32, italic: bool, source: FontSource }`, with `FontSource::{BuiltIn, Installed, Request}` serialized as `"builtIn" | "installed" | "request"`.

- [ ] **Step 1: Write the failing tests:**
  - `inspect_matches_generate_bytes`: for every `spec/fixtures/*.document.json`, the `inspect(..).pdf` equals the `generate_request(..)` output.
  - `inspect_refuses_like_generate`: `{"version":1}` and a document over `maximum_pages` give the same `Err` text as `generate_request`, and `!crate::inspect::is_on()` afterwards (Review Focus 5).
  - `four_margins`: a view with margins 1, 2, 3, 4 (top, right, bottom, left) has `"margin": [1,2,3,4]`.
  - `box_matches_fragment`: on a fixture with no transforms and no overflowing text, every box's `x/y/width/height` equals the fragment with the same pointer from `check_and_generate(.., true)`, within 0.01.
  - `split_parts`: a long text over 3 pages gives boxes with one `id` and `part` `{index:0..2, count:3}` (Review Focus 4, boxes half).
  - `transformed_and_absolute`: a rotated view and an absolute view give boxes, the rotated one with `style.transform` present, with no panic (Review Focus 3).
  - `style_lists_non_defaults`: a text with `fontSize: 14` and `color: "#ff0000"` has exactly those keys among its style keys; a default view has `style: {}`.
  - `caps_and_range`: a 30,000-box document gives 20,000 boxes and `omittedBoxes` equal to the rest. `pages: (2, 2)` gives only page 2 in `pages`, while `timings` and `fonts` still cover the whole render.
  - `fonts_used`: a document with a request font plus built-in text lists both, with `source` `"request"` and `"builtIn"`.
  - `checker_findings_kept_with_pdf`: a node outside the page yields `outside_page` in `inspection.diagnostics`, and a PDF is still returned.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Store all four margins in `Frame`.** Run the full engine suite; every existing test must pass unchanged.
- [ ] **Step 4: Implement `inspect`.**
  1. `record(...)` around: request fields (`job.rs` `request_fields`), `with_request_fonts`, `build_with_pointers`, `lay_out`, the checker's lint plus laid-page diagnostics, and `paint_document`.
  2. Build the report from the laid pages, pointers, `Recording` and `options`. When `options.html`
     is set, the report's `sources` is its `sources`, and its `phases` come first in `timings.phases`.
  3. Style serialization compares each `Style` field with `Style::default()` and writes the request's camelCase names, with lengths resolved to points.
  4. Apply the caps.
  5. Record fonts where shaping resolves a face (`Fonts::face`/`face_for`), only when `is_on()`.
- [ ] **Step 5: Run the tests.** All of the new ones and the full engine suite pass.
- [ ] **Step 6: Commit:** `feat(engine): inspect a render's box tree, fonts and diagnostics`

### Task 3: Pagination decisions

**Files:**
- Modify: `layout/paginate.rs` (`Plan`, `plan_fits`, `keep_with_next`, `line_break`, `apply_plan`, `cut_view`, `paginate_with`), `inspect/mod.rs` (`BreakEntry`), `inspect/report.rs` (`breaks`, `pages[].repeated`, `pages[].remaining`)
- Test: `inspect/tests.rs`

**Interfaces:**
- Consumes: Task 1's recorder and Task 2's report.
- Produces:
  - `BreakEntry { page: usize, id: u32, decision: Decision, reason: Reason, remaining: f32, needed: f32, kept_lines: Option<usize>, moved_lines: Option<usize>, orphans: Option<usize>, widows: Option<usize> }`.
  - `Decision` and `Reason` hold exactly the spec's table values. They serialize as snake_case for reasons and lowercase for decisions; the line fields serialize as `keptLines`, `movedLines`, `orphans` and `widows`.

- [ ] **Step 1: Write the failing tests.** There is one fixture per reason, each a small native document built in the test.
  - `forced_break`, `unsplittable`, `keep_together`, `keep_with_next`, `row_kept_whole`, `nothing_left_here`, `text_lines`, `view_children`, `break_inside`, `taller_than_page`, `no_room_to_move`, `keep_with_next_chain_too_tall`, `orphans_widows`: each asserts that `inspection.breaks` contains an entry with that `reason`, the spec's `decision`, the expected `pointer`, and `remaining` within 0.5 pt of the hand-computed value.
  - `text_lines` also asserts `keptLines`, `movedLines`, `orphans: 2` and `widows: 2`.
  - `no_below_cut_noise`: a 200-row table gives fewer than 5 break entries per page.
  - `repeated_headers`: a fixed header and footer appear in every page's `repeated` and in no break entry.
  - `forced_break_first_child`: a document whose first child has `break: true` gives no empty first page and exactly one `forced_break` entry. A page containing only fixed nodes terminates and reports them in `repeated` (Review Focus 2).
  - `page_remaining`: a page holding one 100 pt block on a 400 pt content area has
    `remaining` 300 within 0.5. A page closed by a `keep_together` move has `remaining` equal to
    that entry's `remaining`.
  - `split_three_pages_entries`: the 3-page paragraph from Task 2 gives one `split`/`text_lines` entry on pages 1 and 2 (Review Focus 4).
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
  - `Plan` gains `notes: Vec<Note>` aligned with `fates`, where `Note { reason: Reason, remaining: f32, needed: f32, lines: Option<(usize, usize)> }` is a `Copy`-sized value. Each decision point in the spec's table fills its note.
  - `keep_with_next` rewrites the notes of the nodes it moves.
  - `line_break` reports whether it relaxed orphans/widows.
  - `apply_plan`, and `cut_view` recursively, emit a `BreakEntry` for the first non-`Stays` fate at each level, plus every relaxed or overflowed fate, and only when `is_on()`.
  - The page number comes from a recorder field that `paginate_with` sets for each page.
  - When off, `notes` is still filled, because it is a `Vec` push of a `Copy` value. If benchmarks in Task 7 show a cost, make `notes` lazily allocated with `Vec::new()` and push only when on.
- [ ] **Step 4: Run the tests.** All pass; the existing `fingerprint` pagination tests pass unchanged.
- [ ] **Step 5: Commit:** `feat(engine): explain each page break in the inspection report`

### Task 4: HTML source lines and HTML phases

**Files:**
- Modify: `crates/pressjet-html/src/dom.rs` (record the line in `create_element`, add `line: u32` to `Element`), `build.rs` (tag emitted nodes with their element index), `lib.rs` (`compile_with_sources`, final pointer pass, phase timing)
- Test: `crates/pressjet-html/src/lib.rs` tests module (or the existing tests file the crate uses)

**Interfaces:**
- Produces:
  - `pub struct SourceMap { pub sources: serde_json::Map<String, Value>, pub phases: Vec<(&'static str, f64)> }`
  - `pub fn compile_with_sources(request: &Map<String, Value>, families: &[String], images: &HashMap<String, Vec<u8>>, node_limit: usize) -> Result<(Compiled, SourceMap), Diagnostics>`. `sources` maps each pointer of `compiled.body["layout"]` to `{"line": n, "tag": "name"}`.
  - `phases` is `[("htmlParse", ms), ("css", ms), ("htmlBuild", ms)]`, measured with `std::time::Instant` only in this function.
  - `compile*` without sources stays byte-identical.

- [ ] **Step 1: Write the failing tests:**
  - `lines_of_elements`: in `"<html><body>\n<h1>A</h1>\n\n<p>B</p></body></html>"`, the pointer of the `h1` text node maps to line 2 with tag `h1`, and the `p` maps to line 4 with tag `p`.
  - `synthesized_nodes_take_their_element_line`: a `<table>` with `<thead>` repeated as a fixed row maps the generated row to the `thead`'s line.
  - `compile_unchanged`: `compile_with_node_limit(..).body` equals `compile_with_sources(..).0.body` for every `.html` under `docs/examples/files/` and `services/html/`.
  - `phases_named`: the three names, in order, all ≥ 0.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.**
  - The DOM sink keeps a `Cell<u64>` updated by `set_current_line` and stamps it on each element in `create_element`.
  - The builder carries the element index on each emitted node in a private key (`"\u{0}source"`).
  - A final walk over the finished layout assigns JSON Pointers, fills the map and removes the key. `compile*` without sources never adds the key.
- [ ] **Step 4: Run the tests.** All pass, and the full `pressjet-html` suite passes.
- [ ] **Step 5: Commit:** `feat(html): map compiled nodes back to their HTML lines`

### Task 5: `pressjet inspect` and the dev server route

**Files:**
- Create: `crates/pressjet-server/src/inspect.rs`
- Modify: `crates/pressjet-server/src/main.rs` (dispatch `["inspect", rest @ ..]`, `HELP`), `dev.rs` (route `/inspection/{rev}`, lazy and cached per revision), `crates/pressjet-server/tests/` (CLI test, following the file that tests `check`/`render`)

**Interfaces:**
- Consumes: `pressjet_engine::{inspect, InspectOptions, HtmlSources, Inspected}` and `pressjet_html::compile_with_sources`.
- Produces:
  - CLI `pressjet inspect <file> [--html [--css C] | --json | --data D] [--root DIR] [--pages A-B] [--json-report] [-o out.pdf]`.
  - Input modes and their reading follow `render`/`check` (reuse `read_request`).
  - Exit codes: 0, or 1 when `inspection.diagnostics` has an error, or 2 on usage or render failure. These match `check`.
  - Default output, one section each: `Pages` (number, size, remaining points, repeated count), `Breaks` (page, decision, reason, pointer, and the source line when known), `Timings` (phase and ms, then total), `Fonts`, and `Diagnostics` (code, pointer, message).
  - `--json-report` prints the `inspection` object only.
  - The dev route `/inspection/{rev}` returns the inspection JSON of that revision, behind the existing token and Host/Origin checks. It returns 404 for unknown revisions. It is computed on first request and cached with the revision.

- [ ] **Step 1: Write the failing tests:**
  - `inspect_prints_sections`: the invoice fixture prints `Pages`, `Breaks`, `Timings` and `Fonts`, and exits 0.
  - `inspect_json_report_is_versioned`: the output parses and has `version == 1`.
  - `inspect_html_has_sources`: `--html` with a two-paragraph file gives `sources` with line numbers.
  - `inspect_pages_range`: `--pages 2-2` gives exactly one page.
  - `inspect_errors_exit_1`: a layout with an `outside_page` error exits 1, still writes `-o` and prints the diagnostic.
  - `dev_inspection_route`: in `dev.rs` tests (or a server test), the route without the token returns 403 and with it returns JSON with `version: 1`. An unknown revision returns 404.
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement.** Follow the existing `check` and `render` patterns in `main.rs`. Dev keeps its current PDF and `fragments` behaviour exactly; `dev.html` does not change.
- [ ] **Step 4: Run the tests.** The new ones and the full `pressjet-server` suite pass.
- [ ] **Step 5: Commit:** `feat(cli): pressjet inspect and the dev inspection route`

### Task 6: WebAssembly, schema and types

**Files:**
- Create: `spec/inspection.schema.json`, `spec/fixtures/inspection/invoice.inspection.json` (golden, timings removed)
- Modify: `crates/pressjet-wasm/src/lib.rs` (`pressjet_render(flags: u32)`: bit 0 html, bit 1 inspect), `crates/pressjet-wasm/src/render.rs`, `sdks/wasm/renderer.js`, `sdks/wasm/index.d.ts`, `sdks/wasm/tests/consumer.mjs`, `sdks/typescript/src/types.ts` (export `Inspection` and related types), the engine test that checks the golden, and whatever script the CI "Specification" job runs to validate schemas (find it in `.github/workflows/ci.yml` and add the new schema the same way)

**Interfaces:**
- Consumes: `pressjet_engine::inspect`, `pressjet_html::compile_with_sources`.
- Produces:
  - WASM ABI: when bit 1 is set, stdout carries the PDF as today, and stderr carries one JSON object `{"diagnostics": [...], "inspection": {...}}` instead of the bare diagnostics array. Old flags stay valid.
  - `renderDocument(layout, options?: {inspect?: boolean, pages?: {from: number, to: number}})` and `renderHtml(html, options)` resolve to `{pdf, diagnostics, inspection?}`. `renderHtml` removes `inspect` and `pages` from the options before building the HTML request.
  - The TS types `Inspection`, `InspectionPage`, `InspectionBox`, `InspectionBreak`, `InspectionFont` and `InspectionTiming` are the same in both packages and match the schema.

- [ ] **Step 1: Write the failing tests:**
  - Rust `golden_inspection`: native `inspect` of `spec/fixtures/invoice.document.json`, with `timings` removed, equals `spec/fixtures/inspection/invoice.inspection.json`. Write the golden from the native output once, then review it by hand for plausibility.
  - Rust `reports_match_schema`: every report the engine tests produce validates against `spec/inspection.schema.json`, using the validator the Specification job already uses.
  - `consumer.mjs`:
    - `renderDocument(invoice, {inspect: true})` gives an `inspection` deep-equal to the golden with timings removed. This is the WASM/native parity check.
    - `renderHtml(html, {inspect: true})` has `sources`.
    - Without options the result has no `inspection` key and the same `pdf` bytes as with inspection.
- [ ] **Step 2: Run them and see them fail.** Run Rust in Docker. Run `consumer.mjs` the way `.github/workflows/wasm-preview.yml` runs it (build the WASM with the same command in Docker).
- [ ] **Step 3: Implement** the flags, the stderr object, the JS option handling, the types and the schema (closed objects, every key from the spec).
- [ ] **Step 4: Run the tests.** All pass; the existing consumer and browser tests still pass.
- [ ] **Step 5: Commit:** `feat(wasm): return the inspection report from the browser renderer`

### Task 7: Performance gates, docs and changelog

**Files:**
- Modify: `crates/pressjet-engine/examples/speed.rs` (add an `--inspect` flag that runs `inspect` instead of generate), `docs/` (the CLI reference page that documents `check`, plus `sdks/wasm/README.md`), `CHANGELOG.md` (Added), this plan's "Results" section

- [ ] **Step 1: Measure the off-gate.** Run `speed.rs` on the base commit (`git stash` is forbidden: use a temporary worktree or `git worktree add` of the base under `.claude/worktrees/`, sharing the same cache) and on HEAD, 3 runs each, same machine. Expected: HEAD's median is within ±2% of base for every corpus document.
- [ ] **Step 2: Measure the on-cost.** `speed.rs --inspect` on the 500-line invoice (the benchmark invoice under `bench/`). Expected: at most 25% over the uninspected median, and the `inspection` JSON at most 3× the PDF's size. If either target fails, stop and report the numbers instead of committing.
- [ ] **Step 3: Write the Results section** of this plan with the numbers, the machine, and the commands used.
- [ ] **Step 4: Docs.**
  - Document `pressjet inspect` (flags, sections, exit codes) where `check` is documented.
  - Document the `inspect` option in `sdks/wasm/README.md`.
  - Add a CHANGELOG `Added` line: "`pressjet inspect`, `pressjet dev`'s inspection route and the WASM `inspect` option report the box tree, page-break reasons, phase timings and fonts of a render."
- [ ] **Step 5: Gates.** fmt, clippy, `cargo test --workspace`, and the WASM consumer test all pass.
- [ ] **Step 6: Commit:** `docs: document the inspection report and record its cost`

## Results

Status after the final fix wave: the off-gate holds; the on-cost target is met for the native
invoice (+24.6%) and missed for the HTML invoice (+28.3%, source map included); the uncompressed
size target (3x the PDF) is still missed, but gzip-compressed the report is smaller than the PDF
for every case.

Machine: the development laptop (Intel i7-1265U), shared with other containers (load average 18 to
26 during the runs). Wall time varies too much there to gate, so the figure is retired user-space
instructions per render, the method of `bench/perf`, which repeats to within 0.1%. Base is
`f8d018a` (the engine before this phase), built in this worktree with `git checkout --detach` for
Task 7; head is `feat/developer-experience` after the fix wave (`8c14389` and later, whose speed
example compiles HTML cases with `compile_with_sources` and passes the `HtmlSources` when
inspecting).

Commands (the `pressjet-dev:1.100` image; `$CACHE` is the shared cargo cache directory, mounted at
`/cache`; each binary is copied out after its build):

```sh
cargo build --release -p pressjet-engine --example speed   # then cp target/release/examples/speed $CACHE/speed-head
docker run --rm --user 0 --cap-add PERFMON --cap-add SYS_ADMIN --cpuset-cpus 2 -v $CACHE:/cache pressjet-dev:1.100 \
  taskset -c 2 perf stat -x, -e cpu_core/instructions/u /cache/speed-head --runs 15 --only <case> --json [--inspect]
docker run --rm -v $CACHE:/cache pressjet-dev:1.100 /cache/speed-head --inspect --runs 1 --save /cache/reports
```

Instructions per render are the `--runs 15` count minus the `--runs 0` count, divided by 15. Memory
is `peak_anon_kib` from the `--runs 15` line (one case per process), shown in MiB (KiB / 1024).

| case | base | head | head vs base | `--inspect` | inspect vs head | head anon MiB | inspect anon MiB | inspect anon vs head |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| invoice-30 | 12.15M | 12.14M | -0.10% | 15.18M | +25.1% | 8.0 | 8.1 | +0.9% |
| invoice-330 | 135.47M | 135.48M | +0.00% | 168.74M | +24.6% | 16.5 | 17.4 | +5.6% |
| invoice-1650 | 687.59M | 687.22M | -0.05% | 851.69M | +23.9% | 46.7 | 52.0 | +11.5% |
| invoice-6600 | 2786.68M | 2784.17M | -0.09% | 3392.43M | +21.8% | 163.1 | 177.0 | +8.5% |
| report-12 | 17.19M | 17.19M | -0.01% | 18.64M | +8.5% | 7.8 | 7.8 | +0.3% |
| report-240 | 278.46M | 278.46M | +0.00% | 306.20M | +10.0% | 11.7 | 11.9 | +1.6% |
| html-invoice-1 | 5.47M | 5.41M | -1.05% | 6.28M | +16.0% | 7.6 | 7.6 | +0.3% |
| html-invoice-100 | 118.23M | 118.09M | -0.12% | 152.63M | +29.2% | 11.5 | 12.6 | +10.1% |
| html-invoice-500 | 602.70M | 602.64M | -0.01% | 773.15M | +28.3% | 28.2 | 36.4 | +29.1% |
| html-invoice-8000 | 9748.27M | 9746.15M | -0.02% | 12106.16M | +24.2% | 344.2 | 406.9 | +18.2% |
| invoice-logo-png | 49.37M | 49.37M | -0.02% | 60.15M | +21.8% | 9.0 | 9.2 | +2.7% |

| case | report bytes | PDF bytes | report / PDF | gzip bytes | gzip / PDF | boxes | bytes per box | gzip bytes per box |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| invoice-30 | 21,234 | 7,829 | 2.71x | 2,173 | 0.28x | 126 | 168.5 | 17.2 |
| invoice-330 | 226,884 | 23,763 | 9.55x | 17,149 | 0.72x | 1,386 | 163.7 | 12.4 |
| invoice-1650 | 1,142,108 | 93,677 | 12.19x | 76,548 | 0.82x | 6,924 | 164.9 | 11.1 |
| invoice-6600 | 3,348,495 | 356,267 | 9.40x | 217,592 | 0.61x | 20,000 (cap) | 167.4 | 10.9 |
| report-12 | 7,122 | 14,594 | 0.49x | 1,172 | 0.08x | 40 | 178.1 | 29.3 |
| report-240 | 130,974 | 101,745 | 1.29x | 10,235 | 0.10x | 784 | 167.1 | 13.1 |
| html-invoice-1 | 4,682 | 8,422 | 0.56x | 926 | 0.11x | 16 | 292.6 | 57.9 |
| html-invoice-100 | 155,909 | 16,943 | 9.20x | 11,666 | 0.69x | 727 | 214.5 | 16.0 |
| html-invoice-500 | 776,918 | 50,992 | 15.24x | 48,259 | 0.95x | 3,626 | 214.3 | 13.3 |
| html-invoice-8000 | 4,393,244 | 684,833 | 6.42x | 255,854 | 0.37x | 20,000 (cap) | 219.7 | 12.8 |
| invoice-logo-png | 48,776 | 56,598 | 0.86x | 4,364 | 0.08x | 221 | 220.7 | 19.7 |

Gzip is Python's `gzip.compress` at level 6. Bytes per box divide the whole report, tables and
diagnostics included, by the boxes listed.

- **Off-gate:** every case is within -1.05% to +0.00% of base by instructions. Target: within ±2%.
  Met. (`html-invoice-1` at -1.05% was -1.02% in Task 7's run as well.)
- **On-cost, instructions:** `invoice-330` +24.6% (Task 7: +52.5%); `html-invoice-500` +28.3%
  with the source map now included (Task 7: +39.2% without it). Target: at most +25%. Met for the
  native invoice, by a small margin; missed by 3.3 points for the HTML invoice, where recording and
  reporting the source map (a pointer, line and tag per node) is the extra work.
- **On-cost, memory:** `invoice-330` +5.6% anon peak (16.5 to 17.4 MiB); `html-invoice-500`
  +29.1% (28.2 to 36.4 MiB). Task 7 measured +56% on `invoice-1650` (46.7 to 72.7 MiB); it is now
  +11.5% (46.7 to 52.0 MiB).
- **Size:** `invoice-330` is 226,884 bytes (Task 7: 485,929), 9.55x the PDF uncompressed and 0.72x
  gzip-compressed; `html-invoice-500` is 776,918 bytes (Task 7: 1,374,102), 15.2x uncompressed and
  0.95x compressed. Target: at most 3x uncompressed. Not met, and Ruling Q records that the PDF is
  Flate-compressed, so the gzip ratio and bytes per box (about 165 for native invoices, 215 for
  HTML, 11 to 13 compressed) are the figures to track. The `nodes` table is 37% to 46% of a report:
  pointers are long and every listed node has one.
- `nodes` as an object costs 4% to 15% more than an array indexed by id would in a full report
  (84,936 against 76,768 bytes for `invoice-330`), and less when ids are sparse
  (`html-invoice-8000`, with the box cap: 2,008,842 against 2,045,934). It stays an object so a page
  range does not write a `null` for every id it skips.
