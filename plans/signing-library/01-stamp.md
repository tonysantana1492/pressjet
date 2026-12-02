# Phase 1: Stamp Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A public `stamp` operation that puts PNG images, short text and a diagonal watermark (for example `VOIDED`) on any unsigned PDF, available from the engine, `POST /v1/stamp` and every SDK.

**Architecture:** A new engine module `stamp` loads the PDF with lopdf, refuses what cannot be stamped safely, and appends one Form XObject per mark to each page, isolated from the page's own content the way `form_flatten.rs` does it. Mark coordinates are in the page space `rasterize` draws: the module takes hayro's `initial_transform` for each page and inverts it, so a mark lands on the pixel `rasterize` shows. The server reaches it as `Operation::Stamp` through the existing worker pool; two new refusal codes cross the worker boundary through a new status byte.

**Tech Stack:** Rust 1.100, lopdf 0.47, hayro 0.9 (page geometry, test rasterisation), image 0.25 (PNG decode), axum 0.8. SDKs: TypeScript (vitest), Go 1.26, PHP 8.3 (phpunit, phpstan), Python 3.11 (pytest).

**Spec:** `plans/signing-library/00-design.md`, §5.12 (the operation), §5.10 (codes), §6 (HTTP, size, permission), §8 (tests), §9 phase 1. Later phases get their own plans.

## Global Constraints

- Branch `feat/signing-library`, PR target `release/beta-8`. Work only in this worktree.
- No Rust toolchain on the host. Every `cargo` command runs as:
  `docker run --rm --user "$(id -u):$(id -g)" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -v "$HOME/.cache/pressjet-signing-library":/cache -v "$PWD":/app -w /app rust:1.100-slim-trixie cargo …`
  (create the cache directory first). Below this is written `$CARGO …`.
- `unsafe_code = "deny"` (workspace lint). No new crate dependencies: lopdf, hayro, image, serde and base64 are already in `pressjet-engine`.
- The engine stays pure computation: no files, network, clock or threads.
- CI gates: `$CARGO fmt --all --check`, `$CARGO clippy --workspace --all-targets --locked -- -D warnings`, `$CARGO test --workspace --locked`, `python scripts/check-spec.py`.
- Limits, verbatim from the spec: PDF at most 16 MiB and within `Limits::maximum_pages`; at most 32 images, each a PNG of at most 128 KiB and 1,000,000 pixels, all together within `Limits::maximum_pixels`; at most 256 marks; text marks Latin-1, at most 64 characters, box at least 44×20 points; watermark label Latin-1, at most 24 characters.
- Refused inputs: encrypted (also with an empty user password), needing xref recovery, with form fields, flagged by `pdf_signature::protected_by_signature`.
- No certificate, no key ring, no `signatures: "remove"` option. No per-operation request limit. No MCP tool.
- Public repository: nothing here goes under `docs/` except the user documentation in Task 7.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

Each line has its test in the task named.

1. **A page whose content leaves the graphics state changed** (unbalanced `q`, a `cm` without restore): the mark must still land in its box. Task 2, `marks_ignore_the_page_graphics_state`.
2. **Stamping a PDF that was already stamped**: the second pass must not reuse or overwrite the first pass's XObject names. Task 2, `stamping_twice_keeps_both_marks`.
3. **Page attributes inherited from the `Pages` node** (`MediaBox`, `Resources`, `Rotate` not on the page itself): geometry and resources must still resolve. Task 2, `marks_follow_inherited_page_attributes`.
4. **PNG variants a signature pad or scanner produces**: palette, 16-bit, greyscale with alpha, interlaced. All must embed; alpha must stay transparent. Task 2, `embeds_every_png_colour_type`.
5. **Numbers that are not sane boxes**: NaN, negative, zero-sized, page 0, a page past the end, a box half outside the page. All refused, none panics. Task 1, `refuses_boxes_that_are_not_on_a_page`.

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/pressjet-engine/src/stamp.rs` (create) | Public types, limits, request validation, `stamp()`, JSON request for the job path. |
| `crates/pressjet-engine/src/stamp/source.rs` (create) | Loading and refusing PDFs; per-page geometry from hayro. |
| `crates/pressjet-engine/src/stamp/image.rs` (create) | PNG bytes → image XObject with soft mask. |
| `crates/pressjet-engine/src/stamp/paint.rs` (create) | Mark, text and watermark Form XObjects; appending them to a page. |
| `crates/pressjet-engine/src/stamp/tests.rs` (create) | Fixtures and tests. |
| `crates/pressjet-engine/src/{lib,operation,job,error}.rs` (modify) | Exports, `Operation::Stamp`, job dispatch, `Error::code`. |
| `crates/pressjet-server/src/{protocol,pool,server}.rs` (modify) | Coded refusals, titles. |
| `crates/pressjet-server/tests/service.rs` (modify) | HTTP test. |
| `crates/pressjet/src/lib.rs`, `crates/pressjet/tests/pipeline.rs` (modify) | Rust SDK method. |
| `spec/openapi.yaml`, `docs/api/operations.md`, `docs/errors.md`, `docs/http-api.md`, `docs/sdk-design.md` (modify) | Contract and user documentation. |
| `sdks/{typescript,go,php,python}` (modify) | One method and two error codes each. |

---

### Task 1: Types, limits and refusing what cannot be stamped

**Files:**
- Create: `crates/pressjet-engine/src/stamp.rs`, `crates/pressjet-engine/src/stamp/source.rs`, `crates/pressjet-engine/src/stamp/tests.rs`
- Create: `spec/fixtures/stamp/empty-password.pdf`
- Modify: `crates/pressjet-engine/src/lib.rs` (add `mod stamp;` and the re-export below)

**Interfaces:**
- Produces (in `stamp.rs`, re-exported from `lib.rs`):

```rust
pub const MAX_STAMP_PDF_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_STAMP_IMAGES: usize = 32;
pub const MAX_STAMP_IMAGE_BYTES: usize = 128 * 1024;
pub const MAX_STAMP_IMAGE_PIXELS: u64 = 1_000_000;
pub const MAX_STAMP_MARKS: usize = 256;
pub const MAX_WATERMARK_CHARS: usize = 24;

#[derive(Clone, Debug, PartialEq)]
pub enum StampContent { Image(usize), Text(String) }

/// One-based page; a box in points from the top-left of the page as `rasterize` draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct StampMark { pub page: usize, pub x: f32, pub y: f32, pub width: f32, pub height: f32, pub content: StampContent }

#[derive(Clone, Copy, Debug, Default)]
pub struct StampRequest<'a> { pub images: &'a [&'a [u8]], pub marks: &'a [StampMark], pub watermark: Option<&'a str> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampError { InvalidPdf, SignedPdf, FormFields, UnsupportedPage, InvalidRequest, InvalidMark, InvalidImage, LimitExceeded, WriteFailed }

pub fn stamp(pdf: &[u8], request: &StampRequest<'_>, limits: &Limits) -> Result<Vec<u8>, StampError>;
```

- Produces (in `stamp/source.rs`, crate-private), used by Tasks 2 and 3:

```rust
pub(super) struct Page { pub id: lopdf::ObjectId, pub width: f32, pub height: f32, pub to_user: [f32; 6] }
pub(super) struct Source { pub document: lopdf::Document, pub pages: Vec<Page> }
pub(super) fn load(pdf: &[u8], limits: &Limits) -> Result<Source, StampError>;
```

`Display` for `StampError`, exact text (the server shows it as `detail`): `InvalidPdf` "Invalid PDF"; `SignedPdf` "Stamping needs an unsigned PDF"; `FormFields` "Flatten the form fields before stamping"; `UnsupportedPage` "A page cannot be stamped consistently with its preview"; `InvalidRequest` "Send at least one mark or a watermark"; `InvalidMark` "A mark falls outside its page, is too small or its text does not fit"; `InvalidImage` "A stamp image is not a PNG within the limits"; `LimitExceeded` "Stamp budget exceeded"; `WriteFailed` "Unable to write the stamped PDF".

- [ ] **Step 1: Generate the encrypted fixture**

```bash
mkdir -p spec/fixtures/stamp
docker run --rm -v "$PWD":/app -w /app debian:trixie-slim sh -c '
  apt-get update -qq && apt-get install -y -qq qpdf >/dev/null
  printf "%s\n" "%PDF-1.7" \
    "1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj" \
    "2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj" \
    "3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj" \
    "trailer << /Root 1 0 R >>" "%%EOF" > /tmp/plain.pdf
  qpdf /tmp/plain.pdf /tmp/fixed.pdf || true
  qpdf --encrypt "" owner-secret 256 -- /tmp/fixed.pdf spec/fixtures/stamp/empty-password.pdf'
grep -c /Encrypt spec/fixtures/stamp/empty-password.pdf
```

Expected: `1` or more. The first `qpdf` call rebuilds the hand-written file's cross-reference table and
may warn; the second writes a PDF that opens without a password and names `/Encrypt`.

- [ ] **Step 2: Write the failing tests** in `stamp/tests.rs` (`#[cfg(test)] mod tests;` from `stamp.rs`)

A `fixture(rotation: i32, unit: f64) -> Vec<u8>` helper copied in shape from `redact/tests.rs::fixture` (MediaBox `0 0 260 200`, CropBox `10 12 250.25 191.25`), and `const LIMITS: Limits = Limits { maximum_pages: 8, maximum_pixels: 24_000_000, maximum_nodes: 10_000, maximum_response_bytes: 32 << 20 };`. A `png(width, height, rgba: [u8; 4]) -> Vec<u8>` helper built with the `image` crate.

```rust
#[test]
fn refuses_inputs_that_cannot_be_stamped() {
    let mark = |page| StampMark { page, x: 20.0, y: 20.0, width: 60.0, height: 20.0, content: StampContent::Image(0) };
    let image = png(8, 8, [255, 0, 255, 255]);
    let request = |marks: &[StampMark]| stamp(&fixture(0, 1.0), &StampRequest { images: &[&image], marks, watermark: None }, &LIMITS);
    let with = |pdf: &[u8]| stamp(pdf, &StampRequest { images: &[&image], marks: &[mark(1)], watermark: None }, &LIMITS);

    assert_eq!(with(b"not a pdf"), Err(StampError::InvalidPdf));
    assert_eq!(with(include_bytes!("../../../../spec/fixtures/stamp/empty-password.pdf")), Err(StampError::InvalidPdf));
    assert_eq!(with(&signed_fixture()), Err(StampError::SignedPdf));
    assert_eq!(with(&permissions_fixture()), Err(StampError::SignedPdf));   // catalog /Perms
    assert_eq!(with(&form_fixture()), Err(StampError::FormFields));          // AcroForm with one text field
    assert_eq!(with(&xfa_fixture()), Err(StampError::FormFields));
    assert_eq!(with(&vec![b'%'; MAX_STAMP_PDF_BYTES + 1]), Err(StampError::LimitExceeded));
    assert_eq!(stamp(&fixture(0, 1.0), &StampRequest::default(), &LIMITS), Err(StampError::InvalidRequest));
    assert_eq!(request(&vec![mark(1); MAX_STAMP_MARKS + 1]), Err(StampError::LimitExceeded));
    let few_pages = Limits { maximum_pages: 0, ..LIMITS };
    assert_eq!(stamp(&fixture(0, 1.0), &StampRequest { images: &[&image], marks: &[mark(1)], watermark: None }, &few_pages), Err(StampError::LimitExceeded));
}

#[test]
fn refuses_boxes_that_are_not_on_a_page() {
    // The fixture's visible page is 240.25 × 179.25 points.
    let image = png(8, 8, [255, 0, 255, 255]);
    for (page, x, y, width, height) in [
        (0, 20.0, 20.0, 60.0, 20.0), (2, 20.0, 20.0, 60.0, 20.0),
        (1, -1.0, 20.0, 60.0, 20.0), (1, 200.0, 20.0, 60.0, 20.0), (1, 20.0, 170.0, 60.0, 20.0),
        (1, 20.0, 20.0, 0.0, 20.0), (1, 20.0, 20.0, 60.0, -5.0),
        (1, f32::NAN, 20.0, 60.0, 20.0), (1, 20.0, 20.0, f32::INFINITY, 20.0),
    ] {
        let marks = [StampMark { page, x, y, width, height, content: StampContent::Image(0) }];
        assert_eq!(stamp(&fixture(0, 1.0), &StampRequest { images: &[&image], marks: &marks, watermark: None }, &LIMITS), Err(StampError::InvalidMark));
    }
    let missing = [StampMark { page: 1, x: 20.0, y: 20.0, width: 60.0, height: 20.0, content: StampContent::Image(1) }];
    assert_eq!(stamp(&fixture(0, 1.0), &StampRequest { images: &[&image], marks: &missing, watermark: None }, &LIMITS), Err(StampError::InvalidMark));
}
```

`signed_fixture` adds an object `{Type: Sig, ByteRange: [0 0 0 0]}`; `permissions_fixture` adds `Perms` to the catalog; `form_fixture` adds `AcroForm {Fields: [<one /FT /Tx field>]}`; `xfa_fixture` adds `AcroForm {Fields: [], XFA: <stream>}`. Build them from `fixture` with lopdf.

- [ ] **Step 3: Run to verify they fail**

Run: `$CARGO test -p pressjet-engine stamp::tests`
Expected: compile error, `stamp` not found.

- [ ] **Step 4: Implement the types, `load` and the request checks**

`load` order, each step returning the named error:
1. length over `MAX_STAMP_PDF_BYTES` → `LimitExceeded`.
2. `crate::merge::load` fails → `InvalidPdf`. If the empty-password fixture loads here (lopdf decrypted it silently), also refuse when the trailer still names `Encrypt` or lopdf reports an encryption state; the test decides which check is needed.
3. `document.xref_recovery.is_some()` → `InvalidPdf`.
4. `crate::pdf_signature::protected_by_signature` → `SignedPdf`.
5. The catalog has an `AcroForm` (dereferenced) with `XFA` or a non-empty `Fields` array → `FormFields`.
6. Zero pages → `InvalidPdf`; more than `limits.maximum_pages` → `LimitExceeded`.
7. Geometry: open the same bytes with `hayro::hayro_syntax::Pdf`, match each hayro page to its lopdf page by object id as `redact.rs:286-290` does (mismatch → `InvalidPdf`). `width`/`height` are `page.render_dimensions()`. `to_user` is the inverse of `page.initial_transform(true).to_kurbo()` (the user-space → displayed-space transform `redact/pixels.rs:51` uses, **without** the `UserUnit` factor, because `rasterize` ignores it). A non-finite or non-invertible transform, or a size outside `1.0..=14_400.0`, → `UnsupportedPage`.

`stamp` checks, before painting: no marks and no watermark → `InvalidRequest`; counts over the limits → `LimitExceeded`; every mark has `page` in `1..=pages`, finite numbers, `width > 0`, `height > 0`, `x >= 0`, `y >= 0`, `x + width <= page.width + 0.01`, `y + height <= page.height + 0.01`, and an `Image` index inside `images` → otherwise `InvalidMark`. Painting is `todo!()` until Task 2.

- [ ] **Step 5: Run to verify they pass**

Run: `$CARGO test -p pressjet-engine stamp::tests`
Expected: both tests pass.

- [ ] **Step 6: Commit**

```bash
git add crates/pressjet-engine/src/stamp.rs crates/pressjet-engine/src/stamp crates/pressjet-engine/src/lib.rs spec/fixtures/stamp
git commit -m "feat(engine): refuse PDFs and boxes that cannot be stamped"
```

---

### Task 2: Image marks that land where `rasterize` shows them

**Files:**
- Create: `crates/pressjet-engine/src/stamp/image.rs`, `crates/pressjet-engine/src/stamp/paint.rs`
- Modify: `crates/pressjet-engine/src/stamp.rs`, `crates/pressjet-engine/src/stamp/tests.rs`

**Interfaces:**
- Consumes: `Source`, `Page` from Task 1.
- Produces (crate-private), used by Task 3:

```rust
// stamp/image.rs — one image XObject per input, with an SMask when any pixel is not opaque.
pub(super) struct Embedded { pub id: lopdf::ObjectId, pub width: u32, pub height: u32 }
pub(super) fn embed(document: &mut lopdf::Document, png: &[u8], pixels_left: &mut u64) -> Result<Embedded, StampError>;

// stamp/paint.rs
/// A Form XObject with BBox [0 0 width height] and its own Resources, in a y-up space.
pub(super) fn form(document: &mut lopdf::Document, width: f32, height: f32, resources: lopdf::Dictionary, content: Vec<u8>) -> lopdf::ObjectId;
/// Appends `forms` to the page, each drawn with its own matrix, after isolating the existing content.
pub(super) fn append(document: &mut lopdf::Document, page: lopdf::ObjectId, forms: &[(lopdf::ObjectId, [f32; 6])]) -> Result<(), StampError>;
/// local (u, v) y-up inside a box at reader (x, y) of height h → page user space.
pub(super) fn placement(page: &Page, x: f32, y: f32, height: f32) -> [f32; 6];
```

- [ ] **Step 1: Write the failing tests**

A helper `shown(pdf: &[u8], scale: f32) -> image::RgbaImage` that calls `crate::raster::rasterize(pdf, Some(&json!({"scale": scale})), &LIMITS)`, takes page 1's PNG and decodes it. A helper `assert_box(image, scale, (x, y, w, h), colour)` asserting the pixel at the box centre is `colour` (±6 per channel) and the four pixels 3 points outside each edge's midpoint are not.

```rust
const MAGENTA: [u8; 4] = [255, 0, 255, 255];

#[test]
fn image_marks_land_where_rasterize_shows_them() {
    let image = png(8, 8, MAGENTA);
    for (rotation, unit) in [(0, 1.0), (90, 1.0), (180, 1.0), (270, 1.0), (0, 2.0), (90, 2.0)] {
        let marks = [StampMark { page: 1, x: 40.0, y: 30.0, width: 60.0, height: 60.0, content: StampContent::Image(0) }];
        let out = stamp(&fixture(rotation, unit), &StampRequest { images: &[&image], marks: &marks, watermark: None }, &LIMITS).unwrap();
        assert_box(&shown(&out, 2.0), 2.0, (40.0, 30.0, 60.0, 60.0), MAGENTA);
    }
}

#[test]
fn an_image_keeps_its_proportions_and_transparency() {
    // 40×10 image in a 60×60 box: drawn 60×15, centred, so the box's top and bottom stay page-coloured.
    let wide = png(40, 10, MAGENTA);
    let clear = png(8, 8, [255, 0, 255, 0]);
    // assert: centre pixel magenta; pixel at (70, 35) and (70, 85) not magenta.
    // assert: a fully transparent image changes no pixel compared with the unstamped page.
}

#[test] fn marks_ignore_the_page_graphics_state() { /* fixture content "q 3 0 0 3 50 50 cm" with no Q; same assert_box */ }
#[test] fn marks_follow_inherited_page_attributes() { /* MediaBox, Rotate 90 and Resources only on the Pages node */ }
#[test] fn marks_follow_a_shifted_media_box() { /* MediaBox [100 50 360 250], no CropBox */ }
#[test] fn stamping_twice_keeps_both_marks() { /* stamp at (20,20) then stamp the result at (120,20); both boxes magenta */ }
#[test] fn embeds_every_png_colour_type() { /* palette, 16-bit RGB, grey+alpha, interlaced: each stamps and shows its colour */ }

#[test]
fn refuses_images_outside_the_limits() {
    // not a PNG (a JPEG header) → InvalidImage; 129 KiB of PNG → InvalidImage; 1001×1000 PNG → InvalidImage;
    // two 1000×1000 PNGs with Limits { maximum_pixels: 1_500_000, .. } → LimitExceeded.
}

#[test]
fn the_stamped_pdf_is_still_stampable_and_mergeable() {
    // out loads with crate::merge::load, has the same page count, and merge_pdf_slices(&[&out, &out]) succeeds.
}
```

Write the elided bodies fully in the test file, in the style of the first test.

- [ ] **Step 2: Run to verify they fail**

Run: `$CARGO test -p pressjet-engine stamp::tests`
Expected: the new tests panic at `todo!()`.

- [ ] **Step 3: Implement `embed`**

Check the byte length, then read the dimensions with `image::ImageReader::with_format(Cursor::new(png), ImageFormat::Png).into_dimensions()` before decoding; refuse over `MAX_STAMP_IMAGE_PIXELS` (`InvalidImage`) and subtract from `pixels_left` (`LimitExceeded`). Decode to RGBA8. Write an image XObject `DeviceRGB`, 8 bits, Flate-compressed, and, only when some alpha is below 255, an `SMask` image `DeviceGray`, 8 bits. `redact/pixels.rs:83-90` is the existing example of writing an image XObject with lopdf.

- [ ] **Step 4: Implement `placement`, `form` and `append`**

`placement` is `page.to_user` composed with `[1, 0, 0, -1, x, y + height]` (apply the flip first, then `to_user`).

`append` follows `form_flatten.rs::paint_page`: copy the page's resources (direct, else the first inherited dictionary), copy its `XObject` dictionary, pick names `PressjetStamp{n}` that are not already present, add a prefix content stream `q`, and a suffix stream. The suffix is:

```
Q
/Artifact BMC
q a b c d e f cm /PressjetStamp1 Do Q
…
EMC
```

`/Artifact` keeps the marks out of the reading order of a tagged PDF without touching its structure tree.

An image mark's form holds the image scaled to fit the box, centred: with `s = min(width / image.width, height / image.height)`, content `q {image.width·s} 0 0 {image.height·s} {(width − image.width·s)/2} {(height − image.height·s)/2} cm /Im Do Q`, and `Resources` `{XObject: {Im: <embedded id>}}`. Each input image is embedded once and shared by its marks.

`stamp` saves with `document.save_to` (a full rewrite) and returns `LimitExceeded` over `limits.maximum_response_bytes`, `WriteFailed` on a write error.

- [ ] **Step 5: Run to verify they pass**

Run: `$CARGO test -p pressjet-engine stamp::tests`
Expected: all pass. If a rotation case fails, the composition order in `placement` is reversed; the test is the reference, not this plan.

- [ ] **Step 6: Commit**

```bash
git add crates/pressjet-engine/src/stamp.rs crates/pressjet-engine/src/stamp
git commit -m "feat(engine): stamp PNG marks in the page space rasterize draws"
```

---

### Task 3: Text marks and the watermark

**Files:**
- Modify: `crates/pressjet-engine/src/stamp/paint.rs`, `crates/pressjet-engine/src/stamp.rs`, `crates/pressjet-engine/src/stamp/tests.rs`

**Interfaces:**
- Consumes: `form`, `append`, `placement` from Task 2; `crate::signing_flow::valid_signing_name`.
- Produces: nothing new outside the module. `stamp` now honours `StampContent::Text` and `StampRequest::watermark`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn text_marks_follow_the_rules_seal_uses() {
    let text = |value: &str, width, height| stamp(&fixture(0, 1.0), &StampRequest {
        images: &[], watermark: None,
        marks: &[StampMark { page: 1, x: 20.0, y: 20.0, width, height, content: StampContent::Text(value.into()) }],
    }, &LIMITS);

    let out = text("Ana Ruiz", 180.0, 40.0).unwrap();
    assert!(page_text(&out).contains("Ana Ruiz"));            // see Step 3 for this helper
    assert_eq!(text("Ana Ruiz", 43.0, 40.0), Err(StampError::InvalidMark));   // under 44 wide
    assert_eq!(text("Ana Ruiz", 180.0, 19.0), Err(StampError::InvalidMark));  // under 20 high
    assert_eq!(text("", 180.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text(" Ana", 180.0, 40.0), Err(StampError::InvalidMark));      // not trimmed
    assert_eq!(text("安娜", 180.0, 40.0), Err(StampError::InvalidMark));       // not Latin-1
    assert_eq!(text(&"a".repeat(65), 500.0, 40.0), Err(StampError::InvalidMark));
    assert_eq!(text("A long legal name", 60.0, 40.0), Err(StampError::InvalidMark)); // (60−12) < 6·1.1·17
}

#[test]
fn text_reads_upright_on_a_rotated_page() {
    // Rotate 90: the dark pixels of "Ana Ruiz" in shown() span wider than tall inside the box.
}

#[test]
fn a_watermark_crosses_every_page_and_stays_see_through() {
    // Two-page fixture with a black rectangle under the page centre.
    // After stamp(watermark: Some("VOIDED")): each page has reddish pixels (r > g + 40) on its diagonal
    // near the centre, none in the top-left and bottom-right 10% corners, and the black rectangle's
    // pixels under the label are darker than pure watermark red (the label is not opaque).
    // "VOIDED" is not extractable as page text order-breaking content: the PDF still loads and merges.
}

#[test]
fn refuses_a_watermark_label_outside_the_rules() {
    // "" , 25 characters, "作废", " VOID" → InvalidMark.
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `$CARGO test -p pressjet-engine stamp::tests`
Expected: the new tests fail (`todo!()` or unimplemented branch).

- [ ] **Step 3: Implement text marks**

Valid when `valid_signing_name(text)` and `width >= 44.0 && height >= 20.0 && (width − 12.0) >= 6.0 * 1.1 * chars`. The form's content is what `signing_flow::appearance` draws, in the form's own y-up space: clip to the box, fill `0.10 0.20 0.32`, font `Helvetica` with `WinAnsiEncoding`, size `min(12, (width − 12) / (1.1 · chars))`, origin `(6, (height − size) / 2)`, bytes `text.chars().map(|c| c as u8)`. The font dictionary lives in the form's `Resources`, so the page's fonts are untouched.

For the test helper, add `fn page_text(pdf: &[u8]) -> String` in `stamp/tests.rs` using `lopdf::Document::extract_text(&[1])`; do not add a public API.

- [ ] **Step 4: Implement the watermark**

The label passes `valid_signing_name` and has at most `MAX_WATERMARK_CHARS` characters, else `InvalidMark`. One form per page, `BBox [0 0 W H]` (the page's displayed size), placed with `placement(page, 0.0, 0.0, H)`. Inside, with `D = sqrt(W² + H²)`, `n` = characters, `size = min(0.7·D / (0.6·n), 0.25·min(W, H))`:

```
/GS gs
BT /F 1 Tf  cosθ sinθ −sinθ cosθ tx ty Tm  (LABEL) Tj ET
```

with `θ = atan2(H, W)`, font `Helvetica-Bold` (`WinAnsiEncoding`), fill `0.80 0.10 0.10`, `ExtGState` `GS = {ca: 0.25}`, and `(tx, ty)` chosen so a run of estimated length `0.6·size·n` and cap height `0.72·size` is centred on `(W/2, H/2)`. Watermark forms are appended after the page's marks.

- [ ] **Step 5: Run to verify they pass**

Run: `$CARGO test -p pressjet-engine stamp::tests`
Expected: all pass.

- [ ] **Step 6: Commit**

```bash
git add crates/pressjet-engine/src/stamp.rs crates/pressjet-engine/src/stamp
git commit -m "feat(engine): stamp text marks and a diagonal watermark"
```

---

### Task 4: `Operation::Stamp` and refusal codes in the engine

**Files:**
- Modify: `crates/pressjet-engine/src/operation.rs`, `crates/pressjet-engine/src/job.rs`, `crates/pressjet-engine/src/error.rs`, `crates/pressjet-engine/src/stamp.rs`
- Modify (compile fixes only): every `match` on `Operation` and every `Error { .. }` literal the compiler reports, including `crates/pressjet-server/src/worker.rs`

**Interfaces:**
- Produces:
  - `Operation::Stamp = 13`, path `"/v1/stamp"`, in `Operation::ALL` (now 11 entries), content type `application/pdf`.
  - `pub code: Option<&'static str>` on `pressjet_engine::Error`; `Error::request` and `Error::from_reason` set `None`.
  - `impl From<StampError> for Error`:

    | Variant | `kind` | `code` |
    |---|---|---|
    | `SignedPdf` | `Document` | `Some("pdf_already_signed")` |
    | `FormFields` | `Document` | `Some("pdf_has_form_fields")` |
    | `InvalidRequest` | `Request` | `None` |
    | `LimitExceeded` | `Limit` | `None` |
    | everything else | `Document` | `None` |

    `message` is the variant's `Display`.
  - Request body for `run(Operation::Stamp, …)`:

    ```json
    {"version": 1, "pdf": "<base64>", "images": ["<base64>", …],
     "marks": [{"page": 1, "x": 40, "y": 30, "width": 60, "height": 20, "image": 0},
               {"page": 1, "x": 40, "y": 60, "width": 180, "height": 40, "text": "Ana Ruiz"}],
     "watermark": {"label": "VOIDED"}}
    ```

    `images`, `marks` and `watermark` are optional. A mark has exactly one of `image` and `text`. Unknown keys inside a mark or `watermark` are refused.

- [ ] **Step 1: Write the failing tests** in `job.rs`'s test module (or `stamp/tests.rs`)

```rust
#[test]
fn runs_stamp_from_a_json_request() {
    let body = json!({"version": 1, "pdf": STANDARD.encode(fixture(0, 1.0)), "images": [STANDARD.encode(png(8, 8, MAGENTA))],
        "marks": [{"page": 1, "x": 40, "y": 30, "width": 60, "height": 60, "image": 0}], "watermark": {"label": "VOIDED"}});
    let out = run(Operation::Stamp, body.to_string().as_bytes(), &LIMITS, None).unwrap();
    assert!(out.starts_with(b"%PDF-"));

    let refused = |body: Value| run(Operation::Stamp, body.to_string().as_bytes(), &LIMITS, None).unwrap_err();
    let pdf = STANDARD.encode(fixture(0, 1.0));
    for bad in [
        json!({"version": 1, "pdf": pdf}),                                                         // nothing to stamp
        json!({"version": 1, "pdf": pdf, "marks": [{"page": 1, "x": 1, "y": 1, "width": 50, "height": 20}]}),             // neither
        json!({"version": 1, "pdf": pdf, "marks": [{"page": 1, "x": 1, "y": 1, "width": 50, "height": 20, "image": 0, "text": "a"}]}), // both
        json!({"version": 1, "pdf": pdf, "marks": [{"page": 1, "x": 1, "y": 1, "width": 50, "height": 20, "text": "a", "color": "red"}]}),
        json!({"version": 1, "pdf": pdf, "watermark": {"label": "VOIDED", "angle": 10}}),
        json!({"version": 1, "pdf": pdf, "marks": "none"}),
    ] {
        assert_eq!(refused(bad).kind, ErrorKind::Request);
    }
    let signed = refused(json!({"version": 1, "pdf": STANDARD.encode(signed_fixture()), "watermark": {"label": "VOIDED"}}));
    assert_eq!((signed.kind, signed.code), (ErrorKind::Document, Some("pdf_already_signed")));
    let form = refused(json!({"version": 1, "pdf": STANDARD.encode(form_fixture()), "watermark": {"label": "VOIDED"}}));
    assert_eq!(form.code, Some("pdf_has_form_fields"));
}

#[test]
fn stamp_has_a_path_and_a_name() {
    assert_eq!(Operation::from_path("/v1/stamp"), Some(Operation::Stamp));
    assert_eq!(Operation::from_code(13), Some(Operation::Stamp));
    assert_eq!(Operation::Stamp.content_type(), "application/pdf");
    assert!(Operation::ALL.contains(&Operation::Stamp));
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `$CARGO test -p pressjet-engine stamp`
Expected: compile error, `Operation::Stamp` not found.

- [ ] **Step 3: Implement**

Add `"images"`, `"marks"` and `"watermark"` to `job.rs::REQUEST_KEYS`. In `run`, after `request_fields`, dispatch `Operation::Stamp` to `pub(crate) fn stamp::run_job(fields: &serde_json::Map<String, Value>, limits: &Limits) -> Result<Vec<u8>, Error>`, which decodes the base64 values with `images::decode_base64`, parses the marks with `serde` structs marked `deny_unknown_fields`, and maps a malformed request to `Error::request(...)`. `render`'s `match` gets an `Operation::Stamp => unreachable!()` arm beside the template ones. Elsewhere, add arms wherever the compiler asks; in the MCP code `Stamp` is not a tool (follow what the surrounding code does for an operation without one).

- [ ] **Step 4: Run to verify they pass**

Run: `$CARGO test --workspace --locked`
Expected: all pass, including the existing suites.

- [ ] **Step 5: Commit**

```bash
git add crates
git commit -m "feat(engine): add the stamp operation with coded refusals"
```

---

### Task 5: `POST /v1/stamp` and coded refusals across the worker boundary

**Files:**
- Modify: `crates/pressjet-server/src/protocol.rs` (`write_result`, a new status constant)
- Modify: `crates/pressjet-server/src/pool.rs:618-630` (the failure mapping)
- Modify: `crates/pressjet-server/src/server.rs:105-130` (`title`)
- Test: `crates/pressjet-server/tests/service.rs`

**Interfaces:**
- Consumes: `Operation::Stamp`, `Error::code` from Task 4.
- Produces:
  - `pub const STATUS_CODED: u8 = 4;` A coded failure's payload is `code`, one `\n`, then the message.
  - `pool.rs`: `const CODED_FAILURES: [&str; 2] = ["pdf_already_signed", "pdf_has_form_fields"];` A coded failure answers 422 with the matching static code and the message as `detail`; an unknown code answers `invalid_document`.
  - Titles: `pdf_already_signed` → "The PDF is already signed"; `pdf_has_form_fields` → "The PDF has form fields".

- [ ] **Step 1: Write the failing test** in `tests/service.rs`, using the existing `server.post` and `code` helpers

```rust
#[test]
fn stamps_marks_and_names_its_refusals() {
    // Start a server as the neighbouring tests do. `unsigned` = a PDF from POST /v1/generate.
    // 1. POST /v1/stamp {version, pdf: unsigned, watermark: {label: "VOIDED"}} → 200, application/pdf, body starts with %PDF-.
    // 2. Rasterize the answer at scale 1 through POST /v1/rasterize → 200 (the stamped PDF is a valid PDF).
    // 3. pdf: a signed PDF (POST /v1/sign, as merge_and_draw_refuse_signed_inputs builds one)
    //    → 422, code "pdf_already_signed", title "The PDF is already signed", detail "Stamping needs an unsigned PDF".
    // 4. pdf: the form PDF html_returns_real_interactive_form_fields builds → 422, code "pdf_has_form_fields".
    // 5. {version: 1, pdf: unsigned} → 400 "invalid_request".
    // 6. A key whose file entry has "operations": ["generate"] → 403 "forbidden" on /v1/stamp;
    //    one with ["generate", "stamp"] → 200.
    // 7. GET /v1/info lists "stamp" in operations.
}
```

Write each numbered assertion in full; steps 3 and 4 reuse the request bodies of the two existing tests named.

- [ ] **Step 2: Run to verify it fails**

Run: `$CARGO test -p pressjet-server --test service stamps_marks`
Expected: FAIL at step 3 with code `invalid_document` instead of `pdf_already_signed`.

- [ ] **Step 3: Implement the status byte, the mapping and the titles**

`write_result` writes `STATUS_CODED` when `error.code` is `Some`. No routing change is needed: `Operation::from_path` already resolves `/v1/stamp`, `keys.rs::operation_name` yields `"stamp"`, and `Operation::ALL` puts it in secret keys' defaults and in `info`.

- [ ] **Step 4: Run to verify it passes**

Run: `$CARGO test -p pressjet-server --test service`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/pressjet-server
git commit -m "feat(server): serve POST /v1/stamp with its own refusal codes"
```

---

### Task 6: Rust SDK

**Files:**
- Modify: `crates/pressjet/src/lib.rs`
- Test: `crates/pressjet/tests/pipeline.rs`

**Interfaces:**
- Consumes: `pressjet_engine::{stamp, StampRequest, StampMark, StampContent, StampError}`.
- Produces: `pub use pressjet_engine::{StampContent, StampError, StampMark, StampRequest};`, `Error::Stamp(StampError)` (with `Display` and `source`), and

```rust
impl Renderer {
    /// Puts image and text marks and an optional watermark on an unsigned PDF.
    pub fn stamp(&self, pdf: &[u8], request: &StampRequest<'_>) -> Result<Vec<u8>, Error>;
}
```

It applies `check_bytes` to the PDF, every image and the watermark, as `merge` does for its inputs.

- [ ] **Step 1: Write the failing test** in `tests/pipeline.rs`

```rust
#[test]
fn stamps_a_rendered_pdf_and_refuses_a_signed_one() {
    // Render a one-page document with Renderer::render_document as the other pipeline tests do.
    // renderer.stamp(&pdf, &StampRequest { watermark: Some("VOIDED"), ..Default::default() }) → Ok, starts with %PDF-.
    // Sign the PDF with the test identity the sign test uses, then stamp → Err(Error::Stamp(StampError::SignedPdf)).
}
```

- [ ] **Step 2: Run to verify it fails**

Run: `$CARGO test -p pressjet --test pipeline stamps_a_rendered_pdf`
Expected: compile error, no method `stamp`.

- [ ] **Step 3: Implement** the re-exports, the variant and the method.

- [ ] **Step 4: Run to verify it passes**

Run: `$CARGO test -p pressjet`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/pressjet
git commit -m "feat(sdk-rust): stamp PDFs in process"
```

---

### Task 7: Contract and documentation

**Files:**
- Modify: `spec/openapi.yaml` (a `/v1/stamp` path after `/v1/sign`; the error `code` enum near line 655; the `info.operations` enum near line 620)
- Modify: `docs/api/operations.md`, `docs/errors.md`, `docs/http-api.md:26`, `docs/sdk-design.md:71`

**Interfaces:**
- Consumes: the request body of Task 4 and the codes of Task 5, exactly.
- Produces: the documented SDK method row the SDK tasks implement:
  `stamp(pdf, { images?, marks?, watermark? })` | `POST /v1/stamp` `{version, pdf, images?, marks?, watermark?}` | PDF bytes.

- [ ] **Step 1: Add `/v1/stamp` to `spec/openapi.yaml`**

Model it on `/v1/sign`: `operationId: stamp`, the request schema of Task 4 with `additionalProperties: false` at every level, `oneOf` for a mark's `image`/`text`, `maxItems` 32 and 256, `maxLength` 64 and 24, responses 200 `application/pdf` and the shared problem responses. Add `pdf_already_signed` and `pdf_has_form_fields` to the code enum and `stamp` to the operations enum.

- [ ] **Step 2: Verify the spec**

Run: `python scripts/check-spec.py`
Expected: exits 0.

- [ ] **Step 3: Write the user documentation**

In `docs/api/operations.md`, retitle to "Merge, rasterize, stamp, and sign PDFs" and add a section "Stamp marks on a PDF" between rasterize and sign that states, in this order: what it does; a `curl` example in the style of the merge one that puts one signature PNG on page 1 and a second that marks a copy `VOIDED`; the coordinate rule ("points from the top-left of the page as `/v1/rasterize` draws it: a mark at `x, y` appears at pixel `x × scale, y × scale`; a page's size in these units is its pixel size divided by `scale`"); the limits from Global Constraints; what is refused and why (signed, form fields with a pointer to flattening, encrypted, damaged); that the result is not signed and `/v1/sign` certifies it; that the default 20 MiB request limit fits a PDF of about 14 MiB and `PRESSJET_MAX_REQUEST_BYTES` raises it.

In `docs/errors.md`, add two rows after `signing_not_configured`, in the table's format: `pdf_already_signed` | 422 | "The PDF carries a signature, a timestamp or a permissions dictionary; drawing on it would invalidate it." | "Stamp before signing."; `pdf_has_form_fields` | 422 | "The PDF has interactive form fields." | "Flatten the form, then stamp."

Add the rows to the tables in `docs/http-api.md` ("`POST /v1/stamp` | Put images, text or a watermark on a PDF") and `docs/sdk-design.md` (the Produces row above).

- [ ] **Step 4: Commit**

```bash
git add spec/openapi.yaml docs
git commit -m "docs: describe POST /v1/stamp and its refusal codes"
```

---

### Task 8: TypeScript SDK

**Files:**
- Modify: `sdks/typescript/src/client.ts` (after `merge`, line 287), `sdks/typescript/src/types.ts`, `sdks/typescript/src/errors.ts:33`, `sdks/typescript/src/index.ts`, `sdks/typescript/README.md`
- Test: `sdks/typescript/test/client.test.ts`

**Interfaces:**
- Produces:

```ts
export interface StampMark { page: number; x: number; y: number; width: number; height: number; image?: number; text?: string }
export interface StampRequest { images?: readonly BinaryInput[]; marks?: readonly StampMark[]; watermark?: { label: string } }
stamp(pdf: BinaryInput, request: StampRequest, options?: RequestOptions): Promise<Uint8Array>
// errors.ts: PdfAlreadySigned: "pdf_already_signed", PdfHasFormFields: "pdf_has_form_fields"
```

- [ ] **Step 1: Write the failing test** beside the `merge` test (`client.test.ts:329`), with the fake server it uses

```ts
it("stamps a PDF", async () => {
  await pressjet.stamp(new Uint8Array([1, 2, 3]), {
    images: [new Uint8Array([9])],
    marks: [{ page: 1, x: 40, y: 30, width: 60, height: 20, image: 0 }],
    watermark: { label: "VOIDED" },
  });
  expect(lastRequest()).toMatchObject({ path: "/v1/stamp", body: {
    version: 1, pdf: "AQID", images: ["CQ=="],
    marks: [{ page: 1, x: 40, y: 30, width: 60, height: 20, image: 0 }], watermark: { label: "VOIDED" } } });
});
it("omits what a stamp does not use", async () => {
  await pressjet.stamp("AQID", { watermark: { label: "VOIDED" } });
  expect(Object.keys(lastRequest().body).sort()).toEqual(["pdf", "version", "watermark"]);
});
```

Use the fake server's own accessor in place of `lastRequest()`.

- [ ] **Step 2: Run to verify it fails**

Run: `cd sdks/typescript && pnpm install --frozen-lockfile && pnpm test -- client.test.ts`
Expected: FAIL, `stamp` is not a function.

- [ ] **Step 3: Implement** `stamp` with `#bytes("/v1/stamp", …)` and `toBase64Input`, the two types, the two codes, the exports, and a short README section.

- [ ] **Step 4: Run to verify it passes**

Run: `cd sdks/typescript && pnpm lint && pnpm build && pnpm test`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add sdks/typescript
git commit -m "feat(sdk-typescript): add stamp"
```

---

### Task 9: Go SDK

**Files:**
- Modify: `sdks/go/client.go` (after `Merge`, line 656), `sdks/go/errors.go:29`, `sdks/go/README.md`
- Test: `sdks/go/client_test.go`

**Interfaces:**
- Produces:

```go
// StampMark is a box in points from the top-left of the page as Rasterize draws it. Set Text, or Image as an index into StampRequest.Images.
type StampMark struct {
	Page                int
	X, Y, Width, Height float64
	Image               *int
	Text                string
}
type StampRequest struct {
	Images    [][]byte
	Marks     []StampMark
	Watermark string // the label; empty for none
}
func (c *Client) Stamp(ctx context.Context, pdf []byte, request StampRequest) ([]byte, error)
// errors.go: CodePDFAlreadySigned ErrorCode = "pdf_already_signed"; CodePDFHasFormFields ErrorCode = "pdf_has_form_fields"
```

The JSON a mark sends has `image` only when `Image != nil` and `text` only when `Text != ""`; `images`, `marks` and `watermark` are omitted when empty.

- [ ] **Step 1: Write the failing test** `TestStampSendsMarksImagesAndWatermark` in `client_test.go`, with the test server the `Merge` test uses, asserting the decoded body equals `{"version":1,"pdf":"AQID","images":["CQ=="],"marks":[{"page":1,"x":40,"y":30,"width":60,"height":20,"image":0}],"watermark":{"label":"VOIDED"}}`, and a second case with only `Watermark` set asserting the keys are exactly `version`, `pdf`, `watermark`.

- [ ] **Step 2: Run to verify it fails**

Run: `cd sdks/go && go test ./... -run TestStamp`
Expected: FAIL, `c.Stamp undefined`.

- [ ] **Step 3: Implement** with `c.send` and `encodeSource`/`encodeAll`.

- [ ] **Step 4: Run to verify it passes**

Run: `cd sdks/go && test -z "$(gofmt -l .)" && go vet ./... && go test -race ./...`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add sdks/go
git commit -m "feat(sdk-go): add Stamp"
```

---

### Task 10: PHP SDK

**Files:**
- Modify: `sdks/php/src/Client.php` (after `merge`, line 353), `sdks/php/src/ErrorCode.php:27`, `sdks/php/README.md`
- Test: `sdks/php/tests/Unit/ClientTest.php`

**Interfaces:**
- Produces:

```php
/**
 * @param string|Base64 $pdf
 * @param list<array{page:int,x:float|int,y:float|int,width:float|int,height:float|int,image?:int,text?:string}> $marks
 * @param list<string|Base64> $images
 * @throws PressjetException
 */
public function stamp(string|Base64 $pdf, array $marks = [], array $images = [], ?string $watermark = null, ?RequestOptions $options = null): string
// ErrorCode: case PdfAlreadySigned = 'pdf_already_signed'; case PdfHasFormFields = 'pdf_has_form_fields';
```

- [ ] **Step 1: Write the failing test** `testStampSendsMarksImagesAndWatermark` in `ClientTest.php`, in the style of the merge test, asserting the same two request bodies as Task 9.

- [ ] **Step 2: Run to verify it fails**

Run: `cd sdks/php && composer update --no-interaction --prefer-dist && vendor/bin/phpunit --filter testStamp`
Expected: FAIL, undefined method `stamp`.

- [ ] **Step 3: Implement** with `$this->post('/v1/stamp', …)`, omitting empty `marks`, `images` and a null watermark.

- [ ] **Step 4: Run to verify it passes**

Run: `cd sdks/php && vendor/bin/phpstan analyse --no-progress && vendor/bin/phpunit`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add sdks/php
git commit -m "feat(sdk-php): add stamp"
```

---

### Task 11: Python SDK

**Files:**
- Modify: `sdks/python/src/pressjet/_client.py` (`_Operations.merge` at line 424, `Client.merge` at 627, `AsyncClient.merge` at 856), `sdks/python/src/pressjet/_types.py`, `sdks/python/src/pressjet/_errors.py:25`, `sdks/python/src/pressjet/__init__.py`, `sdks/python/README.md`
- Test: `sdks/python/tests/test_client.py`

**Interfaces:**
- Produces:

```python
class StampMark(TypedDict, total=False):   # page, x, y, width, height required; image or text
    page: Required[int]; x: Required[float]; y: Required[float]; width: Required[float]; height: Required[float]
    image: int; text: str

def stamp(self, pdf: Binary, *, marks: Sequence[StampMark] = (), images: Sequence[Binary] = (),
          watermark: str | None = None, timeout: float | None = None,
          headers: Mapping[str, str] | None = None) -> bytes
# the same signature, async, on AsyncClient; both built on _Operations.stamp(pdf, marks, images, watermark) -> _Call[bytes]
# _errors.py: PDF_ALREADY_SIGNED = "pdf_already_signed"; PDF_HAS_FORM_FIELDS = "pdf_has_form_fields"
```

- [ ] **Step 1: Write the failing test** `test_stamp_sends_marks_images_and_watermark` beside the merge test (`test_client.py:200`), asserting the same two request bodies as Task 9, and the async twin where the file tests `AsyncClient`.

- [ ] **Step 2: Run to verify it fails**

Run: `cd sdks/python && python -m pytest tests/test_client.py -k stamp`
Expected: FAIL, `Client` has no attribute `stamp`.

- [ ] **Step 3: Implement** `_Operations.stamp`, the two client methods, the type, the codes and the exports.

- [ ] **Step 4: Run to verify it passes**

Run: `cd sdks/python && python -m pytest && python -m mypy src && python -m ruff check .`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add sdks/python
git commit -m "feat(sdk-python): add stamp"
```

---

### Task 12: Whole-phase verification

**Files:** none new.

- [ ] **Step 1: Run every gate**

```bash
$CARGO fmt --all --check
$CARGO clippy --workspace --all-targets --locked -- -D warnings
$CARGO test --workspace --locked
python scripts/check-spec.py
```

Expected: all exit 0.

- [ ] **Step 2: Try the tester's three cases by hand against a local server**

Build `pressjet`, start `pressjet serve` with one API key, and with `curl`:
1. Stamp a signature PNG on a PDF not rendered by PressJet (any PDF from another tool). Open the result: the image is in its box.
2. Stamp the same PDF with `{"watermark": {"label": "VOIDED"}}`. Open the result: every page carries the label.
3. Rasterize page 1 at `scale` 2, pick a pixel `(px, py)`, stamp a 40×40 mark at `(px/2, py/2)`, rasterize again: the mark's top-left corner is at `(px, py)`.

Record what was run and seen in the PR description. A failure here is a bug in Tasks 1 to 5, not a documentation note.

- [ ] **Step 3: Update the design's status line** in `plans/signing-library/00-design.md` to say phase 1 is implemented, and commit.
