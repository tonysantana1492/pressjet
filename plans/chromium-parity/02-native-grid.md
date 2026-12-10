# Phase 2: native grid

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or
> superpowers:executing-plans. Read `README.md` in this folder first.

**Goal:** A CSS grid is laid out by taffy's grid algorithm, as Chromium's, and breaks across
pages between its rows; the proportional-rows emulation in the compiler is removed.

**Architecture:** Finish `wip/native-grid`. Its engine half (`GridStyle` in `style.rs`,
`grid_style` in `engine.rs`) and compiler half (`native_grid`, `native_track`, `grid_areas`,
`grid_line_pair` in `build.rs`) work for a grid on one page. This phase moves each half into its
own module, adds page breaks, and keeps the old emulation only as the fallback for values the
native grid does not read.

**Tech stack:** Rust, taffy 0.16 `grid` feature (already enabled).

**Spec:** `plans/chromium-parity/README.md`; source to port: `git show wip/native-grid:<path>`
(diff against its parent with `git diff held/chromium-metrics wip/native-grid`).

## Global constraints

- Branch `feat/native-grid` from `main` after phase 1.
- Style keys, exactly: `display: "grid"`, `gridTemplateColumns`, `gridTemplateRows`,
  `gridAutoColumns`, `gridAutoRows`, `gridAutoFlow` (`row` | `column` | `row dense` | `column dense`),
  `gridColumn`, `gridRow`, `aspectRatio` (number > 0). Track syntax: points, `%`, `fr`, `auto`,
  `min-content`, `max-content`, `minmax(a, b)`, `fit-content(n)`, `repeat(n, …)` expanded by the compiler.
- Limits: at most 256 explicit tracks per axis and 4 096 items per grid (refused with a diagnostic), as tables.
- Not read by the native grid, so the compiler falls back to the emulation and reports
  `html-grid-fallback`: `subgrid`, `masonry`, named lines (`[name]`), `repeat(auto-fill | auto-fit, …)`.
- A native document that does not set `display: "grid"` renders the same bytes.

## Review focus

- **A grid taller than the page:** breaks between rows; no item is cut in half unless it alone is
  taller than a page. Task 3.
- **An item spanning rows at the page cut:** the cut moves up to before the item starts. Task 3.
- **`1fr` columns holding an unbreakable long word:** the track grows to its min-content as in
  Chromium (`minmax(auto, 1fr)`), and `minmax(0, 1fr)` does not. Task 1.
- **A grid item that is itself a table or a grid:** laid out in its track width. Task 1.
- **An empty grid, or one with more placed lines than tracks:** implicit tracks are created; no panic. Task 1.

## Where the branch deviates from this plan

- **The emulation stays.** Task 4 expected to delete the parts of `fn grid` no fallback reaches;
  every part of it serves one of the fallback cases (`subgrid`, `masonry`, named lines,
  `repeat(auto-fill | auto-fit, …)`, a nested `repeat()`, more tracks or items than the engine
  holds), so it is kept whole as the fallback.
- **Taffy's `detailed_layout_info` is enabled** (taffy 0.16.1 in `Cargo.lock`), against Task 3's
  note: a torn row's items keep their columns on the next page only from the laid-out track
  widths and row positions (`grid::laid_tracks`). The feature's output is read in one place, so
  a taffy upgrade is checked there.
- **`split` takes both halves and the cut**: `split(staying: &mut Node, rest: &mut Node, cut:
  GridCut)` instead of `split(grid, kept_bands) -> (Node, Node)`, as `cut_view` already divides
  the children; `GridCut` says where the band starts, where the part that stays ends and, for a
  torn band, its first child.
- **`check.rs` keeps its grid-row skip** for table grids: the emulation's holders are gone, but
  a table grid's row-spanning cells still reach past their row by design.

---

### Task 1: The engine's grid in `layout/grid.rs`

**Files:**
- Create: `crates/pressjet-engine/src/layout/grid.rs` (move `GridStyle`, `Track`, `GridPlace`, `GridFlow` and their parsers out of `style.rs`; move `grid_style` out of `engine.rs`)
- Modify: `layout/style.rs` (`grid: Option<Rc<grid::GridStyle>>`, `aspect_ratio: Option<f32>`, `Display::Grid`), `layout/engine.rs` (`taffy_style` calls `grid::apply`), `layout/tree.rs` (read the keys), `layout/mod.rs`
- Test: `layout/mod.rs` `chromium_parity`

**Interfaces:**
- Produces: `pub(super) fn apply(grid: &GridStyle, style: &mut taffy::Style)`;
  `pub struct GridStyle { columns, rows: Vec<Track>, auto_columns, auto_rows: Option<Track>, flow: GridFlow, column, row: Option<(GridPlace, GridPlace)> }` as on the WIP branch.

- [ ] **Step 1: Failing tests** (port the WIP's from `layout/mod.rs`, then add):
  `grid_tracks_of_points_fr_and_auto_share_the_width` (120 pt, 1fr, auto in 500 pt → 120, 380 − auto, auto's max-content);
  `a_one_fr_track_is_never_narrower_than_its_longest_word`; `minmax_zero_lets_the_track_shrink`;
  `a_grid_item_spans_the_lines_it_names` (`gridColumn: "2 / 4"`, `gridRow: "span 2"`);
  `items_past_the_explicit_tracks_get_auto_rows`; `dense_flow_fills_earlier_holes`;
  `aspect_ratio_gives_the_missing_side` (width 160, ratio 16/9 → height 90);
  `a_grid_past_its_limits_is_refused` (257 tracks; 4 097 items); `an_empty_grid_lays_out`.
- [ ] **Step 2:** FAIL. **Step 3:** Move and complete. **Step 4:** PASS; Gate A bytes for native fixtures.
- [ ] **Step 5:** Schema and the other six places (style keys); SDK suites.
- [ ] **Step 6:** Commit: `feat(engine): CSS grid containers and aspect-ratio`.

### Task 2: The compiler's grid in `pressjet-html/src/grid.rs`

**Files:**
- Create: `crates/pressjet-html/src/grid.rs` (move `native_grid`, `native_track`, `grid_areas`, `grid_line_pair`, `grid_tracks`, `grid_span` from `build.rs`)
- Modify: `crates/pressjet-html/src/build.rs` (`"grid" | "inline-grid"` calls `grid::native`, and `self.grid(index)` — today's emulation — only when it returns `None`), `src/css.rs` (accept `grid-auto-columns`, `grid-area`, `aspect-ratio`, `column-gap`/`row-gap`/`gap` on grids)
- Test: `crates/pressjet-html/src/lib.rs`

**Interfaces:**
- Produces: `pub(crate) fn native(computed: &Computed, font_size: f32, root_size: f32) -> Option<Map<String, Value>>`
  (the style keys of Task 1 for a container) and `pub(crate) fn place(item: &Computed, areas: &Areas) -> Map<String, Value>`.

- [ ] **Step 1: Failing tests:** `a_grid_compiles_to_native_tracks` (`repeat(2, 1fr) 80px` →
      `"1fr 1fr 60pt"`); `grid_template_areas_place_their_items`; `grid_area_shorthand_names_four_lines`;
      `a_subgrid_falls_back_and_says_so` (diagnostic `html-grid-fallback`, output equal to today's);
      `auto_fill_falls_back_and_says_so`.
- [ ] **Step 2:** FAIL. **Step 3:** Move and complete. **Step 4:** PASS.
- [ ] **Step 5:** Commit: `feat(html): compile CSS grid to the engine's grid`.

### Task 3: A grid that breaks across pages

**Files:**
- Modify: `crates/pressjet-engine/src/layout/grid.rs`, `layout/paginate.rs` (`plan_cut` asks `grid::rows` where a grid may be cut; `cut_view` calls `grid::split`), `layout/check.rs` (drop the grid-row holder skip once the emulation's holders are gone)
- Test: `layout/paginate.rs` `mod tests`

**Interfaces:**
- Produces: `pub(super) fn rows(grid: &Node) -> Vec<Range<usize>>` — the laid-out grid's row
  bands as ranges of child indices in visual order, an item spanning rows belonging to the band
  where it starts and making the bands it covers one band;
  `pub(super) fn split(grid: Node, kept_bands: usize) -> (Node, Node)` — the remainder keeps the
  column tracks, drops the consumed explicit row tracks and renumbers explicit `gridRow` lines.

- [ ] **Step 1: Failing tests:** `a_grid_breaks_between_its_rows` (40 cards, 3 columns: every
      page holds whole rows, cards in order); `a_row_spanning_item_is_never_torn`;
      `the_rest_of_a_grid_keeps_its_columns_on_the_next_page`;
      `a_grid_with_keep_together_moves_whole_when_it_fits`;
      `a_grid_row_taller_than_a_page_is_cut_as_a_row_of_views` (falls to today's row tearing rule, `tears_row`).
- [ ] **Step 2:** FAIL. **Step 3:** Implement: bands from the children's laid-out `top`s (taffy's
      `detailed_layout_info` is not enabled and is not needed). **Step 4:** PASS.
- [ ] **Step 5:** Commit: `feat(engine): break a grid across pages between its rows`.

### Task 4: Retire the emulation where the native grid covers it

- [ ] **Step 1:** Compile every HTML fixture and every `examples/**/*.html` with `pressjet compile`
      and list those whose diagnostics (stderr) still hold `html-grid-fallback`. Expected: none in the corpus.
- [ ] **Step 2:** Delete from `build.rs` the parts of `fn grid` no fallback reaches (auto-placement
      by weights, the `SPAN` marker); keep the function for the four fallback cases.
- [ ] **Step 3:** README's definition of done; `grid-tracks`, `grid-areas`, `grid-page-break`
      ratcheted; `SCOREBOARD.md` column. Commit and PR.
