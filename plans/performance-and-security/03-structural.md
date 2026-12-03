# Phases 3, 4 and F: Structural Rewrites, Build and Chromium Fidelity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Reach ≤ 50 % of the `c05ade5` baseline in time, CPU and peak memory on every tracked case by rebuilding the layout tree, the request input and the HTML front end, adding a text fast path, and tuning the build; then move output closer to Chromium under the ratchet.

**Architecture:** One persistent layout arena per source page implements taffy's low-level traits so caches survive pagination passes. Requests are lexed by serde_json into an arena document that the tree builder reads without hashing. The HTML compiler expands declarations per rule, shares typed computed styles, and builds its DOM directly from html5ever. Every replacement keeps its predecessor under `#[cfg(test)]` as a differential oracle until the phase ends.

**Tech Stack:** Rust 1.100, taffy 0.16 (`TraversePartialTree`, `LayoutPartialTree`, `CacheTree`, `LayoutFlexboxContainer`, `LayoutBlockContainer`, `LayoutGridContainer`, `RoundTree`, `compute_root_layout`, `compute_cached_layout`, `round_layout`), HarfRust 0.12, krilla 0.8.2, html5ever 0.40, `cargo-pgo`.

**Spec:** `plans/performance-and-security/00-design.md`

## Global Constraints

- Prerequisite: plans 01 and 02 are complete, and `bench/perf/PROFILE-c05ade5.md` confirmed the stage shares.
- **GATE(level)** is the four-step verification defined in `02-quick-wins.md`. Level is `bytes` unless a task says `visual`; a `bytes` task whose bytes differ explains why and must pass `visual`.
- Each task: failing test, see it fail, implement, see it pass, GATE, commit. Differential tests compare against the previous implementation kept under `#[cfg(test)]`; Task 14 deletes those references.
- Public signatures stay: `run`, `generate`, `generate_with_images`, `generate_with_resources`, `generate_request`, `check_and_generate`, `pressjet_html::compile`, `compile_with_images`, `Compiled { body: Value, diagnostics }`.
- crates.io publishing must keep working: no `[patch]`, no git or path dependencies outside the workspace.
- `unsafe_code = "deny"`. No clock, randomness or `HashMap` iteration order may reach output.
- Keep float arithmetic order in layout and text measurement where practical, so results stay bit-identical and the byte check keeps catching accidents; where a change must reorder it, the visual check decides.

## Review Focus

- A request with duplicate object keys: the value of the last occurrence wins and the key keeps its first position, as serde_json with `preserve_order` does today.
- Numbers such as `1e400`, `-0`, `0.1` and 20-digit integers: parsed to the same `f64`/integer as serde_json with `float_roundtrip`.
- A node cut across three pages: its layout slots are reused and no stale cached size survives a change of available height.
- Text mixing ASCII with one non-ASCII character, or a face with contextual lookups: the fast path is not taken.
- An HTML document with 10 000 nested inline elements: the new `TreeSink` builds it without recursion (the same 512-level depth cap as the current HTML front end).

---

## Phase 3a: Persistent layout

### Task 1: Layout arena behind the existing pass

**Files:**
- Create: `crates/pressjet-engine/src/layout/arena.rs`
- Modify: `crates/pressjet-engine/src/layout/engine.rs:75-118,318-347,579-583` (`taffy_style`, `Pass::add`, `run_pass`, `assign`), `crates/pressjet-engine/src/layout/tree.rs` (`Node`)

**Interfaces:**
- Produces:
  ```rust
  pub struct LayoutId(u32);
  pub struct LayoutTree { /* parallel Vecs: style, cache, unrounded, final_layout, parent, children ranges, leaf */ }
  impl LayoutTree {
      pub fn new() -> Self;
      pub fn sync(&mut self, page: &mut Node, windowed: bool) -> Result<LayoutId, String>; // adds new nodes, rewrites child lists, marks changed subtrees dirty
      pub fn mark_dirty(&mut self, id: LayoutId);                                            // clears caches up the ancestor chain
      pub fn compute(&mut self, root: LayoutId, space: Size<AvailableSpace>, leaves: &[&Node], page_height: Option<f32>, page_padding: f32);
      pub fn layout(&self, id: LayoutId) -> &taffy::Layout;
  }
  ```
  `Node` gains `layout: Option<LayoutId>`. `run_pass` keeps its signature and return value and calls `sync` then `compute`; rounding uses taffy's `round_layout` exactly as `TaffyTree::compute_layout_with_measure` does.
- `PageSource` owns one `LayoutTree` for all its passes.

- [ ] Test `arena_layout_matches_taffy_tree`: for every corpus JSON fixture and 200 seeded random trees, `fingerprint` (`paginate.rs:731`) after the arena pass equals the `TaffyTree` pass (old `run_pass` kept as `run_pass_reference`).
- [ ] Test `a_second_pass_reuses_cached_sizes`: a measure-call counter on the second identical pass is zero.
- [ ] Test `cutting_a_node_invalidates_only_its_ancestors`.
- [ ] Implement. GATE(bytes). Expect `invoice-1650` `median_ms` to drop by at least 15 %.
- [ ] Commit `Keep one layout tree per source page`.

### Task 2: Windows grow from estimates

**Files:** Modify `crates/pressjet-engine/src/layout/engine.rs:256-257,544-552,733-757`.

**Interfaces:**
- Produces: `plan_windows` estimates an unmeasured child's height as the mean measured height of its already measured siblings, or `threshold / 8` when none is measured, and extends the window by doubling when `Reached.proven` (`:544-552`) is false. Output is unchanged because an unproven window is laid out again.

- [ ] Update the test at `:733-738` to assert the first window is smaller than the child count for a 400-child column, and add `estimated_windows_give_the_same_pages` using `same_with_both_reaches`.
- [ ] Implement. GATE(bytes). Expect `invoice-6600` `peak_kib` and ms-per-page growth (1.05 → 1.47 today) to flatten.
- [ ] Commit `Lay out long documents a window at a time from the first pass`.

### Task 3: Split hot and cold node data

**Files:** Modify `crates/pressjet-engine/src/layout/tree.rs` (`Node`), `crates/pressjet-engine/src/layout/style.rs` (`Style`), and their readers (`paint.rs`, `paginate.rs`, `check.rs`, `fields.rs`, `mod.rs`).

**Interfaces:**
- Produces: `Style` keeps layout fields inline and moves paint-only and rare fields (`border_color`, `radius`, `background`, `transform`, `transform_origin`, `object_position`, decoration) to `Option<Box<Paint>>`; `Node` moves `anchor`, `page_number_text`, `picture`, `vector`, `image_link`, `barcode`, `field`, `table_grid` to `Option<Box<Extras>>`. `const _: () = assert!(size_of::<Node>() <= 256);`

- [ ] Existing tests pass unchanged; add the size assertion.
- [ ] Implement. GATE(bytes). Expect `invoice-6600` `peak_kib` to drop.
- [ ] Commit `Keep layout nodes within four cache lines`.

## Phase 3b: Typed input

### Task 4: Arena document

**Files:**
- Create: `crates/pressjet-engine/src/input.rs`
- Test: same file

**Interfaces:**
- Produces:
  ```rust
  pub struct Doc<'a> { /* values: Vec<Val<'a>>, members: Vec<(Cow<'a, str>, u32)>, items: Vec<u32> */ }
  #[derive(Clone, Copy)] pub struct Ref<'d, 'a> { /* doc, index */ }
  impl<'a> Doc<'a> {
      pub fn parse(body: &'a [u8]) -> Result<Doc<'a>, serde_json::Error>; // serde_json::Deserializer + Visitor; depth limit unchanged (128)
      pub fn from_value(value: &'a serde_json::Value) -> Doc<'a>;
      pub fn root(&self) -> Ref<'_, 'a>;
  }
  impl<'d, 'a> Ref<'d, 'a> {
      pub fn get(self, key: &str) -> Option<Ref<'d, 'a>>;     // linear scan of the object's member range
      pub fn as_str(self) -> Option<&'d str>;
      pub fn as_f64(self) -> Option<f64>;
      pub fn as_i64(self) -> Option<i64>;
      pub fn as_u64(self) -> Option<u64>;
      pub fn as_bool(self) -> Option<bool>;
      pub fn is_null(self) -> bool;
      pub fn items(self) -> impl ExactSizeIterator<Item = Ref<'d, 'a>>;            // empty for non-arrays
      pub fn members(self) -> impl ExactSizeIterator<Item = (&'d str, Ref<'d, 'a>)>; // insertion order
      pub fn to_value(self) -> serde_json::Value;
  }
  ```
- Numbers are stored as serde_json's `Number` so semantics match exactly.

- [ ] Test `doc_round_trips_like_serde_json`: for every corpus JSON and 5 000 generated documents (duplicate keys, escapes, surrogate pairs, deep nesting to 128, the numbers in Review Focus), `Doc::parse(b).root().to_value() == serde_json::from_slice::<Value>(b)`, and both fail on the same invalid inputs.
- [ ] Implement. `cargo test -p pressjet-engine input::`.
- [ ] Commit `Add an arena document for requests`.

### Task 5: Build the layout tree from the arena document

**Files:** Modify `crates/pressjet-engine/src/layout/tree.rs:829-1056,1080-1117,1244` (`inspect`, `node`), `layout/style.rs`, `layout/table.rs`, `layout/table_tags.rs:30-32`, `layout/check.rs`, `layout/mod.rs:299-303`, `job.rs:54-56`, `template.rs`, `verification.rs`, `fonts.rs` (request fonts).

**Interfaces:**
- Consumes: `Doc`, `Ref` from Task 4.
- Produces: `tree::build(layout: Option<Ref<'_, '_>>, limits: &Limits, assets: Option<&ImageAssets>) -> Result<Document, String>`; the `&Value` public entry points convert with `Doc::from_value` and call the same builder; `run(body)` parses with `Doc::parse`. `inspect` reads each node's members in one pass through a `match` on the key instead of repeated `get`.

- [ ] Test `tree_from_doc_matches_tree_from_value`: the built `Document` (compared by `fingerprint` after layout, and by `check` report JSON) is identical for both paths on the corpus.
- [ ] Test `unknown_properties_are_reported_as_before` (`defects.document.json` yields a byte-identical report to `spec/fixtures/defects.report.json`).
- [ ] Implement. GATE(bytes). Expect `invoice-1650` `median_ms` −10 % or better and `invoice-6600` `peak_kib` to drop.
- [ ] Commit `Build layout trees straight from the request document`.

## Phase 3c: HTML front end

Run `golden.py check --require tree` before the full gate on each task.

### Task 6: Expand declarations once per rule

**Files:** Modify `crates/pressjet-html/src/css.rs:247-275,531-642,811-826,1120-1143`, `crates/pressjet-html/src/lib.rs:168-170`.

**Interfaces:**
- Produces: `enum Prop` (one variant per longhand in `KNOWN` plus `Custom(Rc<str>)`); `struct Rule { declarations: Rc<[(Prop, Declared)]> }` expanded when the sheet is parsed; `cascade(sheet, origin, index, declared: &mut [Declarations], order)` where `Declarations` is a `SmallVec`-free `Vec<(Prop, Declared)>` kept sorted by `Prop`, replacing `HashMap<String, Declared>`. `var()` pending values and `revert` keep their current resolution order.

- [ ] Test `cascade_matches_the_per_element_implementation`: for every HTML fixture, the resolved declaration list per element (name, value, rank) equals the old cascade's.
- [ ] Implement. GATE(bytes). Expect `html-invoice-500` `median_ms` −10 % or better.
- [ ] Commit `Expand CSS declarations when a rule is parsed`.

### Task 7: Typed, shared computed styles

**Files:** Modify `crates/pressjet-html/src/build.rs:146-196,231,329-361,1323,2071-2072,2199-2200,2252-2253,2402`.

**Interfaces:**
- Produces: `struct Computed { inherited: Rc<Inherited>, own: Vec<(Prop, Rc<str>)>, font_size: f32, .. }`; `compute` borrows the parent and clones the `Rc` when no inherited property changes; `Computed::get(&self, prop: Prop) -> Option<&str>` replaces `values.get("…")`; the `ignored_css` diagnostics are emitted in source order (today they follow `HashMap` order, `build.rs:198`).

- [ ] Test `computed_values_match_the_map_implementation` per element per property on the HTML corpus; `ignored_css_warnings_are_in_source_order`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Share inherited styles between elements`.

### Task 8: Own tree sink

**Files:** Modify `crates/pressjet-html/src/dom.rs:42-110`, `crates/pressjet-html/Cargo.toml` (remove `markup5ever_rcdom`).

**Interfaces:**
- Produces: `struct Sink` implementing `html5ever::tree_builder::TreeSink` writing into `Vec<Element>` directly; `pub fn parse(html: &str) -> (Vec<Element>, bool)` keeps its signature; element names become `html5ever::LocalName`. No recursion.

- [ ] Test `sink_matches_rcdom` (rcdom kept as a dev-dependency until Task 14): identical `Vec<Element>` for the HTML corpus plus the html5lib tree-construction cases bundled as test data for foster parenting, misnested formatting and `<template>`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Build the DOM directly from the HTML parser`.

### Task 9: Hand the compiled tree to the engine without re-reading it

**Files:** Modify `crates/pressjet-html/src/lib.rs`, `crates/pressjet-server/src/worker.rs:82,102-107`, `crates/pressjet/src/lib.rs:176-205`.

**Interfaces:**
- Consumes: `Doc::from_value` (Task 4).
- Produces: the worker's render path calls the engine with the compiled `Value` through `Doc::from_value` (no `to_string` and re-parse); `/v1/check` (`worker.rs:82`) does the same instead of serialising the body.

- [ ] Test `check_reports_are_identical_without_reserialising` on `tools/site/features/html.html`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Pass compiled HTML to the engine without serialising it`.

## Phase 3d: Text

### Task 10: Shaped-segment cache

**Files:** Modify `crates/pressjet-engine/src/layout/text.rs:548-599` (`shape_segment`), `crates/pressjet-engine/src/fonts.rs`.

**Interfaces:**
- Produces: `static SEGMENTS: Mutex<SegmentCache>`: key `(face content hash, text ≤ 64 bytes, rtl, language, features)`, value `Rc`-free `Arc<[Glyph]>` with positions relative to the segment; used only when `context` is `None`; capped at 8 MiB, evicting oldest first.

- [ ] Test `cached_segments_equal_fresh_shapes` over all corpus text segments and all 19 built-in faces; `segments_with_context_are_not_cached`; `the_cache_respects_its_byte_cap`.
- [ ] Implement. GATE(bytes).
- [ ] Commit `Cache shaped segments across documents`.

### Task 11: ASCII fast path

**Files:**
- Create: `crates/pressjet-engine/src/layout/ascii.rs`
- Modify: `crates/pressjet-engine/src/fonts.rs` (`Face`), `crates/pressjet-engine/src/layout/text.rs` (`shape_segment`)

**Interfaces:**
- Produces:
  ```rust
  pub struct AsciiTable { gid: [u16; 128], advance: [f32; 128], pairs: PairCache, eligible: bool }
  pub enum Pair { Plain, Kern(f32), Complex }
  impl AsciiTable {
      pub fn new(face: &Face) -> Self;   // eligible only if GSUB has no contextual, chained or reverse-chained lookups and GPOS has only single and pair lookups (read via skrifa/read-fonts)
      pub fn shape(&self, face: &Face, text: &str, out: &mut Vec<Glyph>) -> bool; // false = caller falls back to HarfRust
  }
  ```
  A pair's class is learned once by shaping the two-character string with HarfRust: `Plain` if two glyphs with the single-character ids and advances, `Kern(d)` if only the first advance differs by `d`, otherwise `Complex`. `shape` returns `false` on any non-printable-ASCII byte, any `Complex` pair, non-default features, letter spacing handled elsewhere, or `eligible == false`. `unsafe_to_break` is set on both glyphs of every `Kern` pair, as HarfRust reports it.

- [ ] Test `ascii_fast_path_is_glyph_identical`: for every built-in face, all 95×95 printable pairs embedded in the strings `"a{x}{y}b"`, plus every word in the corpus, the fast path output equals HarfRust's on `id`, `advance`, `x_offset`, `y_offset`, `start`, `end`, `whitespace`, `unsafe_to_break`; faces reported ineligible are listed in the test output.
- [ ] Test `ligating_pairs_fall_back` (`"ffi"` in Liberation Serif).
- [ ] Implement. GATE(bytes). Expect `report-240` `median_ms` −8 % or better.
- [ ] Commit `Shape plain ASCII runs from per-face tables`.

## Phase 3e: Glyph emission

### Task 12: Measure, then decide

**Files:** Create `bench/perf/GLYPHS.md`.

krilla 0.8.2 owns the content stream (`content` and `ContentBuilder` are `pub(crate)`), and a fork cannot be shipped (crates.io). After Tasks 1–11:

- [ ] Profile `report-240` and `invoice-1650` with `bench/perf/profile.sh`; record the share of `Surface::draw_glyphs` and its children in `GLYPHS.md`.
- [ ] Run `python3 bench/perf/check.py … --target-ratio 0.50`.
- [ ] **If every case meets 0.50:** stop; record that no writer change is needed. Open an upstream issue draft in `GLYPHS.md` describing krilla's per-glyph `Font` clone and map lookup (not filed without the owner's go-ahead).
- [ ] **If text-heavy cases miss 0.50 and `draw_glyphs` is above 25 % of them:** implement Task 13. Otherwise report the remaining profile and stop for a decision.

### Task 13 (conditional): Own page writer for the untagged profile

**Files:**
- Create: `crates/pressjet-engine/src/pdf/{mod.rs,page.rs,text.rs,font.rs,image.rs}`
- Modify: `crates/pressjet-engine/src/layout/paint.rs` (`write`), `crates/pressjet-engine/Cargo.toml` (`pdf-writer = "0.15"`, `subsetter` at the version krilla 0.8.2 uses)

**Interfaces:**
- Produces: `trait Canvas` with the operations `paint.rs` uses today (`set_fill`, `set_stroke`, `draw_path`, `push_transform`, `push_clip_path`, `push_opacity`, `pop`, `draw_image`, `draw_glyph_run(font: FontId, size: f32, glyphs: &[Glyph], origin: Point)`), implemented once over krilla `Surface` and once over `pdf::Page`; `write` picks `pdf::` only when the document has no tagging, no PDF/A or PDF/UA configuration, no form fields and no embedded files, and krilla otherwise.
- Level: **visual** (object numbering and stream bytes differ). Text extraction (`pdftotext`) must give the same text: the writer emits `ToUnicode` CMaps.

- [ ] Tests `own_writer_pages_look_identical_to_krilla` (Gate A's visual rule against krilla's output) over the corpus at 144 ppi; `own_writer_text_extracts_identically`; `scripts/check-pdf-readers.py` passes; veraPDF is not applicable (profile excluded).
- [ ] Implement. GATE(visual), then `golden.py accept-bytes`.
- [ ] Commit `Write untagged documents with the engine's own page writer`.

### Task 14: Remove the references

- [ ] Delete every `*_reference` function and the `markup5ever_rcdom` dev-dependency; keep the differential tests that compare against stored fingerprints instead (record fingerprints for the corpus in `crates/pressjet-engine/tests/fingerprints.json`).
- [ ] GATE(bytes). Commit `Drop the superseded implementations`.

## Phase 4: Build

### Task 15: PGO and LTO

**Files:** Modify `Cargo.toml` (`[profile.release]`), `scripts/build-binary.sh`, `Dockerfile`, `.github/workflows/release.yml:117-129`. Create `bench/perf/pgo-workload.sh`.

**Interfaces:**
- Produces: `pgo-workload.sh <pressjet-bin>` renders every corpus fixture 20 times; release builds run `cargo pgo build`, the workload, then `cargo pgo optimize` for `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` (profile gathered under qemu or on a native runner) and the glibc image; `lto = "fat"` is adopted only if it beats `thin` by 2 % on `invoice-1650`.

- [ ] GATE(bytes): PGO must not change output.
- [ ] Record gains in `bench/perf/BUILD.md`. Commit `Build release binaries with profile-guided optimization`.

### Task 16: Final measurement

- [ ] `bench/perf/run.sh` then `check.py --target-ratio 0.50`; run `bench/compare.py --both-inputs --rows 1 100 500 --samples 21` and `bench/bench.py throughput --clients 1 4 16 --seconds 60` against the baseline image.
- [ ] Write `bench/perf/RESULT.md`: every case, baseline, result, ratio; cases above 0.50 named with their remaining profile.
- [ ] Update `CHANGELOG.md` and `docs/self-hosting.md` (new settings). Commit `Report performance against release/beta-8`.

## Phase F: Closer to Chromium

Input: the worst fixtures from `bench/fidelity/README.md` (plan 01, Task 5) and the divergences in `docs/html.md:98-117`. One task per divergence, in descending `strict` score. Expected order, to be confirmed by the measured table: automatic table column widths, table page breaks, mixed-font baselines, inline image alignment.

For each:
- [ ] Add a minimal fixture isolating the divergence to the corpus (`chromium: true`) and record its score.
- [ ] Write an engine or `pressjet-html` test asserting the Chromium geometry (word boxes from the reference PDF, within 0.5 pt).
- [ ] Implement.
- [ ] `chromium.py check` passes, the target fixture's `tolerant` and `word_delta_pt` improve, and no other fixture looks further from Chromium.
- [ ] `golden.py accept-visual --fixture <id> --reason "<divergence>"` for each fixture that now looks different from its baseline; attach the review images to the PR and list the fixtures in the commit body. `chromium.py ratchet`.
- [ ] Perf check: no case regresses by more than 3 %.
- [ ] Commit `Match Chromium for <divergence>`; update `docs/html.md`.

A divergence whose fix would raise another fixture's score is left open and documented with both scores.
