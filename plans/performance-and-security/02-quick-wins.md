# Phase 2: Quick Wins Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove repeated and wasted work on the render path without changing any data structure's public shape, for roughly −20–25 % time on JSON, −30 % on HTML and −50 % peak memory on small documents.

**Architecture:** Each task is a local change behind an unchanged interface. Output is expected to stay byte-identical; where it does not, it must look the same (Gate A) and be no further from Chromium (Gate B).

**Tech Stack:** Rust 1.100, taffy 0.16, HarfRust 0.12, krilla 0.8.2, serde_json, html5ever 0.40.

**Spec:** `plans/performance-and-security/00-design.md`

## Global Constraints

- Every task ends with the same verification, referred to below as **GATE(level)**:
  1. `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
  2. `scripts/build-binary.sh && bench/fidelity/run.sh golden.py check target/static/release/pressjet --require <level>`
  3. `bench/fidelity/run.sh chromium.py check target/static/release/pressjet`
  4. `bench/perf/run.sh /tmp/candidate.json && python3 bench/perf/check.py bench/perf/baseline-c05ade5.json /tmp/candidate.json`
- Every task follows: write the named failing test, run it and see it fail, implement, run it and see it pass, GATE, commit. Steps below list only what is specific.
- Level is `bytes` for every task in this plan. If bytes differ, the task finds out why, states it in the commit body, and must pass `--require visual`; a visual failure stops the task.
- `unsafe_code = "deny"`; no new dependencies except where a task names one.
- No public signature of `pressjet-engine`, `pressjet-html` or `pressjet` changes.
- Record each task's measured effect (ms and KiB per case) in its commit message body.

## Review Focus

- A request font identical to a built-in face (same bytes): after Task 1 it must still resolve to the request's copy first, as today.
- A document whose only text is the page-number footer (Task 3): the footer still updates on every page, including `{totalPages}` going from one to two digits and changing the footer's width.
- A worker replaced by the recycler (Task 13) while a job is queued for it: the job runs on another worker and is not answered 502.
- The same PNG bytes used with different `interpolate` settings (Task 8): two cache entries, not one.
- HTML with zero author stylesheets (Task 11): marker attributes that the user-agent sheet relies on are still produced.

---

## Engine

### Task 1: Built-in fonts are static and loaded per face

**Files:** Modify `crates/pressjet-engine/src/fonts.rs:320-340` (loader), `:180-240` (`Face` construction). Test in the same file.

**Interfaces:**
- Produces: `enum FontBytes { Static(&'static [u8]), Shared(Arc<[u8]>) }` implementing `AsRef<[u8]> + Clone + Send + Sync`; built-in faces live in `static FACES: [OnceLock<Face>; 19]` indexed by position in `SOURCES`, initialised on first resolve of that face. Request-font paths keep `Shared`.

- [ ] Test `built_in_faces_load_one_at_a_time`: after resolving only `Archivo` regular, exactly one of the 19 cells is initialised.
- [ ] Test `built_in_bytes_are_not_copied`: the face's data pointer equals the `SOURCES` entry's pointer.
- [ ] Implement; krilla receives `Data::from(Arc::new(bytes))` over the static slice (krilla `Font::new(data: Data, index: u32)`).
- [ ] GATE(bytes). Expect `invoice-30` `peak_kib` to drop by at least 5 000.
- [ ] Commit `Load built-in fonts from static data, one face at a time`.

### Task 2: Reuse the shaper and its buffer

**Files:** Modify `crates/pressjet-engine/src/fonts.rs:105-108` (`face.shaper()`), `:502-531` (`shape_run`).

**Interfaces:**
- Produces: the `Shaper` is built once per face inside the existing `self_cell` dependent; `shape_run` takes its `UnicodeBuffer` from a thread-local slot and returns the cleared buffer (`GlyphBuffer::clear()`) to it; plans for non-Latin scripts are cached per face in a small map keyed by `(script, direction, language)`.

- [ ] Extend `repeated_shapes_match_fresh_plans_across_faces_and_scripts` (`fonts.rs:774`) with `reused_buffers_match_fresh_buffers`: 1 000 mixed-script strings shaped through the reused buffer equal the same strings shaped with a fresh buffer and fresh shaper, field by field.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Reuse HarfRust shapers and buffers across runs`.

### Task 3: Page numbers relayout only what changed

**Files:** Modify `crates/pressjet-engine/src/layout/paginate.rs:590-626`, `crates/pressjet-engine/src/layout/tree.rs:567-575`, `crates/pressjet-engine/src/layout/engine.rs:689-695`.

**Interfaces:**
- Produces: `Node::set_page_number_text(&mut self, text: &str) -> bool` returns `false` and keeps the existing `TextBlock` when the text is unchanged; `number_pages` relayouts the page only when a numbered node is in flow and its measured size changed, otherwise it re-breaks lines in that node alone.

- [ ] Test `an_absolute_footer_is_numbered_without_relayout`: a counter on `run_pass` (test-only) shows one layout for a one-page document with an absolute footer; `fingerprint` (`paginate.rs:731`) of the pages equals the fingerprint from the current implementation kept as `number_pages_reference` under `#[cfg(test)]`.
- [ ] Test `an_in_flow_page_number_that_grows_still_relayouts`: 9 → 10 pages widens the footer and the fingerprint matches the reference.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Number pages without laying the page out again`.

### Task 4: `plan_windows` stops rescanning

**Files:** Modify `crates/pressjet-engine/src/layout/engine.rs:218-301`.

**Interfaces:**
- Produces: `Node` gains two cached flags computed once in `tree::build`: `all_children_measured_hint: bool` and `last_fixed_or_absolute: Option<u32>`; pagination updates them when it moves children.

- [ ] Test `window_plans_match_the_scanning_implementation` over `same_with_both_reaches` (`paginate.rs:777`) inputs: plans equal the old function kept under `#[cfg(test)]`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Cache the scans behind window planning`.

### Task 5: Trim taffy features

**Files:** Modify `crates/pressjet-engine/Cargo.toml` (`taffy`).

- [ ] Set `taffy = { version = "0.16", default-features = false, features = ["std", "taffy_tree", "flexbox", "flexbox_balance", "grid", "block_layout", "content_size"] }` (drops `calc`, `float_layout`, `detailed_layout_info`).
- [ ] GATE(bytes). If bytes differ, run the visual check; restore a feature only if it causes a visible difference, and record which in the commit.
- [ ] Commit `Build taffy without the features the engine does not use`.

### Task 6: Free the request tree before layout

**Files:** Modify `crates/pressjet-engine/src/job.rs:54-56`, `crates/pressjet-engine/src/layout/mod.rs:299-303`, `crates/pressjet-engine/src/layout/table.rs:31`.

**Interfaces:**
- Produces: `job::run` drops the parsed `Value` as soon as `tree::build` returns; `table::rewrite(layout: &Value) -> Cow<'_, Value>` clones only when a table exists, and only table subtrees.

- [ ] Test `a_document_without_tables_is_not_cloned`: `rewrite` returns `Cow::Borrowed`.
- [ ] Test `table_rewrite_equals_the_cloning_implementation` on `lease.document.json` and a rowSpan table.
- [ ] Implement. GATE(bytes). Expect `invoice-6600` `peak_kib` to drop.
- [ ] Commit `Release the request tree once the layout tree exists`.

### Task 7: Painting reuses its glyph buffer

**Files:** Modify `crates/pressjet-engine/src/layout/text.rs:46-58,567` (`Glyph`), `crates/pressjet-engine/src/layout/paint.rs:511-598`, `crates/pressjet-engine/src/flow.rs:477`.

**Interfaces:**
- Produces: `Glyph` gains `control: bool` set where `text.rs:567` computes it (size stays 28 B); `paint_text` fills a scratch `Vec<KrillaGlyph>` owned by the paint context and clears it between runs.

- [ ] Test `glyph_control_flag_matches_recomputation` over the corpus texts.
- [ ] Add `const _: () = assert!(std::mem::size_of::<Glyph>() == 28);`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Reuse the glyph buffer while painting text`.

### Task 8: Decoded images are cached per process

**Files:** Modify `crates/pressjet-engine/src/images.rs:116-149`, `crates/pressjet-engine/src/layout/tree.rs:745-806`.

**Interfaces:**
- Produces: `static IMAGES: Mutex<ImageCache>`, LRU keyed by `(sha256 of bytes, interpolate)`, capped at 32 MiB of source bytes and 64 entries, holding the krilla `Image`; entries above 4 MiB are not cached. The comment at `images.rs:116-117` is corrected to say decoding happens in `tree::build`.

- [ ] Tests `the_same_png_is_decoded_once_across_documents` (decode counter), `interpolation_is_part_of_the_key`, `the_cache_never_exceeds_its_byte_cap`.
- [ ] Implement. GATE(bytes). Expect `invoice-logo-png` `median_ms` to drop.
- [ ] Commit `Cache decoded images across documents`.

### Task 9: Text is stored once

**Files:** Modify `crates/pressjet-engine/src/layout/tree.rs:223,262,780`, `crates/pressjet-engine/src/layout/engine.rs:381,526`.

**Interfaces:**
- Produces: `Shaped::new` takes the spans by value from the `TextBlock` (no `spans.clone()`); `Node.lines` becomes `Rc<[Line]>` shared with `TextBlock.broken` instead of a cloned `Vec<Line>`; the paragraph dedupe key hashes the text instead of storing a second copy.

- [ ] Existing layout fingerprint tests must pass unchanged; add `lines_are_shared_not_copied` (`Rc::ptr_eq`).
- [ ] Implement. GATE(bytes).
- [ ] Commit `Keep one copy of text and broken lines`.

## HTML

Tasks 10–12 touch `pressjet-html` only: run `golden.py check --require tree` first, then the full GATE(bytes).

### Task 10: Build nodes by move

**Files:** Modify `crates/pressjet-html/src/build.rs:539-541,1087,1385,1578-1616`, `crates/pressjet-html/src/lib.rs:433,438,90-99,783-784`.

**Interfaces:**
- Produces: `fn node(kind: &str, properties: Map<String, Value>, children: Vec<Value>) -> Value` builds a `Map` with three `insert` calls in the order `type`, `properties`, `children`; no `json!` receives an owned `Map`, `Vec` or `String` by reference anywhere in the crate; image data moves into the tree once.

- [ ] Test `node_preserves_key_order`: serialised output equals `{"type":…,"properties":…,"children":…}`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Build the compiled tree by move`.

### Task 11: Sibling passes are linear

**Files:** Modify `crates/pressjet-html/src/selectors.rs:229-289`, `crates/pressjet-html/src/build.rs:2169-2194`.

**Interfaces:**
- Produces: `selectors::mark` makes one pass per parent with per-tag counters; `item_number` reads a per-parent running counter computed once.

- [ ] Test `marking_matches_the_quadratic_implementation` (old function kept under `#[cfg(test)]`) on 2 000 mixed siblings; test `list_numbers_match` with `start`, `value` and `reversed`.
- [ ] Implement. GATE(bytes). Expect `html-invoice-8000` `median_ms` to drop by at least 25 %.
- [ ] Commit `Mark siblings and number list items in one pass`.

### Task 12: Parse shared inputs once

**Files:** Modify `crates/pressjet-html/src/lib.rs:172`, `crates/pressjet-html/src/svg.rs:5-29`, `crates/pressjet-html/src/build.rs:1557-1562`.

**Interfaces:**
- Produces: the user-agent stylesheet is parsed once per thread (`thread_local!` holding `StyleSheet<'static>`); `Context` gains `svg_memo: HashMap<[u8; 32], Rc<str>>` keyed by SHA-256 of markup plus target size, so a repeated inline SVG is rasterised once per document.

- [ ] Tests `a_repeated_svg_is_rasterised_once` (counter), `svg_pixel_budget_is_charged_once_per_distinct_image_and_still_enforced`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Parse the user-agent sheet and repeated SVGs once`.

## Server

### Task 13: Recycle workers that grew

**Files:** Modify `crates/pressjet-server/src/pool.rs:393-403,614-616`, `crates/pressjet-server/src/config.rs`, `docs/self-hosting.md`. Test in `crates/pressjet-server/tests/service.rs`.

**Interfaces:**
- Produces: `PRESSJET_WORKER_RECYCLE_RSS_MIB` (default `96`, `0` disables); after a job the pool reads resident pages from `/proc/<pid>/statm` and, above the threshold, drops the worker and spawns its replacement before returning the slot. `Pool::warm` additionally runs one built-in one-node render per worker.

- [ ] Test `a_worker_above_the_threshold_is_replaced` (threshold 1 MiB: the worker pid changes after one job); `recycling_does_not_fail_queued_jobs` (8 concurrent jobs, all 200).
- [ ] Implement. GATE(bytes).
- [ ] Commit `Replace workers whose memory grew past a threshold`.

### Task 14: Probe the request once

**Files:** Modify `crates/pressjet-server/src/pool.rs:52-56,526,538`, `crates/pressjet-server/src/server.rs:458-460`, `crates/pressjet-server/src/server/jobs.rs:204-207`.

**Interfaces:**
- Produces: `fn requested_engine(body: &[u8]) -> Option<EngineKind>` deserialising `struct Probe<'a> { #[serde(borrow)] engine: Option<&'a str> }` (other fields ignored, no tree built); the result is computed once in the handler and carried in `Payload { engine: Option<EngineKind>, .. }`.

- [ ] Tests `the_probe_agrees_with_the_tree_parse` on bodies with `engine` first, last, absent, non-string, and on invalid JSON; `a_body_is_probed_once_per_request` (counter).
- [ ] Implement. GATE(bytes).
- [ ] Commit `Read the engine choice without parsing the body into a tree`.

### Task 15: Choose the allocator by measurement

**Files:** Modify `crates/pressjet-server/src/main.rs:14-17`, `crates/pressjet-server/Cargo.toml`, `THIRD-PARTY-LICENSES.txt` (via `scripts/third-party-licenses.sh`), `deny.toml` if needed. Create `bench/perf/ALLOCATOR.md`.

- [ ] Build three musl binaries: dlmalloc (current), mimalloc (`mimalloc = { version = "0.1", default-features = false }`), musl default; and the glibc Docker image with and without mimalloc. Run `bench/perf/run.sh` and `bench/bench.py throughput --clients 1 4 16 --seconds 20` for each; record the table in `ALLOCATOR.md`.
- [ ] Decision rule: adopt mimalloc on every non-wasm target if `invoice-1650` `cpu_ms` improves by at least 5 % over the current allocator on that target and no case's `peak_kib` grows by more than 10 %; otherwise keep the current setup and record why.
- [ ] GATE(bytes).
- [ ] Commit `Choose the global allocator from measurements`.

### Task 16: Result frames without extra writes and zero fills

**Files:** Modify `crates/pressjet-server/src/protocol.rs:102-108,182-185`, `crates/pressjet-server/src/pool.rs:284-291`, `crates/pressjet-server/src/worker.rs:139-140`.

**Interfaces:**
- Produces: `write_result` emits header, payload and trailer with one `write_vectored` loop; readers use `Vec::with_capacity(length)` plus `Read::take(length).read_to_end` instead of `vec![0u8; length]`, keeping `check_result_frame` (`pool.rs:201-211`) before any allocation.

- [ ] Tests `a_large_result_round_trips`, `a_short_read_is_an_error_not_a_truncated_pdf`, `an_oversized_length_is_refused_before_allocating`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Send result frames in one write and read them without zero fill`.

### Task 17: Request-path allocations

**Files:** Modify `crates/pressjet-server/src/server.rs:152,362`, `crates/pressjet-server/src/pool.rs:155-160`.

**Interfaces:**
- Produces: the request id is hex-encoded into a fixed `[u8; 24]` buffer; handlers borrow the headers they read instead of cloning the `HeaderMap`; cache expiry runs at most once per second.

- [ ] Tests: existing `service.rs` suite; add `request_ids_are_24_lowercase_hex`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Trim per-request allocations in the server`.

## Exit check

- [ ] `python3 bench/perf/check.py bench/perf/baseline-c05ade5.json /tmp/candidate.json --target-ratio 0.85` reports which cases are already under 85 %; write the table to `bench/perf/PHASE-2.md`. This phase has no pass/fail target; plan 03 carries the 50 % target.
