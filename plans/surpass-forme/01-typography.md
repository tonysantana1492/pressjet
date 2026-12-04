# Typography Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Optimal line breaking, automatic hyphenation, OpenType features and text overflow, in native documents and in the HTML path.

**Architecture:** The greedy breaker moves out of `layout/text.rs` into `layout/linebreak/`, where an optimal (Knuth-Plass) breaker joins it behind one function. Automatic hyphenation only adds `Break { hyphen: true }` entries, so the existing soft-hyphen painting and extraction apply unchanged. Everything is opt-in through new style properties.

**Tech Stack:** Rust 1.100, harfrust 0.12, unicode-linebreak, new dependency `hypher` (MIT OR Apache-2.0).

**Spec:** `plans/surpass-forme/00-design.md` (gaps G1–G4).

## Global Constraints

- A document without `textWrap`, `hyphens`, `fontFeatureSettings`, `fontVariantNumeric`, `maxLines` or `textOverflow` renders the same bytes as on `bdad1e4`.
- No clock, randomness or hash-order dependence. Limits are named constants.
- `$CARGO`, `$BIN` and the gates are defined in `00-design.md` §6–§7.
- `layout` is a private module (`lib.rs:36`), so `Span`, `Shaped` and `Line` may gain fields.

## Review Focus

- A paragraph with one word wider than the line and `textWrap: "pretty"`: the word is split as today, no panic, no empty line.
- `hyphens: "auto"` on text with no `lang`: no automatic break, and `check` reports `hyphens_without_language`.
- A 60,000-character paragraph with `textWrap: "pretty"`: finishes within the greedy time ×3 by falling back to greedy.
- Arabic text with `hyphens: "auto"` and `lang: "ar"`: no hyphen is inserted (no patterns), joining is intact.
- `maxLines: 1` with `textOverflow: "ellipsis"` on text that fits: no ellipsis is added.

---

### Task 1: Move the greedy breaker to `layout/linebreak/`

**Files:**
- Create: `crates/pressjet-engine/src/layout/linebreak/mod.rs`, `crates/pressjet-engine/src/layout/linebreak/greedy.rs`
- Modify: `crates/pressjet-engine/src/layout/text.rs:265-441` (body of `lines_with_float`, `choose_break`), `crates/pressjet-engine/src/layout/mod.rs:17`

**Interfaces:**
- Produces: `linebreak::Opportunity { glyph: usize, mandatory: bool, hyphen: bool }` (the former private `Break`), `linebreak::Chosen { end: usize, inked: f32, broken_word: bool, hyphen: bool }`, `linebreak::greedy::next(glyphs: &[Glyph], breaks: &[Opportunity], start: usize, limit: f32, next_break: &mut usize) -> Chosen`.

- [ ] **Step 1: Record the reference bytes.** Run `$GATE_A` and keep its summary line; Expected: Gate A green on the untouched tree.
- [ ] **Step 2: Move the code.** `choose_break` becomes `greedy::next` with the signature above; `Shaped::choose_break` calls it. No logic change.
- [ ] **Step 3: Verify.** Run `$CARGO test -p pressjet-engine layout::` and `$GATE_A`. Expected: all pass, every fixture byte-identical.
- [ ] **Step 4: Commit.** `git commit -am "refactor(engine): move the greedy line breaker to layout/linebreak"`

### Task 2: Optimal line breaking (`textWrap: "pretty"`)

**Files:**
- Create: `crates/pressjet-engine/src/layout/linebreak/optimal.rs`
- Modify: `crates/pressjet-engine/src/layout/text.rs` (`Shaped::lines_with_float`), `crates/pressjet-engine/src/layout/style.rs` (`Style`, `inherit`), `crates/pressjet-engine/src/layout/tree.rs` (`STYLE_KEYS`, style parsing), `spec/document.schema.json` (`$defs.style`)

**Interfaces:**
- Consumes: `linebreak::{Opportunity, Chosen}` from Task 1.
- Produces: `style::TextWrap { Wrap, Pretty, Balance }` (inherited, default `Wrap`); `Style::text_wrap: Option<TextWrap>`; `Shaped::lines_wrapped(&self, width: f32, align: TextAlign, wrap: TextWrap, float: Option<FloatExclusion>) -> Vec<Line>`; `optimal::breaks(glyphs: &[Glyph], breaks: &[Opportunity], start: usize, limit: f32, justified: bool) -> Option<Vec<Chosen>>`; constant `optimal::MAXIMUM_OPPORTUNITIES: usize = 2_000`.

- [ ] **Step 1: Write the failing tests** in `linebreak/optimal.rs`:

```rust
#[test]
fn pretty_avoids_the_loose_line_first_fit_leaves() {
    // First fit puts "a" alone at the end of line one and leaves line two short.
    let paragraph = shaped("aaaa bb cccccc a bbbbbbbb cc dddd");
    let greedy = paragraph.lines(60.0, TextAlign::Justify);
    let pretty = paragraph.lines_wrapped(60.0, TextAlign::Justify, TextWrap::Pretty, None);
    let worst = |lines: &[Line]| {
        lines[..lines.len() - 1].iter().map(|line| line.space_stretch).fold(0.0, f32::max)
    };
    assert!(worst(&pretty) < worst(&greedy));
    assert!(pretty.iter().all(|line| line.width <= 60.01));
}

#[test]
fn pretty_matches_first_fit_when_first_fit_is_already_optimal() {
    let paragraph = shaped("one two three");
    assert_eq!(widths(&paragraph, TextWrap::Pretty, 500.0), widths(&paragraph, TextWrap::Wrap, 500.0));
}

#[test]
fn a_word_wider_than_the_line_is_still_split() {
    let lines = shaped("Pneumonoultramicroscopic").lines_wrapped(30.0, TextAlign::Left, TextWrap::Pretty, None);
    assert!(lines.len() > 1 && lines[0].broken_word);
}

#[test]
fn a_huge_paragraph_falls_back_to_first_fit() {
    let text = "word ".repeat(12_000);
    let paragraph = shaped(&text);
    assert_eq!(widths(&paragraph, TextWrap::Pretty, 200.0), widths(&paragraph, TextWrap::Wrap, 200.0));
}
```

`widths` is a test helper returning `Vec<f32>` of line widths.

- [ ] **Step 2: Run** `$CARGO test -p pressjet-engine linebreak::optimal`. Expected: FAIL, `lines_wrapped` not found.
- [ ] **Step 3: Implement `optimal::breaks`** as a total-fit dynamic program over the opportunities:

```text
space stretch = 1/2 space advance, shrink = 1/3 space advance (TeX defaults)
justified line: r = (limit - natural) / (stretch if r >= 0 else shrink)
                infeasible when r < -1 or r > 4; badness = 100 * |r|^3
ragged line:    slack = limit - inked; infeasible when slack < 0
                badness = 100 * (slack / limit)^2
penalty: 50 for a hyphenated break, +3000 when the previous line also ends hyphenated
demerits = (1 + badness + penalty)^2; the last line has badness 0 when it fits
mandatory breaks end a segment; segments are solved independently
return None when a segment has no feasible path or more than MAXIMUM_OPPORTUNITIES
```

`lines_wrapped` uses the result for `Pretty` when there is no float exclusion, and falls back to `greedy::next` on `None`. Each chosen line still goes through `reshape_at_breaks`; when a reshaped line no longer fits, retreat as today and rerun `optimal::breaks` from the next glyph.
- [ ] **Step 4: Implement `Balance`.** Count the lines `N` first fit produces at `limit`; when `N <= 10`, binary-search (12 iterations) the narrowest limit that still gives `N` lines and break greedily at it; otherwise use `Wrap`. Test: `balance_evens_a_two_line_heading` asserts `(lines[0].width - lines[1].width).abs() < 0.25 * 200.0` for `shaped("Statement of account for the fourth quarter")` at 200 pt.
- [ ] **Step 5: Wire the property.** Schema: `"textWrap": { "enum": ["wrap", "pretty", "balance"] }`. `tree.rs` parses it; `Style::inherit` copies it. Test in `layout/mod.rs`: a document with `textWrap: "pretty"` renders, and the same document without it is byte-identical to the fixture.
- [ ] **Step 6: Run** `$CARGO test -p pressjet-engine` and `python3 scripts/check-spec.py`. Expected: PASS.
- [ ] **Step 7: Commit.** `feat(engine): optimal and balanced line breaking with textWrap`

### Task 3: Automatic hyphenation (`hyphens: "auto"`)

**Files:**
- Create: `crates/pressjet-engine/src/layout/hyphenate.rs`
- Modify: `crates/pressjet-engine/Cargo.toml` (dependency `hypher = "0.1"`, feature `hyphenation = ["dep:hypher"]`, in `default`), `crates/pressjet-engine/src/layout/text.rs` (`Span`, `Shaped::new`), `layout/style.rs`, `layout/tree.rs`, `layout/check.rs`, `spec/document.schema.json`, `THIRD-PARTY-LICENSES.txt` (regenerate with `scripts/third-party-licenses.sh`)

**Interfaces:**
- Produces: `style::Hyphens { Manual, Auto }` (inherited, default `Manual`); `Span::hyphens: Hyphens`; `hyphenate::points(word: &str, lang: &str, exceptions: &Exceptions) -> Vec<usize>` (byte offsets inside `word`); `hyphenate::Exceptions::parse(list: &[String]) -> Result<Exceptions, String>`; constants `MINIMUM_WORD: usize = 5`, `MINIMUM_BEFORE: usize = 2`, `MINIMUM_AFTER: usize = 3`; document property `hyphenationExceptions` (array, at most 256 strings of at most 64 characters, breaks marked with `-`).

- [ ] **Step 1: Write the failing tests** in `hyphenate.rs`:

```rust
#[test]
fn english_and_spanish_words_break_at_syllables() {
    let none = Exceptions::default();
    assert_eq!(points("hyphenation", "en", &none), vec![2, 6]); // hy-phen-ation
    // a-rren-da-mien-to: 1 is under MINIMUM_BEFORE and 11 leaves two letters, under MINIMUM_AFTER.
    assert_eq!(points("arrendamiento", "es-MX", &none), vec![5, 7]);
}

#[test]
fn short_words_unknown_languages_and_non_letters_do_not_break() {
    let none = Exceptions::default();
    assert!(points("into", "en", &none).is_empty());
    assert!(points("hyphenation", "ar", &none).is_empty());
    assert!(points("INV-2026-0042", "en", &none).is_empty());
}

#[test]
fn an_exception_replaces_the_patterns() {
    let exceptions = Exceptions::parse(&["Press-jet".to_owned()]).unwrap();
    assert_eq!(points("Pressjet", "en", &exceptions), vec![5]);
}
```

If `hypher` returns different syllables for the two words, replace the expected vectors with its output after checking them by hand against a dictionary; the minimums (2 before, 3 after) must hold.

- [ ] **Step 2: Run** `$CARGO test -p pressjet-engine hyphenate`. Expected: FAIL, module missing.
- [ ] **Step 3: Implement `hyphenate::points`.** Map the primary subtag of `lang` to `hypher::Lang`; unknown subtag returns no points. Words containing a character that is not alphabetic return no points.
- [ ] **Step 4: Add the breaks in `Shaped::new`.** For each span with `Hyphens::Auto` and a `lang`, for each word between Unicode break opportunities, push `Opportunity { glyph, mandatory: false, hyphen: true }` at the glyph whose `start` equals the byte offset, skipping offsets where `unsafe_boundary` holds. Test in `text.rs`: `shaped_auto("extraordinary circumstances", "en").lines(55.0, TextAlign::Left)` has a first line with `hyphen == true`, and the same text with `Hyphens::Manual` has none.
- [ ] **Step 5: Diagnostics.** `check.rs`: code `hyphens_without_language` when `hyphens: "auto"` resolves on text with no `lang`; code `loose_line` when a justified, non-last line has `space_stretch` above 0.6 of its space advance, with the fix text `Set textWrap: "pretty" or hyphens: "auto".` Add both to `spec/check.schema.json` and `spec/fixtures/defects.*`.
- [ ] **Step 6: Run** `$CARGO test -p pressjet-engine`, `$CARGO deny check`, `python3 scripts/check-spec.py`. Expected: PASS.
- [ ] **Step 7: Commit.** `feat(engine): automatic hyphenation with hyphens and per-document exceptions`

### Task 4: OpenType features

**Files:**
- Modify: `crates/pressjet-engine/src/fonts.rs:262,822` (shape plan and `shape`), `layout/text.rs` (`Span`), `layout/style.rs`, `layout/tree.rs`, `spec/document.schema.json`

**Interfaces:**
- Produces: `fonts::Feature { tag: [u8; 4], value: u16 }`; `Span::features: Rc<[Feature]>`; `Fonts::shape_with(&self, face_id: FaceId, text: &str, features: &[Feature]) -> ShapedRun` (`shape` delegates with `&[]`); style properties `fontFeatureSettings` (object, at most 16 keys matching `^[a-z0-9]{4}$`, integer values 0–99) and `fontVariantNumeric` (`"normal" | "tabular-nums" | "oldstyle-nums" | "slashed-zero"`, lowered to `tnum`, `onum`, `zero`).

- [ ] **Step 1: Write the failing test** in `fonts.rs`:

```rust
#[test]
fn tabular_figures_share_one_advance() {
    let tnum = [Feature { tag: *b"tnum", value: 1 }];
    let advance = |text| fonts().shape_with(ARCHIVO_REGULAR, text, &tnum).glyphs[0].advance;
    assert_eq!(advance("1"), advance("8"));
    let proportional = |text| fonts().shape(ARCHIVO_REGULAR, text).glyphs[0].advance;
    assert_ne!(proportional("1"), proportional("8"));
}
```

If the bundled Archivo has no `tnum`, use the bundled face that does and name it in the test.

- [ ] **Step 2: Run** `$CARGO test -p pressjet-engine tabular_figures`. Expected: FAIL.
- [ ] **Step 3: Implement.** The features join the shape-plan cache key; an empty list takes today's path untouched.
- [ ] **Step 4: Wire the properties** in `tree.rs` and the schema; both inherit. Test in `layout/mod.rs`: a column of amounts with `fontVariantNumeric: "tabular-nums"` and `textAlign: "right"` has every digit column at the same x (assert through the inspection report's glyph positions).
- [ ] **Step 5: Run** `$CARGO test -p pressjet-engine` and Gate A. Expected: PASS, fixtures byte-identical.
- [ ] **Step 6: Commit.** `feat(engine): OpenType features with fontFeatureSettings and fontVariantNumeric`

### Task 5: `maxLines` and `textOverflow`

**Files:**
- Modify: `crates/pressjet-engine/src/layout/text.rs`, `layout/engine.rs` (text measurement), `layout/style.rs`, `layout/tree.rs`, `layout/check.rs:223` (stop reporting these as unknown), `spec/document.schema.json`

**Interfaces:**
- Produces: `Style::max_lines: Option<u16>` (1–1000, not inherited), `style::TextOverflow { Clip, Ellipsis }` (default `Clip`); `Shaped::clamp(lines: Vec<Line>, max: u16, overflow: TextOverflow, limit: f32) -> Vec<Line>`.

- [ ] **Step 1: Write the failing tests** in `text.rs`:

```rust
#[test]
fn the_last_kept_line_ends_with_an_ellipsis_that_fits() {
    let paragraph = shaped("A long description that needs three lines at this width");
    let all = paragraph.lines(80.0, TextAlign::Left);
    let kept = paragraph.clamp(all.clone(), 2, TextOverflow::Ellipsis, 80.0);
    assert_eq!(kept.len(), 2);
    assert!(kept[1].width <= 80.01);
    assert!(kept[1].ellipsis);
    assert_eq!(kept[0].glyphs, all[0].glyphs);
}

#[test]
fn text_that_fits_gets_no_ellipsis() {
    let paragraph = shaped("Short");
    let kept = paragraph.clamp(paragraph.lines(80.0, TextAlign::Left), 1, TextOverflow::Ellipsis, 80.0);
    assert!(!kept[0].ellipsis);
}
```

- [ ] **Step 2: Run.** Expected: FAIL, `clamp` and `Line::ellipsis` missing.
- [ ] **Step 3: Implement.** The ellipsis is U+2026 shaped in the last run's face (three periods when the face lacks it); the line drops whole clusters from its end until text plus ellipsis fits. Tagged output keeps the full source text as `ActualText` so extraction and PDF/UA are not truncated.
- [ ] **Step 4: Run** `$CARGO test -p pressjet-engine`. Expected: PASS.
- [ ] **Step 5: Commit.** `feat(engine): maxLines and textOverflow`

### Task 6: HTML path

**Files:**
- Modify: `crates/pressjet-html/src/build.rs:466` (`text_style`), `crates/pressjet-html/src/css.rs` (accepted properties), `docs/html.md`

**Interfaces:**
- Consumes: the native properties of Tasks 2–5.
- Produces: CSS → native mapping: `text-wrap` (`wrap|pretty|balance`) → `textWrap`; `hyphens: auto|manual` → `hyphens` (`none` → `manual` with soft hyphens removed); `font-feature-settings` → `fontFeatureSettings`; `font-variant-numeric` → `fontVariantNumeric`; `text-overflow: ellipsis` with `white-space: nowrap` and `overflow: hidden` → `maxLines: 1, textOverflow: "ellipsis"`; `-webkit-line-clamp: N` / `line-clamp: N` → `maxLines: N, textOverflow: "ellipsis"`.

- [ ] **Step 1: Write the failing test** in `crates/pressjet-html/src/lib.rs` tests: compile `<p lang="en" style="hyphens:auto;text-wrap:pretty;font-variant-numeric:tabular-nums">…</p>` and assert the native text node's style holds `"hyphens": "auto"`, `"textWrap": "pretty"`, `"fontVariantNumeric": "tabular-nums"`, and that `ignored_css` does not list any of the three.
- [ ] **Step 2: Run** `$CARGO test -p pressjet-html`. Expected: FAIL.
- [ ] **Step 3: Implement the mapping.** Values outside the table keep going to `ignored_css`.
- [ ] **Step 4: Run** `$CARGO test -p pressjet-html` and `python3 bench/leases/check.py $BIN`. Expected: PASS, five leases still page-for-page.
- [ ] **Step 5: Commit.** `feat(html): text-wrap, hyphens, font features and line clamp`

### Task 7: SDKs, documentation and changelog

**Files:**
- Modify: `sdks/typescript/src/types.ts`, `sdks/go/style.go`, `sdks/php/src/Style.php`, `sdks/python/src/pressjet/_types.py`, `sdks/wasm/index.d.ts`, `docs/document-format.md:248` (replace the First Fit note), `crates/pressjet-server/src/guide.md` (then `scripts/sync-skill.sh`), `docs/comparison.md`, `CHANGELOG.md`

- [ ] **Step 1: Add the six properties** to each SDK's style type with the exact names and value sets of Tasks 2–5, and one conformance case per SDK that rebuilds a new fixture `spec/fixtures/typography.document.json` (a justified English and Spanish paragraph with `textWrap: "pretty"`, `hyphens: "auto"`, a tabular amount column and a clamped description).
- [ ] **Step 2: Run** each SDK's suite as its README states, plus `python3 scripts/check-spec.py` and `python3 scripts/check-docs.py`. Expected: PASS.
- [ ] **Step 3: Run the plan gates** (`00-design.md` §7: Gate A, perf check). Expected: green, no tracked case more than 3 % slower.
- [ ] **Step 4: Commit.** `feat(sdks): typography properties in every SDK`
