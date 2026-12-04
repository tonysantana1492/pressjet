# Paint and Vector Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gradients, blurred shadows and a wider SVG profile, in native documents and in the HTML path.

**Architecture:** Gradient and shadow values are parsed once into closed, bounded types in their own modules and painted by `layout/paint.rs` through krilla. The SVG painter in `layout/vector.rs` accepts more elements but keeps its byte, element and segment budgets. The HTML compiler only forwards the CSS values; the engine owns the grammar.

**Tech Stack:** Rust 1.100, krilla 0.8 (gradient paints, soft masks), usvg 0.50, csscolorparser 0.9.

**Spec:** `plans/surpass-forme/00-design.md` (gaps G5–G7).

## Global Constraints

- A document without `backgroundImage`, `boxShadow` or the new SVG elements renders the same bytes as on `bdad1e4`.
- Gradients: at most `MAXIMUM_STOPS = 16` stops. Shadows: at most `MAXIMUM_SHADOWS = 4` per node, blur at most `MAXIMUM_BLUR = 64.0` pt, and `MAXIMUM_SHADOW_PIXELS = 4_000_000` per document.
- PDF/A-2b and PDF/UA-1 output must stay valid with both features (veraPDF in `bench/pdf-profiles/check-native.py`).
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.

## Review Focus

- A gradient with two stops at the same offset (a hard edge): painted as a hard edge, no division by zero.
- A gradient on a box with `borderRadius` and a border: clipped to the rounded box like a flat background.
- A shadow on a box split across two pages: each fragment paints its own shadow, clipped at the page cut.
- 500 table rows with the same shadow: one mask image in the PDF, not 500.
- An SVG `<use>` that references itself or nests 40 levels: refused with a budget error, no stack overflow.

---

### Task 1: Gradient values (`layout/gradient.rs`)

**Files:**
- Create: `crates/pressjet-engine/src/layout/gradient.rs`
- Modify: `crates/pressjet-engine/src/layout/mod.rs` (declare the module)

**Interfaces:**
- Produces:

```rust
pub struct Stop { pub offset: f32, pub color: Color }            // offset in 0.0..=1.0
pub enum Gradient {
    Linear { angle: f32, stops: Vec<Stop> },                     // CSS degrees, 180 = top to bottom
    Radial { center: [f32; 2], stops: Vec<Stop> },               // center as fractions of the box
}
impl Gradient {
    pub fn parse(text: &str) -> Result<Gradient, &'static str>;
    /// Start and end points for a linear gradient inside a box, as CSS computes them.
    pub fn line(angle: f32, width: f32, height: f32) -> ([f32; 2], [f32; 2]);
}
```

- [ ] **Step 1: Write the failing tests** in `gradient.rs`:

```rust
#[test]
fn parses_css_linear_and_radial_gradients() {
    let linear = Gradient::parse("linear-gradient(90deg, #0ea5e9 0%, #6366f1 100%)").unwrap();
    assert!(matches!(&linear, Gradient::Linear { angle, stops } if *angle == 90.0 && stops.len() == 2));
    assert!(matches!(Gradient::parse("linear-gradient(to bottom right, red, blue)").unwrap(), Gradient::Linear { .. }));
    assert!(matches!(Gradient::parse("radial-gradient(circle at 25% 75%, #fff, #000)").unwrap(),
        Gradient::Radial { center, .. } if center == [0.25, 0.75]));
}

#[test]
fn missing_offsets_are_spread_evenly_and_never_decrease() {
    let Gradient::Linear { stops, .. } = Gradient::parse("linear-gradient(red, lime, blue)").unwrap() else { panic!() };
    assert_eq!(stops.iter().map(|stop| stop.offset).collect::<Vec<_>>(), vec![0.0, 0.5, 1.0]);
    let Gradient::Linear { stops, .. } = Gradient::parse("linear-gradient(red 60%, blue 20%)").unwrap() else { panic!() };
    assert_eq!(stops[1].offset, 0.6);
}

#[test]
fn refuses_what_it_does_not_paint() {
    assert_eq!(Gradient::parse("conic-gradient(red, blue)"), Err("Use linear-gradient or radial-gradient"));
    assert!(Gradient::parse(&format!("linear-gradient({})", vec!["red"; 17].join(","))).is_err());
    assert!(Gradient::parse("linear-gradient(red)").is_err());
}

#[test]
fn the_gradient_line_follows_css_corner_rules() {
    let (start, end) = Gradient::line(90.0, 200.0, 100.0);
    assert_eq!((start, end), ([0.0, 50.0], [200.0, 50.0]));
}
```

- [ ] **Step 2: Run** `$CARGO test -p pressjet-engine gradient`. Expected: FAIL, module missing.
- [ ] **Step 3: Implement.** Accept `Ndeg`, `to <side>`, `to <corner>`; stop offsets in `%` only; colors through `Color::parse`. `to <corner>` uses the CSS "magic corners" angle `atan2(height, width)`.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit.** `feat(engine): closed parser for linear and radial gradients`

### Task 2: Paint `backgroundImage`

**Files:**
- Modify: `crates/pressjet-engine/src/layout/paint.rs:128` (`paint_background`), `layout/style.rs` (`Style::background_image: Option<Rc<Gradient>>`), `layout/tree.rs` (`STYLE_KEYS`), `layout/check.rs`, `spec/document.schema.json` (`"backgroundImage": { "type": "string", "maxLength": 1024 }`)

**Interfaces:**
- Consumes: `Gradient` from Task 1.

- [ ] **Step 1: Write the failing test** in `layout/mod.rs`: render one 200×100 view with `backgroundImage: "linear-gradient(90deg, #ff0000, #0000ff)"`, rasterize page 1 at 72 ppi with the crate's `preview_pdf_pages`, and assert the pixel at x=10 is red-dominant (`r > 200 && b < 60`), the pixel at x=190 is blue-dominant, and the pixel at x=100 has `r` and `b` both between 100 and 160.
- [ ] **Step 2: Run.** Expected: FAIL, unknown style key.
- [ ] **Step 3: Implement.** `backgroundColor` paints first, the gradient over it, both inside the existing rounded clip. A stop with alpha below 1 uses krilla's stop opacity. An invalid value fails the request with the parser's message and the node path, like other closed values.
- [ ] **Step 4: Profiles.** Add a gradient page to the fixtures `bench/pdf-profiles/check-native.py` renders. Run it with veraPDF. Expected: PDF/A-2b and PDF/UA-1 pass.
- [ ] **Step 5: Run** `$CARGO test -p pressjet-engine` and Gate A. Expected: PASS, fixtures byte-identical.
- [ ] **Step 6: Commit.** `feat(engine): gradient backgrounds with backgroundImage`

### Task 3: Blurred shadows (`layout/shadow.rs`)

**Files:**
- Create: `crates/pressjet-engine/src/layout/shadow.rs`
- Modify: `layout/paint.rs:963` (`paint_node`, before the background), `layout/style.rs` (`Style::shadows: Vec<Shadow>`), `layout/tree.rs`, `spec/document.schema.json` (`"boxShadow": { "type": "string", "maxLength": 512 }`)

**Interfaces:**
- Produces:

```rust
pub struct Shadow { pub x: f32, pub y: f32, pub blur: f32, pub spread: f32, pub color: Color }
impl Shadow { pub fn parse_list(text: &str) -> Result<Vec<Shadow>, &'static str>; }
/// An 8-bit alpha mask of a rounded rectangle blurred by `blur`, at `scale` pixels per point.
pub fn mask(width: f32, height: f32, radius: [f32; 4], blur: f32, scale: f32) -> Mask;
pub struct Mask { pub width: u32, pub height: u32, pub alpha: Vec<u8> }
pub struct ShadowCache { /* keyed by quantized (width, height, radius, blur) */ }
```

- [ ] **Step 1: Write the failing tests** in `shadow.rs`:

```rust
#[test]
fn parses_css_shadows_and_refuses_inset() {
    let shadows = Shadow::parse_list("0 4pt 12pt rgba(0,0,0,0.25), 0 1pt 2pt 1pt #0003").unwrap();
    assert_eq!((shadows[0].y, shadows[0].blur, shadows[0].spread), (4.0, 12.0, 0.0));
    assert_eq!(shadows[1].spread, 1.0);
    assert_eq!(Shadow::parse_list("inset 0 0 4pt #000"), Err("Inset shadows are not available"));
    assert!(Shadow::parse_list("0 0 65pt #000").is_err());
}

#[test]
fn the_mask_is_opaque_inside_and_fades_to_nothing_within_the_blur() {
    let mask = mask(100.0, 40.0, [0.0; 4], 8.0, 1.0);
    let at = |x: u32, y: u32| mask.alpha[(y * mask.width + x) as usize];
    assert_eq!(at(mask.width / 2, mask.height / 2), 255);
    assert_eq!(at(0, 0), 0);
    let edge = at(8, mask.height / 2); // on the rectangle's left edge
    assert!((110..=145).contains(&edge));
}

#[test]
fn a_zero_blur_shadow_needs_no_mask() {
    assert!(Shadow::parse_list("2pt 2pt #000").unwrap()[0].is_sharp());
}
```

- [ ] **Step 2: Run.** Expected: FAIL.
- [ ] **Step 3: Implement the mask.** The mask extends `blur` points beyond the rectangle on every side. Rasterize the rounded rectangle with 4×4 supersampling into alpha, then three box blurs of width `w = round(sqrt(12·σ²/3 + 1))` with `σ = blur / 2` (the W3C approximation of a Gaussian). Scale: 2 px/pt, lowered so the mask never exceeds 512 px on its longer side.
- [ ] **Step 4: Paint.** A sharp shadow is a filled rounded path. A blurred one fills the shadow color through the mask as a soft-mask image, clipped to exclude the box itself. `ShadowCache` lives for the document: the same quantized key reuses one image XObject. The document budget `MAXIMUM_SHADOW_PIXELS` fails the request with `Shadow budget exceeded` when crossed.
- [ ] **Step 5: Tests in `layout/mod.rs`:** (a) a shadowed card rasterized at 72 ppi has a pixel 4 pt below its bottom edge darker than the page and lighter than the shadow color; (b) 500 rows with the same shadow produce a PDF containing exactly one mask image (count `/SMask` image objects with `lopdf`); (c) a shadowed box split over two pages renders two pages without error.
- [ ] **Step 6: Profiles and gates.** veraPDF on a shadow fixture (PDF/A-2b allows soft masks), Gate A, perf check. Expected: green.
- [ ] **Step 7: Commit.** `feat(engine): blurred box shadows drawn as cached soft masks`

### Task 4: Wider SVG profile

**Files:**
- Modify: `crates/pressjet-engine/src/layout/vector.rs` (element allow-list at lines 30–44, `validate`, `paint`), `docs/document-format.md` (SVG section)

**Interfaces:**
- Produces: accepted elements gain `use`, `symbol`, `clipPath`, `linearGradient`, `radialGradient`, `stop`, `style`, `text`, `tspan`. New constant `MAXIMUM_TEXT_BYTES: usize = 4 * 1024` per SVG.

- [ ] **Step 1: Write the failing tests** in `vector.rs`:

```rust
#[test]
fn accepts_use_clip_gradient_and_style() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40">
      <defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
      <clipPath id="c"><circle cx="20" cy="20" r="18"/></clipPath><rect id="r" width="40" height="40"/></defs>
      <style>.a{fill:url(#g)}</style><use href="#r" class="a" clip-path="url(#c)"/></svg>"##;
    assert!(Vector::parse(svg, &mut 20_000).is_ok());
}

#[test]
fn refuses_images_filters_and_runaway_use() {
    let image = r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="x.png"/></svg>"#;
    assert!(Vector::parse(image, &mut 20_000).is_err());
    let filter = r#"<svg xmlns="http://www.w3.org/2000/svg"><filter id="f"/></svg>"#;
    assert!(Vector::parse(filter, &mut 20_000).is_err());
    let recursive = r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#a"/></g></svg>"##;
    assert!(Vector::parse(recursive, &mut 20_000).is_err());
}
```

- [ ] **Step 2: Run.** Expected: FAIL, `use` is refused today.
- [ ] **Step 3: Implement.** usvg already resolves `use`, `style` and clip paths into its tree; `paint` maps `usvg::Paint::LinearGradient` and `RadialGradient` to krilla gradient paints and pushes clip paths. The segment budget counts segments after `use` expansion.
- [ ] **Step 4: Real text.** `<text>` and `<tspan>` with `x`, `y`, `font-size`, `font-family`, `font-weight`, `fill` and `text-anchor` are shaped by the engine (`Shaped::new`) and painted as text, so they stay selectable and are embedded once. Refuse `textPath`, stroked text and per-character position lists with `Unsupported SVG text feature`. Test: an SVG with `<text x="10" y="20">Total 42</text>` renders a PDF whose extracted text (helper used by the existing tagged-text tests) contains `Total 42`.
- [ ] **Step 5: Pixel check.** Extend `tools/site/check-render.mjs`'s logo and swatch check with the gradient-and-clip SVG above. Run it. Expected: PASS.
- [ ] **Step 6: Commit.** `feat(engine): SVG use, clip paths, gradients, styles and real text`

### Task 5: HTML path

**Files:**
- Modify: `crates/pressjet-html/src/css.rs:704` (`background` shorthand), `crates/pressjet-html/src/build.rs:373` (`box_style`), `crates/pressjet-html/src/svg.rs` (inline `<svg>` allow-list), `docs/html.md:73` (remove `box-shadow` from the unsupported list)

**Interfaces:**
- Consumes: `backgroundImage`, `boxShadow`, the SVG profile.
- Produces: `background-image` and the gradient part of `background` → `backgroundImage`; `box-shadow` → `boxShadow` with lengths converted to points; `url(...)` backgrounds, `repeating-*-gradient`, `conic-gradient` and `inset` keep going to `ignored_css`.

- [ ] **Step 1: Write the failing test** in `crates/pressjet-html/src/lib.rs` tests: compile `<div style="background:linear-gradient(90deg,#f00,#00f);box-shadow:0 4px 12px rgba(0,0,0,.25)">x</div>`; assert the view style holds `"backgroundImage": "linear-gradient(90deg,#f00,#00f)"` and `"boxShadow": "0 3pt 9pt rgba(0,0,0,.25)"`, and `ignored_css` is empty.
- [ ] **Step 2: Run** `$CARGO test -p pressjet-html`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Chromium comparison.** Add `gradient-card.html` and `shadow-card.html` to `bench/fidelity/fixtures` and its corpus; record their Chromium references and scores with `bench/fidelity/run.sh bench/fidelity/chromium.py record $BIN`, then run `$GATE_B`. Expected: both fixtures within the corpus thresholds, no other fixture further from Chromium.
- [ ] **Step 5: Commit.** `feat(html): gradients, box shadows and the wider inline SVG profile`

### Task 6: SDKs, documentation and changelog

**Files:**
- Modify: the four SDK style types and `sdks/wasm/index.d.ts` (`backgroundImage`, `boxShadow`), `docs/document-format.md`, `crates/pressjet-server/src/guide.md` then `scripts/sync-skill.sh`, `docs/comparison.md`, `CHANGELOG.md`
- Create: `spec/fixtures/paint.document.json` (a card with a gradient header, a blurred shadow and an SVG logo with a gradient)

- [ ] **Step 1: Add the properties and one conformance case per SDK** rebuilding `paint.document.json`.
- [ ] **Step 2: Run** every SDK suite, `python3 scripts/check-spec.py`, `python3 scripts/check-docs.py`, Gate A and the perf check. Expected: green.
- [ ] **Step 3: Commit.** `feat(sdks): gradients and shadows in every SDK`
