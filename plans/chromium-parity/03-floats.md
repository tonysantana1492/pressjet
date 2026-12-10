# Phase 3: floats

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or
> superpowers:executing-plans. Read `README.md` in this folder first.

**Goal:** `float: left | right` and `clear` lay out as CSS 2 §9.5: floats stack beside each
other, text in the same block formatting context wraps around every float line by line, and
flex, grid and table boxes sit beside floats. The three float special cases in the compiler go.

**Architecture:** taffy 0.16 already implements float placement (`float_layout` feature:
`Style::float`, `Style::clear`, `FloatContext`, `ContentSlot`, `BfcSlot`), which the engine
does not enable. This phase turns it on for nodes that ask for it and generalises the text
node's single `FloatExclusion` rectangle into a list of bands, so lines wrap around any number
of floats. Task 1 is a spike that decides how the bands reach the text; the two outcomes are
both planned.

**Tech stack:** Rust, taffy 0.16 `float_layout`.

**Spec:** `plans/chromium-parity/README.md`; CSS 2.2 §9.5 (floats), §9.5.2 (clear), §10.3.5 (shrink-to-fit width).

## Global constraints

- Branch `feat/native-floats` from `main` after phase 1.
- Style keys, exactly: `float: "none" | "left" | "right"` (default `none`), `clear: "none" | "left" | "right" | "both"`.
- A float with no width takes its shrink-to-fit width (max-content, at most the container's).
- A float is blockified; its margins never collapse.
- A float does not break across pages: one that does not fit the page's remaining room moves to
  the next page with the line it is anchored to; one taller than a page is refused with the
  existing too-tall diagnostic.
- `text.rs`'s existing property `floatExclusion` keeps working and renders the same bytes.
- Enabling the taffy feature must not change a document without floats: Gate A bytes.

## Review focus

- **Text nested two blocks deep beside a float** (`<div><p>…`): wraps exactly as a direct child. Task 3.
- **A float taller than the paragraph beside it, followed by another paragraph:** the second
  paragraph wraps the remaining height of the float. Task 3.
- **A float wider than the room left beside another float:** drops below it (rule 7). Task 2.
- **A paragraph that wraps a float and breaks across a page:** the part on the next page is
  full width; `orphans` and `widows` hold. Task 4.
- **An inline image (`<img style="float:right">` inside a `<p>`):** floats from the line it is
  in, not from the paragraph's top. Task 5.

---

### Task 1: Spike — how a text leaf learns the floats beside it (2 hours, no merge)

- [ ] **Step 1:** Add `"float_layout"` to taffy's features in `crates/pressjet-engine/Cargo.toml`.
      Run Gate A bytes for every fixture. Expected: pass (no node sets `float`). If a native
      fixture changes, stop: enabling the feature alters block layout and Option B is the plan.
- [ ] **Step 2:** Read `taffy-0.16.1/src/compute/block.rs` for how a non-floated leaf child is
      placed when floats exist (search `find_content_slot`) and write down, in
      `plans/chromium-parity/03-floats-decision.md`: (a) what `available_space` and `known_dimensions`
      the leaf's measure function gets beside a float, (b) whether the measure function is called
      with the leaf's y offset or any float information, (c) whether `TaffyTree`'s high-level API
      can expose the `BlockContext`.
- [ ] **Step 3:** Decide, by this rule, and record it in the same file:
  - **Option A (preferred):** taffy places floats and blocks. The engine runs its pass twice for a
    block formatting context that holds floats: pass 1 with text measured at full width gives each
    float's rectangle; the engine turns them into bands in each text leaf's coordinates; pass 2
    measures text against its bands. Choose A when the float rectangles of pass 1 do not depend
    on the text heights that pass 2 changes, or converge in at most 3 passes on `float-wrap` and
    `float-clear`.
  - **Option B:** the engine lays out a float-holding block formatting context itself in
    `layout/float.rs` (block stacking, margin collapsing, floats), as one taffy leaf, using
    taffy's public `FloatContext` for placement only. Choose B when A does not converge, or when
    (c) shows the high-level API hides what pass 2 needs.
- [ ] **Step 4:** Tasks 2 to 5 below are written for both; where they differ the option is named.

### Task 2: `float` and `clear` as style keys; float placement

**Files:**
- Create: `crates/pressjet-engine/src/layout/float.rs`
- Modify: `layout/style.rs` (`float: Float`, `clear: Clear`), `layout/engine.rs` (`taffy_style`), `layout/tree.rs`, `layout/mod.rs`; the seven places
- Test: `layout/mod.rs` `chromium_parity`

**Interfaces:**
- Produces: `pub enum Float { None, Left, Right }`, `pub enum Clear { None, Left, Right, Both }` in `style.rs`;
  in `float.rs`: `pub(super) struct Band { pub top: f32, pub bottom: f32, pub left: f32, pub right: f32 }`
  (insets from the text box's left and right edges, in points, over `top..bottom` from the text box's top) and
  `pub(super) fn bands(floats: &[Rect], text: Rect) -> Vec<Band>` — sorted by `top`, non-overlapping, merged where equal.

- [ ] **Step 1: Failing tests:** `floats_stack_from_their_side` (two left 100-pt floats in 500 pt:
      x = 0 and 100; a right one: x = 400); `a_float_that_does_not_fit_drops_below` (three 200-pt
      floats in 500 pt: third at x = 0 below the tallest of the first two);
      `clear_moves_a_block_below_the_floats_of_that_side`; `a_float_without_a_width_shrinks_to_its_content`;
      `a_flow_root_box_sits_beside_a_float_and_does_not_wrap_it`;
      `the_container_grows_to_hold_its_floats_only_when_it_is_a_flow_root`;
      `bands_merge_floats_of_both_sides` (left float 0..60 of width 100 and right float 30..90 of
      width 80 → bands (0, 30, 100, 0), (30, 60, 100, 80), (60, 90, 0, 80)).
- [ ] **Step 2:** FAIL. **Step 3:** Implement (A: map the two enums onto taffy's and read back
      the float layouts; B: place with `FloatContext::place_floated_box`). **Step 4:** PASS; Gate A bytes.
- [ ] **Step 5:** Commit: `feat(engine): float and clear, placed as CSS 2 floats`.

### Task 3: Lines that wrap around bands

**Files:**
- Modify: `crates/pressjet-engine/src/layout/text.rs` (`break_lines_from`, `lines_after`, `natural_size`: `float: Option<FloatExclusion>` becomes `bands: &[Band]`), `layout/tree.rs` (`TextBlock.float` → `bands: Rc<[Band]>`; the `floatExclusion` property builds one band), `layout/engine.rs` (`measure_text`, `text_lines`)
- Test: `layout/text.rs` `mod tests`

**Interfaces:**
- Consumes: `Band`, `bands` from Task 2.
- Produces: `fn break_lines_from(&self, width: f32, align: Align, bands: &[Band], indent: f32, from: usize, choose: …) -> Vec<Line>`;
  each `Line` already carries its left offset and width — a line's width is `width − left − right`
  of the band its **top** is in, and a line taller than the band's remaining height is tested
  against the next band too (the narrower wins).

- [ ] **Step 1: Failing tests:** `lines_beside_a_band_are_shorter_and_start_after_it`;
      `lines_below_the_last_band_take_the_full_width`; `a_line_straddling_two_bands_takes_the_narrower`;
      `a_word_wider_than_the_room_beside_a_float_moves_below_it` (no break inside the word; the
      line box moves down to the first band it fits);
      `justified_and_centred_lines_use_the_shortened_width`;
      `one_band_equals_the_old_float_exclusion` (same `Line`s as `floatExclusion` gave);
      `optimal_line_breaking_reads_the_bands` (`textWrap: "pretty"` with a band: no line overflows it).
- [ ] **Step 2:** FAIL. **Step 3:** Implement in `text.rs` and both `linebreak/greedy.rs` and
      `linebreak/optimal.rs`, which take a per-line width function `Fn(line_top: f32, line_height: f32) -> (f32, f32)`.
- [ ] **Step 4:** PASS; Gate A bytes (the `floats` fixture and every native document unchanged).
- [ ] **Step 5:** Wire the bands from the layout pass to text leaves, nested blocks included
      (A: between pass 1 and pass 2, translating each float rectangle into every descendant text
      leaf's coordinates; B: as the flow context descends). Tests in `chromium_parity`:
      `text_wraps_a_float_of_its_container`, `text_two_blocks_deep_wraps_the_same`,
      `the_paragraph_after_wraps_what_is_left_of_a_tall_float`.
- [ ] **Step 6:** Commit: `feat(engine): text wraps around any number of floats`.

### Task 4: Floats and page breaks

**Files:** Modify `layout/paginate.rs` (`plan_cut`, `cut_text`), `layout/float.rs`; test in `paginate.rs`.

- [ ] **Step 1: Failing tests:** `a_float_moves_to_the_next_page_with_its_anchor_line`;
      `text_cut_at_a_page_is_full_width_on_the_next_page_when_the_float_stayed`;
      `a_float_is_never_split` (one that does not fit the room left moves whole);
      `orphans_and_widows_hold_beside_a_float`; `a_float_taller_than_a_page_is_refused`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement: after a cut, `lines_after` re-breaks the remainder
      with the bands that remain (none, when the float stayed on the previous page). **Step 4:** PASS.
- [ ] **Step 5:** Commit: `feat(engine): floats across page breaks`.

### Task 5: The compiler maps `float` and `clear`; the special cases go

**Files:**
- Create: `crates/pressjet-html/src/float.rs`
- Modify: `crates/pressjet-html/src/build.rs` (delete the opposing-pair row at about line 2022, the float-plus-paragraph case at 2069 and the right-float-beside-image case at 3557; keep `float: endnote`), `src/css.rs` (`clear`, `display: flow-root`)
- Test: `crates/pressjet-html/src/lib.rs`

- [ ] **Step 1: Failing tests:** `a_float_compiles_to_the_float_style`; `clear_compiles`;
      `an_inline_floated_image_becomes_a_float_before_its_line`;
      `overflow_hidden_and_flow_root_make_a_block_formatting_context`;
      `the_old_float_cases_give_the_same_pages` (the three HTML snippets of the deleted cases' own
      tests: same page count and text order as before).
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** README's definition of done; `floats`, `float-wrap`, `float-clear` ratcheted;
the five leases (`bench/leases/check.py`) must still match page for page, since
      their print HTML went through the deleted special cases if it floats anything. `SCOREBOARD.md` column. Commit and PR.
