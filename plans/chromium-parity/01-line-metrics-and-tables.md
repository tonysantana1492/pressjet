# Phase 1: line metrics and tables

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or
> superpowers:executing-plans. Read `README.md` in this folder first.

**Goal:** HTML text has Chromium's line heights and HTML tables have Chromium's column widths,
fonts and page breaks, with native documents unchanged.

**Architecture:** Port four pieces from `held/chromium-metrics` onto a fresh branch from `main`.
Line rounding becomes a document property the HTML compiler sets, instead of the engine's
default. Automatic table layout moves out of `engine.rs` into `layout/table_auto.rs`.

**Tech stack:** Rust, taffy 0.16 flexbox, `bench/fidelity`.

**Spec:** `plans/chromium-parity/README.md`; source to port: `git show held/chromium-metrics:<path>`.

## Global constraints

- Branch `feat/chromium-line-metrics` from `main` after phase 0 is merged.
- Do not `git rebase` or `git merge` the held branch; read from it with `git show`.
- A native document without `lineMetrics` renders the same bytes as on `main`
  (`golden.py check --require bytes` for every `json`/`template` fixture).
- One CSS pixel is 0.75 pt. Chromium rounds ascent, descent and line gap each to whole pixels.
- The flex factors of an automatic table cell are: basis = max-content, grow = max-content,
  shrink = 1000 × (max − min) / max, minimum width = min-content.

## Review focus

- **A native document that sets nothing:** same bytes. Pinned by Task 1's test and Gate A bytes.
- **A font size where rounding goes to zero** (line gap of 0.3 px): the gap is 0, not negative,
  and ascent + descent is never 0 for a size ≥ 1 pt. Pinned in Task 1.
- **A table with 5 000 rows:** measuring min and max of every cell must not make it quadratic.
  Pinned in Task 3 (`speed` budget and the measured-cell cap).
- **A table inside a table inside a flex item:** the inner table's columns are measured from its
  own cells only. Pinned in Task 3.
- **A cell with one unbreakable 400-pt word in a 300-pt table:** the table overflows as in
  Chromium and the page shrinks to fit (`shrinkToFit`), instead of the word being cut. Pinned in Task 3.

---

### Task 1: `lineMetrics` — whole-pixel line metrics as a document property

**Files:**
- Modify: `crates/pressjet-engine/src/layout/text.rs` (add `pixel_metrics`; use it where a span's ascent, descent and gap are read, about line 476 on the held branch)
- Modify: `crates/pressjet-engine/src/layout/style.rs` (inherited `pixel_metrics: bool`), `layout/tree.rs` (read the document property, set it on the root style; `Span.pixel_metrics`)
- Modify: `crates/pressjet-html/src/lib.rs` (the compiled document sets `"lineMetrics": "pixel"`)
- Modify: `spec/document.schema.json`, `docs/document-format.md`, `docs/html.md`, `CHANGELOG.md`, the four SDKs (README rule 5; document property, like `shrinkToFit`)
- Test: `crates/pressjet-engine/src/layout/mod.rs` (`mod chromium_parity`), `crates/pressjet-html/src/lib.rs` tests

**Interfaces:**
- Produces: document property `lineMetrics: "font" | "pixel"` (default `"font"`);
  `pub(super) fn pixel_metrics(face: &crate::fonts::Face, size: f32) -> (f32, f32, f32)` returning
  (ascent, descent as a positive number, line gap) in points.

- [ ] **Step 1: Failing tests** in `chromium_parity`:
  - `pixel_line_metrics_round_each_metric_to_a_whole_pixel`: for Liberation Sans at 10.5 px
    (7.875 pt), `pixel_metrics` returns values `v` with `(v / 0.75).fract() == 0.0` for all three.
  - `a_document_without_line_metrics_keeps_the_font_s_own`: two native documents, one with
    `"lineMetrics": "font"` and one without the key, render identical bytes; with `"pixel"` the
    second line's top differs.
  - `pixel_line_metrics_never_collapse_a_line`: at 1 pt, ascent + descent > 0 and gap ≥ 0.
  - In `pressjet-html`: `the_compiled_document_asks_for_pixel_line_metrics`:
    `compiled("<p>x</p>").0["properties"]["lineMetrics"] == "pixel"`.
- [ ] **Step 2:** Run them — expected: FAIL (`pixel_metrics` not found / property refused).
- [ ] **Step 3:** Implement. `pixel_metrics` is the held function verbatim. The property is
      refused with the usual unknown-value diagnostic for anything but the two strings.
- [ ] **Step 4:** Tests pass; `cargo test --workspace` passes after updating the HTML-derived
      inspection fixtures with `PRESSJET_UPDATE_GOLDEN=1` (only files under
      `spec/fixtures/inspection` whose source is HTML may change; a native one changing is a bug).
- [ ] **Step 5:** Finish the property in the seven places; run the four SDK suites.
- [ ] **Step 6:** Commit: `feat(engine): whole-pixel line metrics as a document property, set by HTML`.

### Task 2: Quirks-mode table font reset

**Files:**
- Modify: `crates/pressjet-html/src/css.rs` (`QUIRKS`)
- Test: `crates/pressjet-html/src/lib.rs`

- [ ] **Step 1: Failing test** `a_quirks_table_does_not_inherit_the_font`: no doctype,
      `body { font: italic bold 12px/2 serif; text-align: center }` and a `<table>` — the cell's
      text style has `fontSize` 12 (16 px), `fontWeight` normal, no italic, `lineHeight` normal,
      `textAlign` start. The same HTML with `<!doctype html>` inherits all five.
- [ ] **Step 2:** Run — FAIL. **Step 3:** Add to `QUIRKS`:
      `table { white-space: normal; line-height: normal; font-weight: normal; font-size: medium; font-style: normal; text-align: start }`.
- [ ] **Step 4:** PASS. Commit: `fix(html): reset a table's font in quirks mode, as Chromium does`.

### Task 3: Automatic table layout in its own module

**Files:**
- Create: `crates/pressjet-engine/src/layout/table_auto.rs`
- Modify: `crates/pressjet-engine/src/layout/engine.rs` (`Pass::add_row` calls into it), `layout/tree.rs` (`auto_table: Measured<…>`, `span`, property `autoTableColumns`), `layout/mod.rs` (`mod table_auto;`)
- Modify: `crates/pressjet-html/src/build.rs` (`table()`: a `table-layout: auto` table with no column widths sets `autoTableColumns` and wraps itself with `alignSelf: flex-start` and `maxWidth: 100%`)
- Modify: the seven places for `autoTableColumns` (view property, boolean)
- Test: `layout/mod.rs` `chromium_parity`; `pressjet-html/src/lib.rs`

**Interfaces:**
- Consumes: `content_width(node: &Node, space: AvailableSpace) -> f32` (already in `engine.rs`; make it `pub(super)`).
- Produces, in `table_auto.rs`:
  `pub(super) fn columns(table: &Node) -> Rc<[(f32, f32)]>` (min-content, max-content per column, from cells with `span == 1`) and
  `pub(super) fn size_cell(cell: &Node, columns: &[(f32, f32)], style: &mut taffy::Style)`.

- [ ] **Step 1: Failing tests** in `chromium_parity`:
  - `an_automatic_table_gives_each_column_its_widest_content_when_it_fits`: cells `"a"` and
    `"a much longer cell"` in a 500-pt page: the table is as wide as both max-contents plus padding, not 500 pt.
  - `an_automatic_table_short_of_room_shrinks_columns_by_their_slack`: the same in a 120-pt box:
    column 1 keeps its min-content, the table is 120 pt wide, no cell is narrower than its longest word.
  - `a_spanning_cell_shares_the_columns_it_spans`: a `span: 2` cell is as wide as the two columns under it.
  - `a_nested_automatic_table_measures_only_its_own_cells`.
  - `an_unbreakable_word_wider_than_the_table_overflows_it`: the cell is 400 pt wide in a 300-pt table.
- [ ] **Step 2:** FAIL. **Step 3:** Port `table_columns` → `columns` and `size_table_cell` →
      `size_cell` from the held `engine.rs`. One change from the held code: `columns` measures at
      most the first 2 000 cells of a table (`const MEASURED_CELLS: usize = 2000`) and the result
      is cached on the node (`Measured`), so a pass that lays the table out again per page does
      not measure again.
      *Correction (review):* the `MEASURED_CELLS` cap was dropped. It made a 5 000-row table 190
      pages against Chromium's 117; the cached `Measured` alone keeps the measure linear (every
      cell once).
- [ ] **Step 4:** PASS. Time a 5 000-row automatic HTML table (generate it in the scratch directory;
      `time pressjet render`, `taskset -c 0`, best of 5) on `main` and on the branch: under 1.5×.
      Record both numbers in the PR.
- [ ] **Step 5:** Compiler test `an_auto_table_asks_for_automatic_columns` and
      `a_table_with_fixed_layout_or_column_widths_keeps_its_tracks`; implement in `table()`.
- [ ] **Step 6:** Seven places, SDK suites. Commit: `feat(engine): automatic table layout by min and max content`.

### Task 4: Break after a hyphen before a digit

**Files:** Modify `crates/pressjet-engine/src/layout/text.rs` (`find_breaks`); test in its `mod tests`.

- [ ] **Step 1: Failing test** `a_line_breaks_after_a_hyphen_before_a_digit`: `"E-302"` and
      `"12-34"` have an opportunity after `-`; `"well-known"` keeps its Unicode one; `"-5"` and
      `"a -5"` (hyphen after a space or at the start) gain none.
- [ ] **Step 2:** FAIL. **Step 3:** Port the `hyphens` block of the held `find_breaks`. This one
      applies to native documents too only where UAX #14 already allowed the break; assert with
      Gate A bytes. If a native fixture changes, gate it on `pixel_metrics` (the HTML flag) and say so in the PR.
- [ ] **Step 4:** PASS. Commit: `fix(engine): break after a hyphen before a digit, as Chromium does`.

### Task 5: Table page breaks as Chromium

**Files:** Modify `crates/pressjet-engine/src/layout/paginate.rs` (`tears_row`, `plan_cut`), `crates/pressjet-html/src/build.rs` (`table()`); test in `paginate.rs` `mod tests`.

- [ ] **Step 1:** Score `table-long-cells` and `table-page-break` (`chromium.py score`) and write
      down, per page, the first and last row in Pressjet and in the reference.
- [ ] **Step 2:** For each difference write one failing test named for the rule, from this list
      (Chromium's behaviour; skip a rule the engine already follows):
      a row is not split unless it is taller than a page; a `thead` repeats on every page and a
      `tfoot` at the bottom of each; a `thead` is not left alone at the foot of a page (the first
      body row stays with it); `break-inside: avoid` on `tr`; a row split across pages keeps each
      cell's borders open at the cut.
      *Correction (review):* the first rule is wrong for Chromium 156, which splits short rows
      too (a probe split a row far shorter than a page, borders open at the cut); it was not
      implemented.
- [ ] **Step 3:** Implement each, one commit per rule.
- [ ] **Step 4:** `table-long-cells` and `table-page-break` have Chromium's page count and the
      same first row on every page.

### Task 6: Gates and the PR

- [ ] **Step 1:** README's definition of done. Expected Gate A result: every `html` fixture moves
      (lines are taller); accept each with its reason after comparing with the reference;
      `json`/`template` fixtures pass on bytes.
- [ ] **Step 2:** Gate B `check`: `table-80-rows` (the fixture that failed when the reset was
      tried alone) must be at or under 2.9892 %. Then `ratchet`.
- [ ] **Step 3:** Add the phase's column to `SCOREBOARD.md`. Update the PR description with the
      before/after of `line-height-normal`, `table-*` and `break-hyphen-digit`.
