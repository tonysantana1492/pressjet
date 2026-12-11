# Phase 3 floats: spike decision (Task 1)

**Decision: Option A.** taffy places floats and blocks; the engine reruns the layout pass of a
page that holds floats, measuring each text leaf against bands taken from the previous pass,
until nothing moves.

Evidence is from `taffy-0.16.1` (the crate in the cargo registry); paths are under its `src/`.

## Step 1: the feature alone (Gate A bytes)

`float_layout` is a plain feature in taffy 0.16.1 (`float_layout = []`, and part of taffy's
own `default`). It compiles in `compute/float.rs` (`FloatContext`, `ContentSlot`, `BfcSlot`),
the float branches of `compute/block.rs`, and two `Style` fields, `float: Float` and
`clear: Clear`, both defaulting to `None` (`style/mod.rs:737-742`). The engine's
`taffy_style` ends in `..TaffyStyle::default()`, so it compiles unchanged.

**Gate A bytes: pass.** Phase 2's binary (built from `bbf3270`) and the same tree with
`"float_layout"` added to `crates/pressjet-engine/Cargo.toml` (binary 24 KB larger, so the
feature is compiled in) render all 46 fixtures of `bench/fidelity/corpus.json` — 9 `json`,
1 `template`, 36 `html`, the `@build/` ones generated with `build_corpus.load` — to
byte-identical PDFs. No engine node sets `float`, so nothing reaches the float branches.

## Step 2: what a text leaf sees beside a float

**(a) `available_space` and `known_dimensions`.** A text leaf is a taffy node without
children, so its parent's block layout treats it as an in-flow block item. Which branch it takes
depends on `is_in_same_bfc` (`compute/block.rs:979-985`: `display: Block`, not a table, not
out of flow, not floated, not a scroll container, no containment, **`align-content: normal`**).

- In the same BFC (`compute/block.rs:1492-1497`): `stretch_width` is the container's full
  inner width minus the item's margins, whatever floats are beside it. The leaf gets
  `known_dimensions.width = Some(stretch_width)` (`block_item_known_dimensions`,
  `compute/block.rs:1161-1228`, `unwrap_or(stretch_width)`), `known_dimensions.height = None`
  unless styled, and `available_space = { width: Definite(stretch_width), height: MaxContent }`
  (`compute/block.rs:1266-1268` and `1482`). Floats change nothing it is told.
- Not in the same BFC (`compute/block.rs:1498-1594`): the item is treated as a box that must
  not overlap floats. `find_bfc_slot` picks the highest slot wide enough, `fit_to_height`
  re-measures it at the slot width and narrows again while it reaches further floats, and the
  whole box is laid out at that narrower `known_dimensions.width` / `Definite` width, moved
  down if needed. Text inside does not wrap the float; the paragraph becomes a narrower
  rectangle beside it.

**Every engine leaf takes the second branch today.** `engine.rs` `taffy_style` sets
`align_content: AlignContent::FLEX_START` on every node, and leaves default to `Flow::Flex`
(`style.rs` `Style::default`). taffy 0.16.1 treats a non-`normal` `align-content` as
establishing an independent formatting context (`compute/block.rs:436-438`, `600-602`), so
every engine block container is its own BFC and no engine leaf is `is_in_same_bfc`.

**(b) No y offset and no float information reach the measure function.** In the same-BFC
branch the parent does build a sub-`BlockContext` and passes it down
(`compute/block.rs:1649-1650`, `compute_block_child_layout(…, Some(&mut child_block_ctx))`),
but `TaffyView::compute_child_layout` dispatches a node without children to the measure
function and drops the context (`tree/taffy_tree.rs:319-335`, arm `(_, false)`). The measure
function's type is `FnMut(LayoutInput, NodeId, Option<&mut NodeContext>, &Style) ->
LayoutOutput` (`tree/taffy_tree.rs:284`, `976-983`); `LayoutInput`
(`tree/layout.rs:230-262`) holds run mode, sizing mode, axis, known dimensions, parent size,
available space and margin-collapsing flags, nothing positional. `BlockContext::find_content_slot`
(`compute/block.rs:225`) exists for exactly this, an external inline layout asking for line
slots, but nothing in taffy calls it.

**(c) `TaffyTree` does not expose the `BlockContext`.** `TaffyView` is `pub(crate)`
(`tree/taffy_tree.rs:272`) and the closure above is the only hook. The context is reachable
only through the low-level API: a tree type of our own implementing `LayoutBlockContainer`,
whose `compute_block_child_layout(node, inputs, block_ctx)` (`tree/traits.rs:379-384`)
receives it, driving the public `compute_block_layout` (`compute/block.rs:419`). That means
replacing `TaffyTree` in `engine.rs` (and its cache, rounding and hidden layout) — out of scope
for this phase.

What Option A's pass 2 needs is not the `BlockContext`, though: it needs each float's
rectangle and each text leaf's position from the previous pass, which `TaffyTree::layout`
gives, plus which floats come before the leaf in its BFC, which the engine knows from its own
node tree. So (c) hides nothing pass 2 needs.

## Step 3: convergence

**Prototype, not reasoning alone.** A scratch crate (not committed) built `float-wrap` and
`float-clear` in taffy 0.16.1 with `float_layout`: floats as sized leaves with their margins,
paragraphs as `display: Block` leaves (`align-content: normal`, so in the same BFC) with a greedy
word wrapper at a fixed character width, the flow-root as `Display::FlowRoot`. Each pass builds
a fresh `TaffyTree`; the measure closure narrows every line by the floats that **precede the
leaf in source order** and overlap the line, using float rectangles and the leaf's origin from
the previous pass. Pass 1 has no bands (full width). Heights come from a fixed character width, so they are
not Chromium's; what the prototype tests is how float positions and text heights feed each
other across passes.

| Fixture | Pass 1 → 2 | Pass 3 | Fixed point |
|---|---|---|---|
| `float-wrap` | float rectangles identical in every pass; first paragraph 184.8 → 252.0 px | equals pass 2 | pass 2 |
| `float-clear` | first paragraph 25.3 → 139.2 px; float 6 y 60.0 → 145.2, float 7 y 177.6 → 256.5 | equals pass 2 | pass 2 |

`float-wrap` meets the first half of the rule (its floats precede all text, so their
rectangles do not depend on text heights). `float-clear` meets the second (it converges: pass 3
repeats pass 2).

Two things the prototype showed that the implementation must keep:

1. **Bands come only from floats before the leaf in BFC order.** A first run that let every
   float of the previous pass narrow every leaf took a pass longer on `float-clear`, because
   float 6 (after the first paragraph) narrowed that paragraph and moved itself.
2. **When it terminates, and when it may not.** Within one BFC, with rule 1, a leaf's bands in
   pass *k* depend only on the positions, in pass *k − 1*, of floats and blocks before it in
   source order. By induction on source order the first *n* items of that BFC are final after
   at most *n + 1* passes: one pass per link of the longest chain *text height → later float →
   later text*. The two fixtures have one link that moves anything; a document with a float
   after every paragraph, each beside the next paragraph, needs about one pass per float.
   **The bound does not hold across nested BFCs.** A box beside floats that starts its own BFC
   (flow-root, flex or grid item, anything not in the same BFC) gets its width from
   `find_bfc_slot` + `fit_to_height` (`compute/block.rs:1498-1594`), and that width depends on
   the box's height. If the box holds floats and text, its height depends on its inner bands,
   which come from the previous pass at the previous width: a cycle across passes, and two
   widths can alternate. So the loop is capped (below), and the cap has a defined result.

## Fallback if A fails: a narrower B

If the loop turns out too slow or the nested-BFC cycle shows up in real documents, the escape
hatch is not the full Option B (our own block layout) but a small custom tree: a type that
implements `LayoutPartialTree` + `LayoutBlockContainer`, drives the public
`compute_block_layout` (`compute/block.rs:419`), and in `compute_block_child_layout`
(`tree/traits.rs:379-384`) receives the `BlockContext` for a leaf, so the text measure can ask
`BlockContext::find_content_slot` line by line in a single pass. Its cache must be keyed by the
leaf's position in the BFC as well as its inputs, because taffy's cache keys only on
`LayoutInput`. Taffy keeps doing block stacking, margin collapsing and float placement.

## Consequences for Tasks 2-5

**BFC roots and the switch (Task 2).** Rule 1 needs an exact scope, defined bottom-up from
the floats so it is not circular. It mirrors taffy's own `is_in_same_bfc`
(`compute/block.rs:979-985`).

- A float's **BFC root** is its nearest ancestor that is any of:
  - the page;
  - not `Flow::Block` (a flex or grid container);
  - a box whose parent is not a block container (a flex or grid item, even when the item
    itself is `Flow::Block`: a float in column 1 of a flex row never bands column 2's text, and
    a float in a grid item stays inside that item);
  - a floated box (a float inside a float);
  - an absolutely positioned box;
  - a box marked with **`display: "flow-root"`**, a new value of the existing `display` key
    (controller ruling: phase 3 keeps exactly two new style keys, `float` and `clear`).
    `Flow::FlowRoot` maps to `taffy::Display::FlowRoot`. The compiler emits it for
    `display: flow-root` and for `overflow` other than `visible` (the engine has no `overflow`
    key; that mapping is compiler-side only, Task 5).
- A float is placed by taffy only when its parent is a `Flow::Block` (or `Flow::FlowRoot`)
  container. `float` on a child of a `Flow::Flex` or `Flow::Grid` container does nothing in
  taffy (flex and grid items ignore it), and the native page is `Flow::Flex` by default, so a
  float directly in the page works only when the page sets `display: "block"`. Task 2 reports a
  diagnostic for a float whose parent is flex or grid, and `docs/document-format.md` says floats
  need a `display: "block"` (or `"flow-root"`) parent.
- Every `Flow::Block` descendant of a BFC root that holds a float, down to but not including
  nested BFC roots, gets `align_content: NORMAL`, so it shares the BFC.
- Every **text leaf in that BFC** gets `display: Block` **and** `align_content: NORMAL`:
  taffy checks the item's own `align-content` (`compute/block.rs:985`) and `taffy_style` sets
  `FLEX_START` on every node (`engine.rs:100`). "In that BFC" means its parent is the BFC root
  itself (text directly in a flow-root, in a `display: "block"` page, or in an
  `overflow: hidden` div beside a floated image) or a switched `Flow::Block` descendant. That
  puts the leaf `is_in_same_bfc`: full width, bands from the engine. Images and barcodes keep
  today's display, so they stay float-avoiding boxes placed by `find_bfc_slot`.
- Everything else keeps today's `taffy_style`, field for field.

**`Flow::FlowRoot` is block flow in every engine predicate.** Adding the variant must not
change a predicate that compares against `Flow::Block`: in `window_end`'s non-block branch
(`engine.rs:416`) margins are added in full, which would overstate the reach and make windowing
unsound. Each of these treats `FlowRoot` exactly as `Block`:

- `width_is_settled` (`engine.rs:177`);
- `can_leave_out_tail` (`engine.rs:381`);
- `window_end` (`engine.rs:416`);
- `Style::stacks` (`style.rs:1169-1175`, used by `can_leave_out_tail` at `engine.rs:380`);
- the `Flow::Grid` checks in `may_leave_out` / `grid_window` (`engine.rs:460`, `472`) and
  `engine.rs:130`, `719`, `1080`, which stay false for it, and the `Display::Grid` checks in
  `check.rs:1421`, `paginate.rs:352`, `3136` and `tree.rs:1788`.

A flow-root in a BFC that holds no float gets exactly today's `Block` `taffy_style`: it already
starts its own BFC through `FLEX_START`. So Task 5's `overflow` → flow-root mapping leaves
documents without floats unchanged, and Task 5 runs the field-for-field gate and Gate A bytes
again.

Task 2's gates for all of this: a unit test that `taffy_style` is field-for-field identical to
today's for every node of every fixture without a float, and Gate A bytes on all 46 fixtures.

**Controller rulings for Task 2.** Only a float whose parent is `Flow::Block` or
`Flow::FlowRoot` makes its BFC root hold a float; a float in a flex or grid parent is ignored by
taffy, gets the diagnostic, and changes nothing else (no `taffy_style` change for its siblings or
its own `float`). A flow-root maps to `taffy::Display::FlowRoot` only when it is in, or holds, a
BFC that holds a float; otherwise it gets exactly today's `Block` `taffy_style`.

**Task 2 (style keys, placement).** `Float` / `Clear` in `style.rs` map onto taffy's enums,
plus `display: "flow-root"` above (seven places, rule 5). Taffy places floats (stacking,
dropping below, `clear`, shrink-to-fit width, `compute/block.rs:1318-1380`), flow-root and
other BFC boxes beside floats (`find_bfc_slot`), and grows a container to hold its floats only
when it is a BFC root (`compute/block.rs:710-713`). `float.rs` holds `Band`, `bands()`, and the
code that reads the float layouts back, in BFC coordinates, with their source order and BFC.
The flow-root tests (`a_flow_root_box_sits_beside_a_float_and_does_not_wrap_it`,
`the_container_grows_to_hold_its_floats_only_when_it_is_a_flow_root`) use `display:
"flow-root"`.

**Task 3 (lines around bands).** The `text.rs` / `linebreak` work is the same under A and B.
Step 5 under A:

- `engine.rs` runs the pass, collects float rectangles per BFC, gives each text leaf (at any
  depth in that BFC, so `<div><p>` works as a direct child) the bands of the floats before it,
  translated into the leaf's coordinates, and reruns while any leaf's bands changed.
- **Bands live on the `Node`**, next to `lines`, and are part of the measure key. Pass 1 of a
  later `layout_remaining` is seeded with each leaf's stored bands; convergence test: "no
  leaf's bands changed". A page laid out again unchanged converges in one pass. After a cut,
  the remainder's seeded bands are stale (positions moved up by the cut), so its pass 1 always
  needs a second pass; one-pass convergence holds only for pages without cuts.
- **Both line-reuse sites carry bands:** `assign`'s `break_lines(node)`
  (`engine.rs:1100-1102`) breaks with the node's bands, and `text_lines` reusing `node.lines`
  when `lines_kept` (`engine.rs:897-899`) is valid only for the same bands (Task 4 relies on it
  after a cut).
- **Cap: 8 passes.** At the cap the engine renders the last pass as it is (deterministic: same
  input, same output) and reports one diagnostic per page listing every BFC root whose bands
  still changed (there may be several). A root is named by its source pointer when it has one
  (the JSON pointer of the node in the document), else by its node path from
  the page (`/children/3/children/1`).
- Tests in `chromium_parity`, besides the plan's three: a flow-root beside staggered floats
  holding a paragraph followed by an inner right float (the nested-BFC cycle). The test is
  built so it **hits the cap** (widths alternate), and asserts the diagnostic and its root
  name, and that two renders give the same bytes. A second test with a cycle-free nested
  flow-root converges below the cap with no diagnostic.
- **Cost, part of Task 3's definition of done.** `run_pass` (`engine.rs:1162-1270`) builds a
  fresh `TaffyTree` for the whole page or window on every pass, so one float doubles every
  `layout_remaining` it is in, and with `Reach::Everything` a chain spans the document (a float
  after every paragraph reaches the cap). Benchmark a float-on-every-page document against
  phase 2, together with the invoice-batch and lease benches (which have no floats and must
  not move).
- **Known limit:** `measure_width` / `table_width` (`engine.rs:844-890`) build their own
  passes without bands, so a shrink-to-fit or auto-table width beside floats is measured as if
  no float were there.

**Windowing (Task 3 step 5, with the test in Task 4).** Ruling: **floats stack plainly.** A
float does not advance block flow, and leaving one out of a window is safe because only earlier
floats give bands, so text above it does not change. So:

- `ChildScan::counts` / `stacks_plainly` (`engine.rs:215-224`, `334-339`) count a float as
  stacking plainly (zero in `not_stacking`), so `plan_windows` (`engine.rs:524-532`,
  `can_leave_out_tail(node, || scan.not_stacking == 0)`) keeps windowing on for a column with
  floats.
- `window_end` (`engine.rs:409-451`) counts a float as zero toward the reach, as it does an
  absolute child.
- `assign`'s proof that left-out children start below the threshold
  (`engine.rs:1122-1131`) takes the bottom of the last **in-flow** child laid out, skipping
  floats as it skips absolute children; a tall float last in the window says nothing about
  where the next paragraph starts.
- Test: a tall float last in the window and the next paragraph starting above the threshold —
  the pass must not claim the proof, and the page matches a `Reach::Everything` layout.

**Task 4 (page breaks).** Pagination keeps working on laid-out leaves: `plan_cut` /
`cut_text` see each leaf's lines with their bands. A float is an unsplittable block (the
existing too-tall refusal applies); a float that does not fit moves with its anchor line by
cutting before the leaf part that holds that line; the remainder pass (`layout_remaining`) on
the next page has no floats from the previous page, so its lines are full width, and
`lines_after` re-breaks with the bands that remain (through the `lines_kept` site above).

**Task 5 (compiler).** Map `float` / `clear` / `flow-root` (and `overflow` ≠ `visible` →
`flow-root`) and delete the three special cases. The inline floated image is the hard part
under A: taffy places floats only between block items, so the compiler (or engine) splits the
paragraph at the float's **line**, not at its text position: the lines before the anchor line,
the float, the rest, with the split taken from the previous pass's line breaks and the first
part's last line kept justified as a non-final line. That split is one more link per inline
float in the convergence chain above.

**Out of scope: `floatExclusion`.** Ruling: the text node's `floatExclusion`
(`docs/document-format.md:76-77`) stays as it is — same key, same meaning, same bytes; Task 3
builds one band from it (`one_band_equals_the_old_float_exclusion`). It is not deprecated or
mapped onto `float` in this phase.

## Risks to phase 1 and phase 2 code

- **Pass count and cost:** above (Task 3). Only documents with floats pay.
- **Windowing:** above. The earlier draft of this file said floats count toward the reach;
  that was wrong, a float does not move following blocks down.
- **`align_content: NORMAL` inside float BFCs** turns on taffy's parent–child margin
  collapsing there (today every engine block is its own BFC, so a child's margin never
  collapses through its parent's edge; sibling margins already collapse). That is Chromium's
  behaviour, but it moves things inside documents with floats beyond the floats themselves. The
  compiler has no general parent–child margin collapsing today (only `discard_quirky_margins`,
  `build.rs:1909`, and the column note near `build.rs:4353`), so Task 5 first establishes what
  the compiler emits for nested margins in a float BFC before relying on taffy's collapsing.
- **`plan_grid` (phase 2).** A grid item is a BFC root, so floats inside a grid item are
  their own BFC and bands never cross a grid item. Nothing in the grid planner changes; float
  BFCs that contain grids get the grid as a BFC box placed beside floats by taffy.
- **taffy's own FIXME/TODO** at `compute/block.rs:1272` ("handle nested blocks with different
  widths") and `1360-1365` (content after a float) are in code A relies on; Task 2's tests
  should cover a nested block with padding beside a float.

## Task 2 as built

- `Node::holds_float` is computed bottom-up when the tree is built (as `has_auto_table` is), so a
  pass decides each node's BFC scope from its parent alone (`float::apply`), the same in windowed
  and full passes. A cut copies it; a stale `true` after a cut only keeps the switch on.
- The three windowing items of "Windowing" above are in Task 2, not Task 3 step 5: Task 2 places
  floats, and counting a float toward `window_end`'s reach or `assign`'s proof would be unsound
  already. Task 4 keeps the test.
- The diagnostic is the existing `ignored_value` at the float's `/properties/style/float`, so no
  new code reaches the schemas and SDK enums.


## Task 3 as built

- **Lines.** `Shaped::break_lines_from` takes `bands: &[Band]`. Each line is first fitted to the
  insets of the band its top is in; once its height is known, the insets over its whole height
  (each side's widest, `float::insets`) are applied and the line is fitted again if they are
  narrower. A line whose first word does not fit beside a float, or that has no room at all,
  moves down to the next band edge (`float::next_edge`) until it fits or no float is beside it.
  Each `Line` carries its `inset` (left + right), which alignment, justification, `maxLines`
  and the natural width read. The per-line width is computed in `text.rs` and handed to the
  breakers as their existing per-line `limit`, so `greedy.rs` is unchanged; the optimal
  `Planner` plans the rest of a segment again whenever the limit changes. (The brief named a
  `Fn(line_top, line_height)` width function in both breakers; the limit per line is the same
  thing at the call that already existed.) `textWrap: "balance"` beside floats breaks first fit.
- **`floatExclusion`** is one band on the `TextBlock` (`bands`), combined with the node's bands
  (`float::combine`) when both exist. `one_band_equals_the_old_float_exclusion` compares the
  lines bit for bit with those the old code gave (captured before the change).
- **Passes.** `run_pass` loops over `one_pass` while `float::settle` reports a changed band, at
  most `MAXIMUM_FLOAT_PASSES` (8). A pass enters the loop only when it placed a float, measured
  a text that has bands, or met a node an earlier pass marked unsettled, so a document without
  floats takes exactly the passes it took before. `settle` walks the laid-out children in source
  order per BFC (the same scope rules as `float::apply`; a table grid's cells each start one),
  collects float margin boxes in the BFC root's coordinates, and gives each in-flow text whose
  parent is block flow the bands of the floats already met, in its content box, with an
  unbounded height; every other text gets none. Texts split across pages (`lines_kept`) keep
  their lines and bands until Task 4.
- **The cap.** On the last pass `settle` leaves the bands as they were (so the lines the pass
  broke stand) and marks each BFC root whose texts would still change (`Node::unsettled`).
  `check.rs` reports, once per page, the new warning `unsettled_floats` at the first such root,
  its message naming every one (JSON Pointer, else path from the page). That is a new
  diagnostic code, so it is in `spec/check.schema.json`, the four SDK enums, the guide and
  `docs/layout-report.md`.
- **The nested-BFC cycle was not reproduced.** A sweep of 576 flow-roots beside staggered
  floats (outer float sizes, inner left/right floats before and after paragraphs of 1–4
  lengths, with and without `clear`) settled in at most 3 passes. So the test kept is the
  cycle-free one (`a_flow_root_beside_staggered_floats_settles_below_the_cap`, 2 passes) and the
  cap path is tested with a test-only cap of 1
  (`a_page_whose_floats_do_not_settle_keeps_its_last_pass_and_says_so`).
- **The chain does reach the cap, harmlessly so far.** Tall floats after paragraphs of varying
  length (each float overlapping the next paragraphs) take one more pass per float: 8 floats
  took 8 passes, 10 to 20 floats hit the cap in `layout_remaining` with `Reach::Everything`
  (uncapped they took 9 to 17). The pages rendered byte for byte as an uncapped run, because the
  chain settles from the top and each page's own `layout_page` starts from the stored bands and
  settles; no `unsettled_floats` was reported.
- **`measure_width` / `table_width`** measure texts with no bands (the known limit above), not
  with the stale bands of the last pass.

## Task 4 as built

- **A float never splits.** The tree builder gives every placed float `wrap: false`, so
  pagination's existing rules apply: `should_break` moves a float that does not fit the room
  left to the next page, and everything after it in source order (the paragraph whose lines
  start beside it) goes with it; a float taller than a page stays and overflows, reported as
  `outside_page` with the unsplittable-block fix (its text now names floats). Unlike other
  `wrap: false` boxes, a float moved on is not re-armed (`wrap` stays false), and a float that
  starts its page's flow and still does not fit the room under the repeated nodes (a `fixed`
  header) is refused there as one taller than a page: it stays whole and overflows. `plan_cut`
  takes the list's parent `Display` to tell placed floats apart.
- **The part a cut moves on is broken again.** `cut_text` marks the moving part of a text that
  had bands (`Node::resume`, the glyph it starts at) and empties its stale bands. `text_lines`,
  `measure_text`, `assign` and `settle` treat such a part as a text to break (with
  `Shaped::lines_after` from that glyph, first fit) beside the bands its new page gives it,
  none when the floats stayed behind. A text with its own `floatExclusion` or `maxLines` keeps
  its lines as before, and a part that went round no float keeps the kept-lines path, so
  documents without floats take exactly the old path.
- **Orphans and widows** count the moved lines as broken again at full width (`lines_moved`):
  the cut moves up until `widows` of them are left, or the text moves whole (or is cut where the
  page ends when nothing else is on the page), as for any text. Counting stops at `widows`
  lines (`Shaped::count_lines_from`), so a long remainder is not broken whole for each try. The
  layout report's moved-line count is the full count.
- **`holds_float` after a cut** is recounted only on the part that moves on (each cut view's
  moving part and the page's), which is laid out afresh on its own page: a remainder that no
  longer holds a float gets phase 2's Taffy style. The part that stays keeps the value its cut
  was planned with: recounting it would turn parent–child margin collapsing off in a room whose
  float moved on, lay the staying part out taller than planned and push it past the page
  (`the_part_that_stays_is_laid_out_as_its_cut_was_planned`).
- **Windowing test:** `a_tall_float_last_in_a_window_proves_nothing` (engine) is the guard: it
  fails if `assign`'s proof takes the float's bottom.
  `a_tall_float_last_in_a_window_paginates_as_the_whole_column` (paginate) is only an
  equivalence check that both reaches give the same pages; it passes with the guard removed too.
- **Known deviation from Chromium:** a float dropped below an earlier float sits lower than the
  paragraph written after it; when it moves on, that paragraph moves whole with it, even its
  lines above the float, which Chromium would keep on the page.
- **Cost, measured.** The Task 3 review's estimate of about 4× layout time for a float after
  every paragraph is withdrawn: it was not reproduced. Release `speed` example, same 200
  paragraphs with a float after each against the same boxes in the flow: 115.8 M against
  102.0 M instructions per render (+13.6 % per document; +76 % per page, as the floats document
  has 20 pages to the twin's 31), wall time 11.76 against 11.75 ms. With 400 paragraphs:
  22.5 against 20.4 ms (39 and 62 pages). Windowing bounds the passes: each page's
  `layout_page` settles in one pass, and windowed `layout_remaining` takes two (once four, from
  no bands); no window failed its proof and the cap was not hit.

## Task 5 as built

- **Margins before Task 5.** The compiler emits each element's own margins and does no
  parent–child collapsing of its own: `discard_quirky_margins` only drops the default margins
  that adjoin the body's or a cell's edge in quirks mode (as browsers do), and the automatic-table
  column moves a table's vertical margins onto its holder (a flex column, so its own BFC). Nothing
  moves a child's margin onto its parent, so nothing would be counted twice when taffy collapses
  parent and child margins inside a float BFC. That collapsing is Chromium's behaviour and is
  relied on (the `floats` fixture's body margin collapses with its first paragraph's).
- **Containers.** Every block container the compiler emits is a view with `display: "block"`,
  and so is the page, so a float in CSS block flow lands in a `Flow::Block` parent. The compiler
  floats a box only when its CSS parent is `display: block` or `flow-root`; a float in a flex or
  grid container (CSS does not float an item), a table cell or a list item keeps today's output
  and the `ignored_css` warning, so the engine's flex/grid diagnostic is never reached from HTML.
- **Mapping** (`pressjet-html/src/float.rs`). `float: left | right` (not on an absolute or fixed
  box) → native `float`; `clear` → native `clear`; `display: flow-root`, or an `overflow` other
  than `visible`/`clip` on either axis → `display: "flow-root"`, and such a box is never merged
  into its lone text (that text would wrap the floats beside it). All three are written only when
  the document floats something, so HTML without floats compiles to identical JSON (checked on
  every HTML file in the repository, the corpus's built HTML and the five leases). A clearfix
  (`::after { clear: both }` with content) on a box that floats a child ends it with an empty
  `clear: both` view; an empty `clear` box is kept rather than dropped.
- **Deviation: inline floats.** The binding consequence above (split the paragraph at the float's
  anchor line, from the previous pass's line breaks) is **not built** (controller ruling during
  Task 5). The compiler cannot know line breaks, and the split needs a new native property and
  engine work in `tree.rs`, `engine.rs`, `paginate.rs` and `text.rs` (a text part keeping the
  lines before the line holding glyph *g*, and a sibling resuming at that line's first glyph,
  settled in the band loop). Instead: a float with no text before it in its run (only collapsible
  space, or inline images such as a logo) is emitted as a native float ahead of the run, which is
  exact when it sits on the paragraph's first line; a float written after text keeps today's
  inline emulation and the `ignored_css` warning (README rule 4). Follow-up: the anchor-line
  split in the engine.
- **`the_old_float_cases_give_the_same_pages`** is in the engine's `chromium_parity` tests, not in
  `pressjet-html` (the compiler crate cannot render): the HTML of the three deleted cases' tests
  gives the same pages and the same text rows as the phase 2 binary, through native floats.
- **Engine fix found by the fixtures.** `float::bands` took a float whose bottom reached past a
  text's top only by the rounding of taffy's sums (a paragraph after an empty `clear` box below a
  float) as a band 0.00002 pt tall, which narrowed the first line by the float's width. Overlaps
  under `ROUNDING` (0.01 pt) are ignored (`a_float_that_ends_where_the_text_starts_gives_no_band`).
- **The field-for-field gate** skips the four corpus fixtures that now hold a float (`floats`,
  `float-wrap`, `float-clear`, `justify-hyphenate`, whose columns are floats) and requires that
  exactly those do.

## Fix wave after the final review

- **Paint order (decision).** CSS 2 Appendix E paints the backgrounds and borders of in-flow
  blocks (step 4) before floats (step 5); the engine painted children by (layer, z-index, source
  order), so a block written after a float painted its background over it. Now the node that
  starts a BFC holding a float (`holds_float`, not reached through a hoisting ancestor) paints
  first, after its layer below the flow, the decorations (shadows, background, borders) of every
  child and descendant that takes part in that BFC (`float::takes_part`: a plain block view, or an
  in-flow text in block flow, without a transform or z-index, not repeated, not an artifact, not
  a page-margin box), in source order and inside the same layout-artifact tagging; then the
  children as before, those already decorated skipping their decorations (`paint_node`'s
  `decorated`). Floats, flow-roots, flex and grid boxes and images paint whole, in their place.
  Text, images and marked content keep their order, so the structure tree, reading order and text
  extraction do not change (tested with `pdf-ua-1`). `shadows_left_out` visits shadows in the same
  order. A page without floats takes the old path, byte for byte. **Cost if wrong:** a document
  with floats paints block backgrounds in a different order from before; if a box was relied on
  to cover a float, it no longer does.
- **What the paint order still approximates.** Text is painted in source order, not as step 7:
  a float still paints over the text of an in-flow block written before it that overflows into
  the float (Chromium paints that text over the float). A flow-root, flex or grid box beside a
  float paints its background in source order, which differs from Chromium only where it
  overlaps a float (negative margins). A box with a negative z-index inside a block that takes
  part is painted with that block's children, after the hoisted backgrounds.
- **Bands in one sweep (decision).** `float::bands` sweeps the floats' edges once with a heap per
  side (n log n for n floats over a text, it was n²), `insets` and `next_edge` start at the first
  band reaching the line (`partition_point`), and `combine` walks its two lists side by side. The
  bands are bit for bit those of the old search (a randomized test compares them). The stress
  case of the review (staggered floats side by side, then 300 short texts, one BFC) went from
  0.18 / 0.67 / 2.29 / 5.41 s to 0.02 / 0.04 / 0.14 / 0.57 s for 1 000 / 2 000 / 4 000 / 8 000
  floats, same PDF bytes. What is left at 8 000 is mostly Taffy placing the floats.
- **At most 1 000 floats per BFC (controller ruling).** Untrusted input pays for every float on
  every text and pass, so the tree builder refuses a BFC with more than 1 000 placed floats,
  counted through the plain block views in it (`Node::floats_held`), as it refuses a grid with
  more than 4 096 items: `invalid_document` at the node's `/children`, with a fix naming
  flow-roots. The HTML compiler keeps a grid the native grid cannot hold as the emulation (rule
  4), and does the same here: it reads the engine's BFCs from the native document it built and,
  past 1 000 floats in one, removes `float` from those that follow (they stay where they are
  written) and warns once with `ignored_css`; HTML never reaches the refusal. **Cost if wrong:**
  a legitimate native document with more than 1 000 floats in one BFC is refused (split them into
  flow-roots), and such an HTML document loses the floats past the thousandth.
- **Blank pages and running margin boxes** recount `holds_float` from their own children (a blank
  page cloned from a page holding a float, a margin box given a running element holding one).
- **Clearfix side.** Before, only `::after { clear: both }` was read as a clearfix (one clearing
  `left` or `right` made no closing box at all); the compiler now ends the box with an empty view
  clearing the declared side.
- **Deviation: the part a cut moves on is broken first fit.** Task 4 breaks the remainder of a
  text moved on from beside floats with `Shaped::lines_after`, first fit, even when the text asks
  for `textWrap: "pretty"` or `"balance"`; the lines on the new page may break where Chromium's
  would not. Only texts cut beside floats take this path.
