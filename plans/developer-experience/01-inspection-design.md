# Phase 1 design: the inspection report

Status: draft for approval (2026-12-03). Part of the developer-experience programme in
`00-gap-analysis.md`; internal plan, keep out of `docs/`.

## Intent

Studio, the PDF DevTools, the pagination debugger, the profiler, the VS Code extension and visual
regression testing all need to see inside a render: where every box landed, with what margins,
padding, borders and styles; which source line produced it; why each page broke where it did;
and how long each phase took. Today the engine computes all of this and throws it away. Phase 1
keeps it, on request, in one versioned JSON report, and makes that report reachable from Rust,
the CLI, the dev server and WebAssembly. It ships no UI; phase 2 (Studio) is the first consumer.

## Goals

1. **Box tree.** One tree per page of every laid-out node, with its position in page points, all
   four resolved margins, padding and borders, its resolved style, and which part it is when a
   page break divides it.
2. **Source locations.** Every box carries the JSON Pointer of the native node it came from. For
   HTML input, every pointer also maps to the line of the HTML element that produced it.
3. **Pagination decisions.** Each time pagination keeps, moves, splits or repeats a node at a
   cut, the report says which, why (a fixed reason code), how much room the page had left, and how
   much the node needed. Text splits also say how many lines stayed and which orphans and widows
   values applied.
4. **Phase timings.** Wall-clock time for each phase of one render: HTML parsing, CSS cascade,
   HTML-to-layout build, tree build (including image decoding and font loading), layout,
   pagination and PDF writing, and the total.
5. **Fonts used.** Each font face the document used, with family, weight, style and where it came
   from (built-in, installed, or sent with the request).
6. **Off by default, free when off.** Nothing changes for callers that do not ask. Asking never
   changes the PDF bytes.

## Non-goals (and where they go)

- Any UI, including overlays, the inspector and click-to-source: phase 2 (Studio).
- New diagnostics such as overlap, blank pages or clipping: phase 3.
- Source locations for JSX and templates: phase 2. The engine stays agnostic about JSX, because
  the JSX runtime builds its own pointer-to-file map. For template input, the pointers in phase 1
  address the expanded layout; phase 2 adds a map from the expanded layout back to the template.
- Memory accounting, flame graphs and comparisons between runs: phase 8 (profiler).
- HTML column numbers. html5ever reports lines only, and adding columns would mean writing a
  tokenizer.
- Exposure on the production HTTP API. The report is development tooling, so `/v1/*` does not
  change.

## Anti-goals

- A measurable slowdown, or extra allocations, in a render that did not ask for inspection.
- Different PDF bytes when inspection is on.
- A second build artifact (a Cargo feature) that CI and the WASM package would have to carry.

## Approaches considered

1. **A runtime switch in the existing engine.** Chosen. It extends the `trace` argument
   `check_and_generate` already takes. Cost when off is one branch per phase boundary and per
   pagination decision. It is the same artifact everywhere, including WASM, which Studio needs for
   macOS and Windows.
2. **A Cargo `devtools` feature that compiles it out.** Rejected. The WASM build must include it
   for Studio anyway, so production would ship two variants for a saving we cannot measure.
3. **Reconstructing the tree from the PDF.** Rejected. It cannot see margins, styles or the
   reasons for page breaks.

## Design

### Report shape

Inspection follows the generate path, not the checker. It returns a PDF whenever `generate` would
return one, including when the layout checker finds error-level problems such as `missing_glyph`
or `outside_page`, which `check` treats as reasons to withhold the PDF. The checker's findings go
into `inspection.diagnostics`, using the same objects as `/v1/check`. They are kept apart from the
`diagnostics` the WASM renderer already returns, which stay the HTML compiler's. The hooks
therefore live in the shared code (`lay_out`, `paginate`, `paint`, the font and image loaders),
which every render runs. The existing check report and its `fragments` keep their shape, so the
dev preview and the VS Code extension keep working unchanged. The schema is
`spec/inspection.schema.json` (JSON Schema 2020-12, closed objects), and the TS types live in the
`pressjet` and `@pressjet/wasm` packages.

```json
{
  "inspection": {
    "version": 1,
    "pages": [{
      "number": 1, "width": 595.28, "height": 841.89,
      "remaining": 112.4,
      "repeated": ["/children/0/children/0"],
      "boxes": [{
        "id": 7, "pointer": "/children/0/children/3", "kind": "view",
        "part": {"index": 0, "count": 2},
        "x": 40, "y": 120.5, "width": 515.28, "height": 600,
        "margin": [0, 0, 12, 0], "border": [1, 1, 1, 1], "padding": [8, 8, 8, 8],
        "style": {"display": "flex", "flexDirection": "column", "fontFamily": "Inter", "fontSize": 10},
        "lines": 0,
        "children": []
      }]
    }],
    "breaks": [{
      "page": 1, "id": 9, "pointer": "/children/0/children/5",
      "decision": "moved", "reason": "keep_together",
      "remaining": 112.4, "needed": 140.0
    }],
    "fonts": [{"family": "Inter", "weight": 400, "style": "normal", "source": "request"}],
    "diagnostics": [],
    "timings": {"totalMs": 41.2, "phases": [{"name": "layout", "ms": 12.1}]},
    "sources": {"/children/0/children/3": {"line": 42, "tag": "section"}},
    "omittedBoxes": 0
  }
}
```

- **Coordinates.** Points from the top-left of the page, which is the same convention as
  `fragments` and `/v1/rasterize`. `x/y/width/height` are the border box before transforms.
  `style` reports a transform when the node has one, so Studio can draw it. Sides are ordered
  `[top, right, bottom, left]`, as in the existing style arrays.
- **`style`** lists only the properties that differ from their defaults, in the request's own
  camelCase names, after inheritance and unit resolution (lengths in points). This keeps the
  report small and readable.
- **`part`** appears only on nodes a break divided. The parts share `id`.
- **`lines`** counts the lines of a text node. Phase 2 can extend it to line boxes if the inspector
  needs them.
- **`sources`** appears only for HTML input. Its keys are the pointers of the compiled layout;
  `line` is the line of the start tag in the submitted HTML (1-based) and `tag` is the element
  name. Nodes the compiler synthesizes take the line of the element that caused them.
- **`repeated`** lists the pointers of the `fixed` nodes repeated on that page, such as headers
  and footers. They are not break entries.
- **Caps and page ranges.** At most 20,000 boxes per report, with the rest counted in
  `omittedBoxes`. At most 5,000 breaks, with the rest counted in `omittedBreaks`. Split parts and
  fixed copies count once per page, so a long document can reach the cap. An optional
  `pages: {from, to}` inspection option limits boxes and breaks to a page range, so Studio can
  inspect the pages on screen of a 200-page batch without truncation. Timings, fonts and
  diagnostics always cover the whole render.

#### Settled shape (version 1)

The shape above was the first draft. Before anything shipped it was settled as follows, still as
`version: 1`, and the schema, the TS types and the goldens follow it:

- **Empty values are left out.** A box has no `margin`, `border` or `padding` when all four sides
  are 0, no `style` when no property differs from its default, and no `children` when it has none.
  The defaults are `[0, 0, 0, 0]`, `{}` and `[]`.
- **Style table.** The top-level `styles` lists each distinct non-default style once. A box's
  `style` is an index into it.
- **Node table.** The top-level `nodes` maps each node the report names, and each of its
  ancestors up to the document, to `{"parent"?: id, "index"?: n, "line"?: n, "tag"?: "..."}`:
  the parent's id and the node's index in the parent's `children`, and `line` and `tag` for HTML
  input only. The document has no `parent`. A node's JSON Pointer is the chain of
  `/children/{index}` from the document down its parents; `inspectionPointer(inspection, id)` in
  both TypeScript packages spells it, and `pressjet inspect` prints it. A node whose parent is not
  a node would carry its own `"pointer"` instead of `parent` and `index`; the engine reads every
  node through `children` (tables are expanded into views first), so no report has one today.
  Boxes and breaks keep `id` and drop `pointer`, `repeated` lists ids, and the `sources` map is
  gone. Parent links replaced the pointer strings the first settled shape wrote: those were 37% to
  46% of a report. `nodes` is an object keyed by the id written as a decimal string, not an array
  indexed by id: with a page range or the box cap the ids a report names are sparse, and an array
  would carry a `null` for every id it skips (in JavaScript `nodes[id]` reads both alike).
- **Whole numbers are integers** everywhere in the report: `40`, not `40.0`.
- **Style sides the geometry shows are left out.** `style.margin`, `style.padding` and
  `style.borderWidth` are omitted when they equal the box's resolved `margin`, `padding` and
  `border`, and kept when a side is declared as a percentage or `auto`.
- **Diagnostics** are the HTML compiler's first (HTML input only), then the checker's, in every
  entry point. The 50 cap and `omittedDiagnostics` cover the checker's findings only.
- **Timings** gain a `check` phase, the layout checker's pass, between `pagination` and `paint`.

```json
{
  "inspection": {
    "version": 1,
    "pages": [{
      "number": 1, "width": 595.28, "height": 841.89, "remaining": 112.4,
      "repeated": [3],
      "boxes": [{
        "id": 2, "kind": "view", "part": {"index": 0, "count": 2},
        "x": 40, "y": 40, "width": 515.28, "height": 761.89, "style": 0,
        "children": [
          {"id": 3, "kind": "view", "x": 40, "y": 40, "width": 515.28, "height": 60, "style": 0},
          {
            "id": 7, "kind": "view", "part": {"index": 0, "count": 2},
            "x": 40, "y": 120.5, "width": 515.28, "height": 600,
            "margin": [0, 0, 12, 0], "border": [1, 1, 1, 1], "padding": [8, 8, 8, 8],
            "style": 0,
            "children": [{"id": 8, "kind": "text", "x": 49, "y": 129.5, "width": 497.28,
                          "height": 12, "style": 1, "lines": 1}]
          }
        ]
      }]
    }],
    "breaks": [
      {"page": 1, "id": 2, "decision": "split", "reason": "view_children",
       "remaining": 761.89, "needed": 1240},
      {"page": 1, "id": 7, "decision": "split", "reason": "view_children",
       "remaining": 112.4, "needed": 140}
    ],
    "fonts": [{"family": "Inter", "weight": 400, "style": "normal", "source": "request"}],
    "diagnostics": [],
    "timings": {"totalMs": 41.2, "phases": [{"name": "layout", "ms": 12.1}, {"name": "check", "ms": 1.3}]},
    "styles": [
      {"display": "flex", "flexDirection": "column", "fontFamily": "Inter", "fontSize": 10},
      {"fontFamily": "Inter", "fontSize": 10}
    ],
    "nodes": {
      "0": {}, "1": {"parent": 0, "index": 0},
      "2": {"parent": 1, "index": 0, "line": 11, "tag": "body"},
      "3": {"parent": 2, "index": 0, "line": 12, "tag": "header"},
      "7": {"parent": 2, "index": 3, "line": 42, "tag": "section"},
      "8": {"parent": 7, "index": 0, "line": 43, "tag": "p"}
    },
    "omittedBoxes": 0, "omittedBreaks": 0, "omittedDiagnostics": 0
  }
}
```

### Pagination reasons

Each pagination reason is a fixed code at a decision point that `layout/paginate.rs` already has.

| decision | reason | where it is decided today |
|---|---|---|
| `moved` | `forced_break` | `should_break`: `page_break` with content that flows before it on the page (a break before a page's first content is ignored), or a view that starts with such a break and moves on whole |
| `moved` | `unsplittable` | `should_break`: `wrap: false` and it does not fit; also a `wrap: false` node, moved because it does not fit, whose leading break was ignored |
| `moved` | `keep_together` | `plan_fits`: `keep_together` and it fits an empty page |
| `moved` | `keep_with_next` | `keep_with_next`: chain moved on |
| `moved` | `row_kept_whole` | `plan_fits`: `tears_row` |
| `moved` | `nothing_left_here` | `plan_fits`: `emptied` (the cut keeps nothing on this page) |
| `split` | `text_lines` | `Cut::Text`, with `keptLines`, `movedLines`, `orphans`, `widows` |
| `split` | `view_children` | `Cut::View` |
| `split` | `break_inside` | `breaks_inside`: a forced break inside a child |
| `overflowed` | `taller_than_page` | `plan_fits`: `node_height > content_area && !wrap` |
| `overflowed` | `no_room_to_move` | `emptied` with nothing else flowing on the page |
| `relaxed` | `keep_with_next_chain_too_tall` | `keep_with_next`: chain taller than the content area or first on the page |
| `relaxed` | `orphans_widows` | `line_break`: the rule left no cut point, so it was relaxed |

A break entry records one decision at the cut, at each nesting level the cut passes through. That
is the first node that does not stay whole, plus any relaxation and any overflow. Siblings further
below the cut, which move on only because the cut is above them, produce no entry. Neither do
nodes that simply stay, nor fixed nodes; their copies appear in the page's `repeated`. A
200-page document therefore yields a few entries per page, not one per row. Pagination keeps the
reasons next to `Plan.fates` as a `Copy` enum, so they cost no allocation, and they reach the
report only when inspection is on.

### Timings

A thread-local `Profile` in the engine holds phase accumulators. It is enabled only for the
duration of an inspected render, and each phase boundary calls `profile::span(Phase::X, || ...)`.
When the profile is off, that is a single thread-local flag check. Layout and pagination are
interleaved: `paginate_with` lays out again on every page and `number_pages` lays pages out once
more. Times are therefore exclusive. Layout time accrues inside the layout calls wherever they
are made, and pagination is the time spent in pagination minus the layout it called. The phases
are `fonts` (request fonts load in `with_request_fonts`, before the tree build), `images`,
`build`, `layout`, `pagination` and `paint`, plus the total. `pressjet-html` does not depend on
the engine, so it measures its own phases (`htmlParse`, `css`, `htmlBuild`). It returns them with
the source map, and `inspect_html` puts them at the front of the list. Timings use `std::time::Instant`, which
WASM (`wasm32-wasip1`, through the WASI clock shim) also supports. Image decoding and font
loading are accumulated where they happen and reported as their own phases, so the tree build
does not hide them. Timings are wall clock and vary between runs, so tests check only that the
phases are present, non-negative and in order. They never compare values.

### Fonts

No existing structure records which faces a render used: `cached_face` is a process-wide cache of
request fonts keyed by digest. Inspection adds a thread-local record that is enabled only during
an inspected render and filled where shaping picks a face. It covers built-in, installed and
request faces, each with its source.

### HTML source lines

The DOM sink records the current line when html5ever creates each element (`create_element`),
because `RcDom` nodes keep no line. The builder returns subtrees before their final position is
known: margin boxes come first, positioned nodes are appended, and page and document wrap
everything at the end (`pressjet-html/src/lib.rs`). Pointers are therefore assigned in a final
pass over the finished layout. That pass reads an element tag the builder carries on each node it
emits, and strips the tag from the output. The map is returned only when asked: `compile*` gains a `sources: bool`
option, and the default output stays byte-identical.

### Entry points

- **Rust.** `pressjet_engine::inspect(request: &Value, limits: &Limits) -> Result<(Value,
  Option<Vec<u8>>), Error>` returns the report with `inspection` and the PDF when valid.
  `check_and_generate(.., trace)` keeps its signature and behaviour. For HTML,
  `pressjet_html::compile_with_sources` returns the compiled layout and its line map, and
  `inspect_html` attaches it as `sources`.
- **CLI.** `pressjet inspect <file> [--html [--css C] | --json | --data D] [--root DIR] [--json-report]
  [-o out.pdf]`. By default it prints a readable summary: pages with remaining room, page
  breaks with reasons and source lines, timings per phase, and fonts. With `--json-report` it
  prints the full report. Exit code 1 means the layout has errors, as with `check`.
- **Dev server.** `pressjet dev` computes the inspection for every revision and serves it at
  `/inspection/{rev}`, behind the same token and origin checks. `dev.html` does not use it yet.
- **WASM.** `renderDocument(layout, {inspect: true})` and `renderHtml(html, {inspect: true})`
  resolve to `{pdf, diagnostics, inspection}`. The renderer removes `inspect` (and `pages`) from
  the options before building the HTML request, because `compile` refuses unknown keys. Without
  the option, the result keeps its current shape.

### Performance targets

- **Inspection off.** No regression beyond noise: the median of `examples/speed.rs` on the
  existing corpus stays within ±2% of the base commit on the same machine. speed.rs runs the
  generate path, which is where the hooks live, so it measures them. The PDF bytes stay
  identical (existing determinism tests, plus a new on/off byte comparison on every fixture).
- **Inspection on.** At most 25% added to the median render time and at most 3× the PDF size in
  report bytes for the 500-line invoice. Both are recorded in the plan's results.

## Testing

- One fixture per pagination reason code, asserting its decision, reason and `remaining`.
- Box geometry agrees with the existing `fragments` for nodes without a transform and without text
  that overflows its frame. For those, fragments are border boxes.
- Margins are checked on a fixture with four unequal margins.
- HTML lines: a fixture with known element lines, including compiler-synthesized nodes.
- Caps: a document over 20,000 nodes gives `omittedBoxes > 0` and a valid report.
- Byte identity: every `spec/fixtures` layout renders the same bytes with inspection on and off.
- WASM parity: the WASM inspection equals the native one for the same input, timings excluded.
  This runs in the existing `wasm-preview` consumer test.
- The schema validates every report the tests produce.

## Left to the builder

- Internal type names and the module layout. Suggested: `layout/inspect.rs` for the box tree and
  `profile.rs` for timings.
- How margins are captured. Either `Frame` stores all four resolved margins, or they are resolved
  again from `Style` during inspection, as long as the values equal what layout used.
- The wording of the readable CLI summary.
