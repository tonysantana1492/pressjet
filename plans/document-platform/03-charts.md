# Charts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native `chart` node (bar, line, area, pie, donut, scatter) that is vector, accessible and deterministic.

**Architecture:** A chart is lowered to ordinary nodes (views, text and one bounded vector node) while the tree is built, before layout. Layout, pagination, `check`, tagging and inspection therefore need no chart-specific code. The chart is one `figure` with alternative text; an optional data table is emitted for assistive technology.

**Tech Stack:** Rust 1.100; no new dependency.

**Spec:** `plans/document-platform/00-design.md` (gap G8).

## Global Constraints

- Limits: `MAXIMUM_SERIES = 12`, `MAXIMUM_POINTS = 2_000` across all series, `MAXIMUM_CATEGORIES = 366`.
- Numbers in data are finite JSON numbers; anything else fails the request with the node path.
- Same input, same bytes: tick positions, colors and label text come from fixed rules below, never from locale or float formatting of the platform.
- Under `pdf-ua-1` and `pdf-ua-2`, a chart without `alt` is the existing missing-alternative-text error.
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- All values equal, or all zero: the axis still has a non-zero span and no division by zero.
- Negative values in a bar chart: bars grow down from the zero line, which is drawn.
- A pie with one slice of 100 %: a full circle, not a zero-length arc.
- A pie whose values sum to zero, or with a negative value: refused with a clear message.
- Category labels wider than their band: clamped with `maxLines: 2` and an ellipsis, never overlapping.

---

### Task 1: Scales and ticks (`layout/chart/scale.rs`)

**Files:**
- Create: `crates/pressjet-engine/src/layout/chart/mod.rs`, `crates/pressjet-engine/src/layout/chart/scale.rs`
- Modify: `crates/pressjet-engine/src/layout/mod.rs` (declare `chart`), `crates/pressjet-engine/Cargo.toml` (feature `charts`, in `default`)

**Interfaces:**
- Produces:

```rust
pub struct Scale { pub minimum: f64, pub maximum: f64, pub step: f64 }
impl Scale {
    /// A scale that contains [low, high] and zero when `include_zero`, with 4 to 8 ticks at 1, 2 or 5 × 10^n.
    pub fn nice(low: f64, high: f64, include_zero: bool) -> Scale;
    pub fn ticks(&self) -> Vec<f64>;
    pub fn position(&self, value: f64) -> f32; // 0.0 at minimum, 1.0 at maximum
}
/// Shortest decimal text for a tick, with grouping: 1250000 -> "1,250,000", 0.25 -> "0.25".
pub fn label(value: f64, step: f64) -> String;
```

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn nice_scales_use_round_steps() {
    let scale = Scale::nice(0.0, 87.0, true);
    assert_eq!((scale.minimum, scale.maximum, scale.step), (0.0, 100.0, 20.0));
    let scale = Scale::nice(-12.0, 31.0, true);
    assert_eq!((scale.minimum, scale.maximum, scale.step), (-20.0, 40.0, 10.0));
    assert_eq!(Scale::nice(0.0, 87.0, true).ticks(), vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
}

#[test]
fn flat_data_still_has_a_span() {
    let scale = Scale::nice(5.0, 5.0, false);
    assert!(scale.maximum > scale.minimum);
    let zero = Scale::nice(0.0, 0.0, true);
    assert_eq!((zero.minimum, zero.maximum), (0.0, 1.0));
}

#[test]
fn labels_are_grouped_and_never_show_float_noise() {
    assert_eq!(label(1_250_000.0, 250_000.0), "1,250,000");
    assert_eq!(label(0.30000000000000004, 0.1), "0.3");
    assert_eq!(label(-20.0, 10.0), "-20");
}
```

- [ ] **Step 2: Run** `$CARGO test -p pressjet-engine chart::scale`. Expected: FAIL.
- [ ] **Step 3: Implement.** Step = the smallest of `{1, 2, 5} × 10^n` giving at most 8 intervals; the decimals of a label are the decimals of `step`.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(engine): deterministic chart scales and tick labels`

### Task 2: The `chart` node and its lowering

**Files:**
- Create: `crates/pressjet-engine/src/layout/chart/bar.rs`, `line.rs`, `pie.rs`, `legend.rs`
- Modify: `crates/pressjet-engine/src/layout/tree.rs:372-470` (allowed properties per kind; build step), `layout/check.rs:263` (stop suggesting to remove `chart`), `spec/document.schema.json` (`$defs.chart`, added to `$defs.block`)

**Interfaces:**
- Consumes: `Scale`, `label` from Task 1; the `svg` node's vector painter (`layout/vector.rs`); `maxLines` from plan 01.
- Produces: the schema below and `chart::lower(properties: &Map<String, Value>, path: &str) -> Result<Value, String>`, which returns a `view` subtree with `role: "figure"` and the chart's `alt`.

```json
{ "type": "chart",
  "properties": {
    "kind": "bar | line | area | pie | donut | scatter",
    "alt": "string, required under PDF/UA",
    "categories": ["Jan", "Feb"],
    "series": [{ "name": "Revenue", "values": [120, 87], "color": "#2563eb" }],
    "points": [{ "name": "North", "values": [[1.5, 20], [2, 31]] }],
    "stacked": false, "horizontal": false,
    "legend": "none | top | bottom | right",
    "valueLabels": false, "grid": true, "dataTable": false,
    "axis": { "minimum": 0, "maximum": 100, "title": "USD" },
    "style": { "width": 360, "height": 200 } } }
```

`series` is for bar, line, area, pie and donut (pie and donut take exactly one series); `points` is for scatter. Default palette, in order: `#2563eb #f59e0b #10b981 #ef4444 #8b5cf6 #06b6d4 #f97316 #84cc16 #ec4899 #64748b #14b8a6 #a855f7`.

- [ ] **Step 1: Write the failing tests** in `layout/chart/mod.rs`:

```rust
#[test]
fn a_bar_chart_lowers_to_a_figure_with_bars_axis_and_labels() {
    let lowered = lower(&properties(json!({
        "kind": "bar", "alt": "Revenue by month", "categories": ["Jan", "Feb"],
        "series": [{ "name": "Revenue", "values": [120, 87] }], "style": { "width": 360, "height": 200 }
    })), "/children/0").unwrap();
    assert_eq!(lowered["properties"]["role"], "figure");
    assert_eq!(lowered["properties"]["alt"], "Revenue by month");
    let texts = text_of(&lowered);
    assert!(texts.contains(&"Jan".to_owned()) && texts.contains(&"120".to_owned()));
    assert_eq!(rectangles(&lowered).len(), 2);
}

#[test]
fn negative_bars_hang_from_a_drawn_zero_line() {
    let lowered = lower(&properties(json!({ "kind": "bar", "alt": "Net", "categories": ["A", "B"],
        "series": [{ "name": "Net", "values": [10, -5] }], "style": { "width": 300, "height": 150 } })), "/c").unwrap();
    let bars = rectangles(&lowered);
    assert!(bars[1].top >= bars[0].bottom - 0.01);
}

#[test]
fn bad_pies_and_oversized_data_are_refused() {
    let pie = |values: Value| lower(&properties(json!({ "kind": "pie", "alt": "x", "categories": ["A", "B"],
        "series": [{ "name": "s", "values": values }] })), "/c");
    assert_eq!(pie(json!([0, 0])).unwrap_err(), "Pressjet chart at /c: a pie needs a positive total");
    assert_eq!(pie(json!([3, -1])).unwrap_err(), "Pressjet chart at /c: a pie cannot show a negative value");
    assert!(pie(json!([1, 0])).is_ok());
    let many: Vec<f64> = vec![1.0; 2_001];
    assert!(lower(&properties(json!({ "kind": "line", "alt": "x", "series": [{ "name": "s", "values": many }] })), "/c").is_err());
}
```

`properties`, `text_of` and `rectangles` are test helpers over the lowered JSON.

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement the lowering.** The plot area is one `svg` node whose source is generated (bars as `rect`, lines and areas as `path`, slices as `path` arcs; a 100 % slice as a `circle`). Tick labels, category labels, titles, legend entries and value labels are `text` nodes in a flex layout around it, with `role: "artifact"` so the figure reads as one unit. Category labels get `maxLines: 2, textOverflow: "ellipsis"`.
- [ ] **Step 4: The accessible table.** With `dataTable: true`, append a visually zero-height `table` node (categories as header cells, one row per series) inside the figure, so tagged output carries the numbers. Test: under `standard: "pdf-ua-1"` the rendered chart passes the engine's existing PDF/UA self-check and the tagged text contains `Revenue 120 87`.
- [ ] **Step 5: Wire the kind** in `tree.rs`: `"chart"` nodes are replaced by `chart::lower(...)` before node construction; unknown properties fail as for other kinds.
- [ ] **Step 6: Render test** in `layout/mod.rs`: one document with a bar, a stacked area, a donut and a scatter chart renders one page; rasterized at 72 ppi, a pixel inside the first bar has the first palette color.
- [ ] **Step 7: Run** `$CARGO test -p pressjet-engine`, `python3 scripts/check-spec.py`, Gate A. Expected: PASS.
- [ ] **Step 8: Commit.** `feat(engine): chart node lowered to tagged vector figures`

### Task 3: Charts in HTML

**Files:**
- Modify: `crates/pressjet-html/src/build.rs` (element dispatch), `crates/pressjet-html/src/dom.rs` (custom element name), `docs/html.md`

**Interfaces:**
- Produces: `<pressjet-chart kind="bar" alt="…" data='{"categories":[…],"series":[…]}' style="width:360px;height:200px">` compiles to the native `chart` node; `width`/`height` come from CSS; other attributes map one to one to chart properties.

- [ ] **Step 1: Write the failing test** in `crates/pressjet-html/src/lib.rs`: the element above compiles to a node with `"type": "chart"`, `kind: "bar"` and `style.width == 270.0`; malformed JSON in `data` is reported as `ignored_html` naming the element.
- [ ] **Step 2: Run, implement, run.** `$CARGO test -p pressjet-html`. Expected: FAIL then PASS.
- [ ] **Step 3: Commit.** `feat(html): pressjet-chart element`

### Task 4: SDKs, templates, documentation

**Files:**
- Modify: `sdks/typescript/src/builders.ts`, `components.ts`, `types.ts`; `sdks/go/builders.go`; `sdks/php/src/` (new `Chart.php`, `functions.php`); `sdks/python/src/pressjet/_builders.py`, `_types.py`; `sdks/wasm/index.d.ts`; `spec/template.schema.json` (allow `chart` with `categories` and each series' `values` bindable to a field); `crates/pressjet-engine/src/template.rs`; `docs/document-format.md`; `crates/pressjet-server/src/guide.md` then `scripts/sync-skill.sh`; `CHANGELOG.md`
- Create: `spec/fixtures/charts.document.json`, `docs/guides/charts.md`

- [ ] **Step 1: Builders.** TypeScript `chart(properties)` and JSX `<Chart kind="bar" …/>`; Go `Chart(ChartProps{…})`; PHP `chart([...])`; Python `chart(kind=…, …)`. One conformance case per SDK rebuilds `charts.document.json`.
- [ ] **Step 2: Template binding.** Test in `template.rs`: a chart whose `series[0].values` is `["field", "monthly"]` expands with `{ "monthly": [1, 2, 3] }` to literal values; a non-array or a non-numeric element fails with the field path.
- [ ] **Step 3: Run** every SDK suite, `python3 scripts/check-spec.py`, `python3 scripts/check-docs.py`, Gate A and the perf check. Expected: green.
- [ ] **Step 4: Commit.** `feat(sdks): chart builders, template binding and guide`
