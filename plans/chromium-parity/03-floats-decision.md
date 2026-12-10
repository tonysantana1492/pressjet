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
2. **Why it terminates.** With rule 1, a leaf's bands in pass *k* depend only on the
   positions, in pass *k − 1*, of floats and blocks before it in source order. By induction on
   source order the first *n* items are final after at most *n + 1* passes, so the iteration
   always reaches a fixed point and never oscillates. The bound is the length of the longest
   chain *text height → later float → later text*: one pass per link. The two fixtures have one
   link that moves anything. A document with a float after every paragraph, each beside the
   next paragraph, needs about one pass per float.

## Consequences for Tasks 2-5

**Engine switch.** A node takes part in float layout only when its BFC holds a float. For
those nodes, and only those, `taffy_style` sets `float` / `clear`, gives block containers
`align_content: NORMAL` and text leaves `display: Block`, so text leaves are in the same BFC
and taffy hands them the full width. Everywhere else `taffy_style` is unchanged, which keeps
Gate A bytes for documents without floats (rule 1).

**Task 2 (style keys, placement).** `Float` / `Clear` in `style.rs` map onto taffy's enums;
taffy places floats (stacking, dropping below, `clear`, shrink-to-fit width,
`compute/block.rs:1318-1380`), flow-root and other BFC boxes beside floats (`find_bfc_slot`),
and grows a container to hold its floats only when it is a BFC root
(`compute/block.rs:710-713`). `float.rs` holds `Band`, `bands()`, and the code that reads the
float layouts back, in BFC coordinates, with their source order and BFC. Tests are taffy
behaviour seen through the engine.

**Task 3 (lines around bands).** The `text.rs` / `linebreak` work is the same under A and B.
Step 5 under A: `engine.rs` runs the pass, collects float rectangles per BFC, gives each text
leaf (at any depth in that BFC, so `<div><p>` works as a direct child) the bands of the floats
before it, translated into the leaf's coordinates, and reruns until no float and no leaf
moves. Bands are part of the leaf's measure key (`text_lines`' cache). Cap the loop (8
passes) and report a diagnostic if the cap is hit rather than looping on.

**Task 4 (page breaks).** Pagination keeps working on laid-out leaves: `plan_cut` /
`cut_text` see each leaf's lines with their bands. A float is an unsplittable block (the
existing too-tall refusal applies); a float that does not fit moves with its anchor line by
cutting before the leaf part that holds that line; the remainder pass (`layout_remaining`) on
the next page has no floats from the previous page, so its lines are full width, and
`lines_after` re-breaks with the bands that remain.

**Task 5 (compiler).** Unchanged in shape: map `float` / `clear` / `flow-root` and delete the
three special cases. The inline floated image is the hard part under A: taffy places floats
only between block items, so the compiler (or engine) splits the paragraph at the float's
**line**, not at its text position: the lines before the anchor line, the float, the rest,
with the split taken from the previous pass's line breaks and the first part's last line kept
justified as a non-final line. That split is one more link per inline float in the
convergence chain above.

## Risks to phase 1 and phase 2 code

- **Pass count.** Pages with floats cost one extra pass at least, and one per chained float
  in the worst case (above). Only documents with floats pay.
- **Windowing (`engine.rs`, `Reach::NextCut`).** A windowed pass leaves out children that
  start more than a page below; a float there is not seen, which is correct for text above it
  (bands come only from earlier floats), but the window plan's "can't depend on what follows"
  proof must count a float as something whose height decides where following text goes:
  floats count toward the reach like any block.
- **`align_content: NORMAL` inside float BFCs** turns on taffy's parent–child margin
  collapsing there (today every engine block is its own BFC, so a child's margin never
  collapses through its parent's edge; sibling margins already collapse). That is Chromium's
  behaviour, but it changes vertical positions inside documents with floats beyond the
  floats themselves; the `floats`, `float-wrap`, `float-clear` fixtures show it, and the HTML
  compiler's margin emulation must not collapse twice.
- **`plan_grid` (phase 2).** A grid item is a BFC root, so floats inside a grid item are
  their own BFC and bands never cross a grid item. Nothing in the grid planner changes; float
  BFCs that contain grids get the grid as a BFC box placed beside floats by taffy.
- **taffy's own FIXME/TODO** at `compute/block.rs:1272` ("handle nested blocks with different
  widths") and `1360-1365` (content after a float) are in code A relies on; Task 2's tests
  should cover a nested block with padding beside a float.
