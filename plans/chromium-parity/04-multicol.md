# Phase 4: multi-column layout

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or
> superpowers:executing-plans. Read `README.md` in this folder first.

**Goal:** `column-count`, `column-width`, `column-gap`, `column-rule`, `column-fill` and
`column-span: all` lay content out in balanced columns that continue across pages, as Chromium prints them.

**Architecture:** A column box is a small page: its content is laid out once at the column
width, then cut into column-high pieces by the cut machinery pagination already has
(`plan_cut`, `cut_view`, `cut_text` in `paginate.rs`), and the pieces are placed side by side.
The new module `layout/columns.rs` owns the widths, the balancing and the placing; it adds no
second fragmentation algorithm.

**Tech stack:** Rust; no new dependency.

**Spec:** `plans/chromium-parity/README.md`; CSS Multi-column Layout Level 1 §3 (widths), §7 (filling), §6 (spanning).

## Global constraints

- Branch `feat/multicol` from `main` after phase 1.
- View property, exactly: `columns: { "count"?: 1–32, "width"?: points > 0, "gap"?: points ≥ 0 (default 1em of the view's font), "rule"?: "<width> <style> <color>", "fill"?: "balance" | "auto" (default "balance") }`; at least one of `count` and `width`. Block property `columnSpan: "all"`.
- Used count and width, with `W` the box's content width (CSS §3.4): only `count` → `N = count`;
  only `width` → `N = max(1, floor((W + gap) / (width + gap)))`; both → `N = min(count, that)`.
  Column width = `(W − (N − 1) × gap) / N`.
- Balancing: the smallest column height `h` at which the content cut into pieces of height ≤ `h`
  gives at most `N` pieces; found by bisection between `H / N` and `H` (`H` the content's height in
  one column), at most 12 cuts of the content, stopping within 0.5 pt.
- On a page with less room than the balanced height, and with `fill: "auto"`, columns take the
  room left on the page and the rest continues in a new row of columns on the next page.
- Columns do not nest in this phase: a `columns` view inside another is refused with a diagnostic.
- A native document without `columns` renders the same bytes.

## Decisions

- **Inside native columns, `break: true` breaks the column and `break: "page"` the page (Task 3).**
  `break: true` on a node inside a `columns` view starts the next column; in the last column, it
  starts a new row of columns on the next page (CSS §8.2). `break: "page"` ends the row of
  columns there (what comes before it is balanced, as at the end of the columns) and the rest
  goes on in a new row on the next page; outside columns it is `true`. Like a spanner, it splits
  the view into rows when the tree is built (`columns::split_rows`), so a fill never meets one.
  It stays in the engine, the schemas and the SDKs for authors of native documents who want it.
- **In HTML, a page break inside columns is ignored and reported (Task 4).** Chromium 156 prints
  `break-before` and `break-after: page`, `left`, `right`, `recto` and `verso` (and
  `page-break-*: always`) inside a multicol as if they were not there. An earlier version of this
  plan said that it breaks the page, which is wrong. Tony's decision of 2026-12-15: do the same,
  and say so with the diagnostic `html-multicol-page-break`, which points to
  `break-before: column`. The exceptions are Chromium's too: `break-before` on a direct
  `column-span: all` block breaks the page (compiled to `break: "page"`, with `breakSide`), and
  so do page breaks between the blocks inside one, which is not in the columns. `break-after` on
  it is ignored and reported. `break-before/after: column` compiles to `break: true`.
- **Across pages, columns fill the room the page leaves (Task 3).** Whatever `fill` says, a
  columns view taller than that room is filled column by column to it, and the rest goes on in
  a new row of columns on the next page. Only the last row is balanced. This is how Chromium
  prints: it balances and then caps the column height at the space left. When nothing of the
  content fits the room (a line, the orphans of a paragraph, a `keepTogether` block that fits an
  empty page) and content precedes the view on the page, the view moves on whole, as a
  paragraph does.
- **Only a child of the columns view spans (Task 3).** A `columnSpan: "all"` block deeper in
  the content stays in its column.

## Review focus

- **Content shorter than one line per column** (two lines, three columns): two columns used, no empty-height box, no division by zero. Task 2.
- **An unbreakable block taller than the balanced height** (an image, a `keepTogether` view): it sets the columns' height; the others balance under it. Task 2.
- **A heading with `keepWithNext` at the foot of a column:** moves to the next column, as at the foot of a page. Task 2.
- **A column box that starts near the bottom of a page:** fills what is left, then continues; it does not jump whole to the next page. Task 3.
- **Footnote calls inside columns:** the note goes to the page's footnote area, once. Task 3.

---

### Task 1: The property and the column geometry

**Files:**
- Create: `crates/pressjet-engine/src/layout/columns.rs`
- Modify: `layout/tree.rs` (read `columns`, `columnSpan`; `Node.columns: Option<Rc<Columns>>`), `layout/mod.rs`; the seven places (view property `columns`, block property `columnSpan`)
- Test: `layout/columns.rs` `mod tests`

**Interfaces:**
- Produces: `pub(super) struct Columns { pub count: Option<u8>, pub width: Option<f32>, pub gap: Option<f32>, pub rule: Option<Border>, pub fill: Fill }`,
  `pub(super) enum Fill { Balance, Auto }`,
  `pub(super) fn used(columns: &Columns, content_width: f32, em: f32) -> (usize, f32, f32)` returning (count, column width, gap).

- [ ] **Step 1: Failing tests:** `count_alone_divides_the_width` (W 500, count 3, gap 25 → (3, 150, 25));
      `width_alone_fits_as_many_as_it_can` (W 500, width 150, gap 25 → (3, 150, 25); W 300 → (1, 300, 25));
      `both_take_the_smaller_count` (count 5, width 150, W 500 → 3); `the_default_gap_is_one_em`;
      `columns_past_32_or_without_count_and_width_are_refused`; `nested_columns_are_refused`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS. **Step 5:** Seven places; SDK suites.
- [ ] **Step 6:** Commit: `feat(engine): the columns property and its geometry`.

### Task 2: Filling and balancing on one page

**Files:**
- Modify: `layout/columns.rs`, `layout/engine.rs` (a `columns` view is added to the pass as a leaf whose measured height is the columns' height; its content is laid out by a pass of its own at the column width), `layout/paginate.rs` (make `plan_cut` and `cut_view` `pub(super)` with a `room` argument that is a column's height), `layout/paint.rs` (the rule between columns)
- Test: `layout/mod.rs` `chromium_parity`

**Interfaces:**
- Consumes: `used`; `paginate::plan_cut`, `paginate::cut_view`.
- Produces: `pub(super) fn fill(content: Node, count: usize, height: f32) -> (Vec<Node>, Option<Node>)`
  (the pieces for up to `count` columns of `height`, and what is left);
  `pub(super) fn balanced_height(content: &Node, count: usize) -> f32`;
  `pub(super) fn place(pieces: Vec<Node>, width: f32, gap: f32) -> Vec<Node>` (each piece's `left` set).

- [ ] **Step 1: Failing tests:** `six_equal_paragraphs_in_three_columns_put_two_in_each`;
      `balanced_columns_differ_by_less_than_a_line`; `two_lines_in_three_columns_use_two`;
      `an_unbreakable_block_sets_the_height_of_the_columns`;
      `a_heading_with_keep_with_next_never_ends_a_column`; `orphans_and_widows_hold_between_columns`;
      `fill_auto_fills_the_first_column_first` (with a set `height` on the view);
      `a_rule_is_drawn_between_columns_that_hold_content` (not after the last used column);
      `the_text_of_columns_reads_down_then_across` (extracted text order).
- [ ] **Step 2:** FAIL. **Step 3:** Implement. Content is laid out once; each bisection step
      re-cuts the same laid-out content, it does not lay it out again. **Step 4:** PASS; Gate A bytes.
- [ ] **Step 5:** Commit: `feat(engine): fill and balance columns`.

### Task 3: Columns across pages and `columnSpan`

**Files:** Modify `layout/columns.rs`, `layout/paginate.rs` (`plan_fits` treats a `columns` view as breakable at any height: it asks `columns::fill` for the page's room and carries the remainder); test in `paginate.rs`.

- [ ] **Step 1: Failing tests:** `columns_fill_the_page_and_continue_on_the_next`;
      `the_last_page_of_columns_is_balanced`; `columns_starting_low_on_a_page_use_the_room_left`;
      `a_spanning_block_splits_the_columns_in_two_rows` (content before it is balanced above, the
      block takes the full width, content after is balanced below);
      `a_footnote_called_in_a_column_goes_to_the_page_once`;
      `a_forced_break_in_columns_starts_the_next_column` (`break: true` inside columns).
- [ ] **Step 2:** FAIL. **Step 3:** Implement: a `columnSpan` child splits the view into
      column-row, spanner, column-row at tree build, so `fill` never sees a spanner. **Step 4:** PASS.
- [ ] **Step 5:** Commit: `feat(engine): columns across pages and spanning blocks`.

### Task 4: The compiler

**Files:**
- Create: `crates/pressjet-html/src/columns.rs`
- Modify: `crates/pressjet-html/src/build.rs` (a block with a used `column-count` or `column-width` sets `columns`), `src/css.rs` (`columns`, `column-count`, `column-width`, `column-gap`, `column-rule` and its longhands, `column-fill`, `column-span`, `break-before/after/inside: column | avoid-column`)
- Test: `crates/pressjet-html/src/lib.rs`

- [ ] **Step 1: Failing tests:** `column_count_compiles_to_columns`; `the_columns_shorthand_reads_count_and_width_in_any_order`;
      `column_rule_compiles_to_a_border_string`; `column_span_all_compiles`; `break_before_column_compiles_to_break`;
      `nested_multicol_keeps_the_inner_as_one_column_and_says_so` (diagnostic `html-multicol-nested`).
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** README's definition of done; `multicol-balance`, `multicol-page-break` ratcheted;
      `SCOREBOARD.md` column. Commit and PR.
