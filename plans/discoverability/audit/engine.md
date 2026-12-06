# PressJet library audit: implemented capabilities vs public documentation

Scope: `crates/pressjet-engine`, `pressjet-html`, `pressjet-pades`, `pressjet-wasm`, `pressjet` (facade) and
`spec/{document,template,flow,inspection,check}.schema.json` on `main`. Nothing was built or run; every
feature below was seen in source or schema. Paths are relative to the repo root.

Doc status:

- **DOCUMENTED**: a clear, findable statement exists.
- **THIN**: only in a reference page or table, in passing, in CHANGELOG, or hedged so a reader would assume it is absent. A feature that is only in `docs/document-format.md` / `docs/html.md` and absent from README, `llms.txt`, `docs/capabilities.*` and `web/**` is marked THIN (site) when that matters for outside readers.
- **MISSING**: implemented, not found in `docs/`, README, `llms.txt` or `web/**/*.html`.

How coverage was checked: case-insensitive grep over `docs/**/*.md` (excluding `documentation-audit.md`, `product-delivery/`, `legal/`, `agents/plan.md`), `docs/capabilities.json`, `README.md`, `llms.txt`, `CHANGELOG.md`, `web/**/*.html`, plus a full read of `document-format.md`, `html.md`, `typography.md`, `standards.md`, `pdf-operations.md`, `pdf-signatures.md`, `signing-library.md`, `verification.md`, `layout-report.md`, `rendering.md`, `capabilities.md`, `guides/{rust,pagination,resources,pdf-profiles}.md`, `api/operations.md`, and the text of `web/index.html`, `web/features`, `web/html-to-pdf`, `web/digital-signatures`, `web/signing`, `web/use-cases`, `web/get-started`.

General finding before the tables: the reference pages (`document-format.md`, `html.md`, `pdf-signatures.md`, `signing-library.md`, `verification.md`, `guides/redaction.md`) are detailed. The surfaces an outside AI reads first are not: `README.md` names about ten capabilities, `llms.txt` is a link list with no feature statements, `docs/capabilities.md` has 31 coarse rows, and `web/features/index.html` describes 14 cards and states the standards support as "PDF/A-2b, PDF/UA-1 or both".

---

## 1. Native document: node types

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| `document` node (title, author, lang, created) | `layout/tree.rs:428`, schema `$defs/document` | DOCUMENTED | docs/document-format.md (Nodes) | |
| `page` node as flowing page template | `tree.rs:439` | DOCUMENTED | document-format.md | |
| `view` (flex/block container) | `tree.rs:457` | DOCUMENTED | document-format.md | |
| `text` with nested spans | `tree.rs:477`, `tree.rs:1998` | DOCUMENTED | document-format.md | |
| `image` node (PNG, JPEG, base64 or data URL) | `images.rs:136` | DOCUMENTED | document-format.md | |
| `svg` node (vector, native profile) | `layout/vector.rs:81` | DOCUMENTED | document-format.md | Very detailed |
| `barcode` node | `barcode/mod.rs:13` | DOCUMENTED | docs/verification.md, web/features | |
| `table` node (columns/rows shorthand) | `layout/table.rs:12`, schema `$defs/table` | THIN (site) | document-format.md only | Website talks only about HTML `<thead>`; native table node not on site/README |
| `chart` node | `layout/chart/mod.rs:58` | DOCUMENTED | docs/guides/charts.md, html.md | Not on web/features |
| `field` node (AcroForm widget) | `tree.rs:440`, schema `$defs/field` | THIN | document-format.md "Fillable fields" | Absent from the Nodes table and from the `page`/`view` children lists in the same page; schema `block` lists it |
| Inline `image` child of `text` | `tree.rs:1994` | DOCUMENTED (as limitation) | document-format.md | Validated and counted, not drawn in native text; unsure whether HTML inline images go through another path (html.md says they render "in a line of text") |

## 2. Native document: node properties

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| `fixed` (repeat on every page) | `tree.rs:458` | DOCUMENTED | document-format.md, web/features | |
| `hideOnFirstPage` | `tree.rs:459` | DOCUMENTED | document-format.md | |
| `wrap: false` | `tree.rs:460` | DOCUMENTED | document-format.md | |
| `break` | `tree.rs:461` | DOCUMENTED | document-format.md | |
| `keepTogether` | `tree.rs:463` | DOCUMENTED | document-format.md | |
| `keepWithNext` (chains) | `tree.rs:465`, `paginate.rs` | DOCUMENTED | document-format.md | |
| `pageNumberText` `{pageNumber}` `{totalPages}` | `tree.rs:483` | DOCUMENTED | document-format.md, web/features | |
| `href` on text (URL or `#id`) | `tree.rs:496` | THIN (site) | document-format.md | Not in the Nodes table row for `text`; site never says PDFs have links |
| `href` on image and svg | `tree.rs:510,525` | THIN (site) | document-format.md | |
| `id` → named destination + layout-report anchor | `paint.rs:1647` | THIN (site) | document-format.md, layout-report.md | |
| `floatExclusion` (text wraps a sized float) | `tree.rs:484`, `tree.rs:1684` | THIN | document-format.md (one sentence), web/index "Text that flows around" | Not in Nodes table |
| `inlineBaseline` on image | `tree.rs:523` | THIN | document-format.md (Images) | |
| `tableColumns` (shared tracks; native grid for row groups) | `tree.rs:464`, `layout/table_grid.rs`, `engine.rs:513` | THIN | document-format.md (Structure section) | Not in Nodes table; limits 256 columns / 1024 rows (`table_grid.rs:6`) undocumented |
| `columnSpan`, `rowSpan` on cells | `tree.rs:468-469` | THIN | document-format.md | Native row-spanning cells exist; site says nothing |
| `headerScope`, `tableHeaderId`, `headers` | `tree.rs:467,470,471` | THIN | document-format.md | |
| `role` (17 roles) + `level` | `tree.rs:574-590` | DOCUMENTED | document-format.md | |
| `lang` on view/text/span | `tree.rs:466`, `tree.rs:2000` | DOCUMENTED | document-format.md | |
| `alt` | `tree.rs:473` | DOCUMENTED | document-format.md | |
| Table: `repeatHeader`, `headerStyle`, `rowStyle`, column `width`/`align`/`style` | `table.rs:12-24` | DOCUMENTED | document-format.md | Max 50 columns (`table.rs:10`) undocumented |
| Table cell may be a node | schema `table.rows` | DOCUMENTED | document-format.md | |
| Page sizes LETTER, A4, LEGAL, A5 + `landscape`/`portrait` | `tree.rs:137-159` | DOCUMENTED | document-format.md | `portrait` keyword not mentioned |
| Custom page size `"210mm 297mm"`, 36 to 14,400 pt per side | `tree.rs:133` | THIN | document-format.md | Bounds undocumented |

## 3. Native styles

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Flexbox: direction, wrap, justify, align, alignSelf, flex, gap | `layout/style.rs:575-615` | DOCUMENTED | document-format.md, web/features | |
| `display: block` with margin collapsing | `style.rs:583` | DOCUMENTED | document-format.md | |
| Box model: width/height/min/max, padding*, margin*, boxSizing | `style.rs:616-660` | DOCUMENTED | document-format.md | |
| `paddingVertical/Horizontal`, `marginVertical/Horizontal` | `style.rs:627-655` | DOCUMENTED | document-format.md | |
| `position: absolute` with top/right/bottom/left | `style.rs:762` | DOCUMENTED | document-format.md | |
| `transform` rotate/scale/translate/skew, `transformOrigin`; angles deg/rad/turn | `style.rs:821-826,1065-1067` | DOCUMENTED | document-format.md | `rad`/`turn` units not mentioned |
| `opacity` | `style.rs:841` | DOCUMENTED | document-format.md | |
| Borders per side: width/color/style, shorthand, dashed/dotted/none/hidden | `style.rs:888,1139` | DOCUMENTED | document-format.md | |
| `borderRadius` + four corners | `style.rs:766-783` | DOCUMENTED | document-format.md | |
| `backgroundColor` | `style.rs:749` | DOCUMENTED | document-format.md | |
| `backgroundImage`: linear-gradient, radial-gradient, 2 to 16 stops | `layout/gradient.rs:16` | THIN (site) | document-format.md, html.md | web/index only mentions SVG "paints" |
| `boxShadow`: up to 4, blur ≤ 64, spread | `layout/shadow.rs:16-20` | THIN (site) | document-format.md, html.md | |
| Colors: names, hex 3/6/8, rgb/rgba/hsl | schema `$defs/color` | DOCUMENTED | document-format.md | |
| Units pt, in, mm, cm, px, rem, vw, vh, % | `style.rs:455-461` | DOCUMENTED | document-format.md | |
| `objectFit` (5 modes), `objectPosition` | `style.rs:811-820` | DOCUMENTED | document-format.md | |
| `fontFamily` list, `fontSize`, `fontWeight` 1 to 1000 + 14 keywords, `fontStyle` italic/oblique | `style.rs:679-690`, schema | DOCUMENTED | document-format.md | Doc says 100 to 900; code/schema accept 1 to 1000 and more keywords (`thin`, `hairline`, `black`...) |
| Synthetic italic when family has none | `paint.rs:44` | DOCUMENTED | document-format.md | |
| `textDecoration` underline / line-through (combined) | `style.rs:696` | DOCUMENTED | document-format.md | |
| `letterSpacing`, `lineHeight` (multiple, length, `normal`) | `style.rs:705-706` | DOCUMENTED | document-format.md | |
| `textAlign` left/right/center/justify | `style.rs:707` | DOCUMENTED | document-format.md | |
| `textWrap` wrap/pretty/balance (total-fit and balanced) | `layout/linebreak/optimal.rs` | THIN (site) | document-format.md, typography.md | Site and README silent; README/comparison readers assume greedy only |
| `hyphens: auto` via TeX patterns (hypher), `hyphenationExceptions` | `layout/hyphenate.rs` | THIN | document-format.md, typography.md | Language list never given ("English and Spanish among the languages"); not on site |
| `fontFeatureSettings`, `fontVariantNumeric` | `style.rs:738-739` | THIN (site) | document-format.md, typography.md | |
| `maxLines`, `textOverflow: ellipsis` | `style.rs:673,731` | THIN (site) | document-format.md | |
| `orphans`, `widows` | `paginate.rs:45-46` | DOCUMENTED | document-format.md | |
| CSS Grid as a native style | not present in `style.rs` / schema | n/a | README says "print CSS Grid subset" | Grid exists only in the HTML compiler (lowered to flex rows) and internally for `tableColumns`; see overclaims |

## 4. Pagination

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Automatic flow onto new pages | `layout/paginate.rs` | DOCUMENTED | document-format.md, web | |
| Repeated headers/footers (`fixed`) | `paginate.rs` | DOCUMENTED | web/features | |
| Repeated table header rows | `table.rs` | DOCUMENTED | web, html.md | |
| Rows kept whole | inspection reason `row_kept_whole` | DOCUMENTED | document-format.md | |
| Margin dropped at a page break | `paginate.rs` | DOCUMENTED | document-format.md | |
| Break decision reasons (13 reasons, 4 decisions) | spec/inspection.schema.json `$defs/break` | THIN | layout-report.md names sections, not the reasons | The enum (`forced_break`, `unsplittable`, `keep_together`, `keep_with_next`, `row_kept_whole`, `nothing_left_here`, `text_lines`, `view_children`, `break_inside`, `taller_than_page`, `no_room_to_move`, `keep_with_next_chain_too_tall`, `orphans_widows`) is only in the schema |
| Look-ahead window pagination | `paginate.rs` | DOCUMENTED | rendering.md | |
| Per-page different templates (several `page` nodes of different sizes in one document) | schema `document.children` | THIN | document-format.md ("one or more page") | Never stated that sizes/orientation can differ per `page` node |
| First-page-only header exception (`hideOnFirstPage`) | `tree.rs:459` | DOCUMENTED | document-format.md | |

## 5. Text, fonts and typography

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| OpenType shaping with HarfRust (GSUB/GPOS/GDEF) | `fonts.rs:22` | DOCUMENTED | typography.md, llms.txt | |
| Bidi (unicode-bidi), RTL runs, Arabic reshaping at line edges | `layout/text.rs:815`, test `text.rs:1039` | THIN | typography.md, one hedged sentence in document-format.md | document-format says "Text covers Latin, Greek and Cyrillic" and "Check complex scripts and emoji"; site silent. Readers conclude no RTL |
| Unicode line breaking (UAX 14), soft hyphens, cluster break of overlong words | `text.rs:1-8` | DOCUMENTED | typography.md | |
| Justification | `text.rs:806` | DOCUMENTED | typography.md | |
| Explicit newlines, blank lines keep height | `text.rs:1192` | THIN | typography.md ("Explicit newlines are respected") | |
| Built-in families: Helvetica, Times-Roman, Courier (Liberation), Archivo, DejaVu symbols | `fonts.rs:441`, `fonts/` | DOCUMENTED | document-format.md, web/features | |
| Generic aliases `sans-serif`, `serif`, `monospace` | `fonts.rs:160` | DOCUMENTED | document-format.md | |
| Per-request fonts (`fonts[]`: family, weight, style, src), 32 faces / 24 MiB / 64 MiB shaping | `fonts.rs:922-930,1630` | DOCUMENTED | document-format.md | |
| Font file formats TTF/OTF | `fonts.rs` (skrifa) | DOCUMENTED | typography.md | A test helper reads `ttc`/`otc` (`fonts.rs:2455`); collection support in production path not confirmed. WOFF/WOFF2 not handled |
| Deployment fonts (`install_fonts`) | `fonts.rs:1689` | DOCUMENTED | document-format.md (PRESSJET_FONTS_DIR) | Rust function name itself only in CHANGELOG |
| `FontCatalog` (caller-owned reusable fonts) | `fonts.rs:624` | THIN | guides/rust.md mentions `Renderer::add_font` only | Engine-level `FontCatalog`, `generate_with_resources` undocumented |
| Glyph fallback chain (face → Liberation Sans → DejaVu) | `fonts.rs:833` | DOCUMENTED | document-format.md | |
| CSS-style weight matching, `font_substituted` report | `fonts.rs:874` | DOCUMENTED | document-format.md | |
| Embedding-permission check (OS/2 fsType) | `fonts.rs` | DOCUMENTED | typography.md | |
| Font subsetting on output | krilla | THIN | typography.md (one clause) | Not on site |
| Variable-font axes | not exposed | DOCUMENTED (as absent) | typography.md | |
| Emoji / colour fonts | no dedicated code found | hedged | document-format.md | Not verified as supported; leave as is |
| Hyphenation Cargo feature `hyphenation`, charts feature `charts` | `pressjet-engine/Cargo.toml` `[features]` | MISSING | none | Rust embedders cannot learn they can drop either |

## 6. Images and SVG

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| PNG and JPEG only (WebP refused) | `images.rs:136` | DOCUMENTED | document-format.md | |
| JPEG EXIF orientation honoured without re-encoding | `images.rs:79-98` | DOCUMENTED | document-format.md | |
| JPEG passed through (no recompression) | `images.rs:175` | MISSING | none | Relevant to file-size/quality questions |
| Embedded ICC profiles kept | `images.rs:244`, test `images.rs:503` | MISSING | web/features says "color profile ... embedded" only for PDF/A | |
| PNG alpha / transparency | `images.rs:233` | MISSING | none explicit | Implied by "transparent PNG" in a watermark example only |
| Pixel budget across all images, image cache by digest | `images.rs:101,224` | DOCUMENTED | document-format.md (Limits), rendering.md | |
| `low_resolution_image` check (<100 dpi) | `check.rs:36` | DOCUMENTED | layout-report.md | |
| SVG profile: shapes, paths, g, defs, use, symbol, clipPath, linear/radial gradients, style sheets, text/tspan | `vector.rs:81-103` | DOCUMENTED | document-format.md | |
| SVG limits (128 KB, 2,000 elements, 32 levels, 20,000 segments, 4 KB text, 64 stops) | `vector.rs:37-44` | DOCUMENTED | document-format.md | |
| SVG refusals: masks, filters, blend modes, patterns, raster images, textPath | `vector.rs:119-122` | DOCUMENTED | document-format.md | |

## 7. Barcodes, charts, verification codes

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| QR (EC L/M/Q/H) | `barcode/mod.rs:116`, `tree.rs:1884` | DOCUMENTED | verification.md, web | |
| PDF417 (EC 0 to 8, `columns` 1 to 30) | `barcode/pdf417.rs` | DOCUMENTED | verification.md | |
| Data Matrix | `barcode/mod.rs` | DOCUMENTED | verification.md | |
| Code 128 | `barcode/mod.rs` | DOCUMENTED | verification.md | No EAN/UPC/Code 39/ITF/Aztec in code |
| `{pageNumber}`/`{totalPages}` in barcode value | schema barcode.value | DOCUMENTED | verification.md | |
| `barcode_too_small`, `barcode_covered` checks | `check.rs:35` | DOCUMENTED | layout-report.md | |
| Charts: bar, line, area, pie, donut, scatter | `chart/mod.rs:58` | DOCUMENTED | guides/charts.md | Not on web/features; one mention class on web/index is about benchmark charts |
| Chart options: stacked, horizontal, legend, valueLabels, grid, dataTable, axis min/max/title, 12-colour palette | `chart/mod.rs:35-60` | DOCUMENTED | guides/charts.md, document-format.md | |
| Chart limits: 12 series, 2,000 values, 366 categories | `chart/mod.rs:29-33` | DOCUMENTED | document-format.md | |
| Chart accessible `dataTable` | schema chart.dataTable | DOCUMENTED | document-format.md | |
| Verification codes on every page (id, digest, page, Ed25519 signature, key scope) | `verification.rs` | DOCUMENTED | verification.md, web/features | |
| Code formats qr/pdf417/datamatrix, 7 positions, size, caption, inset, `{id}` URL | `verification.rs:26-36` | DOCUMENTED | verification.md | |
| Verify a scanned code (`verify`, `verify_with_key_scope`) | `verification.rs`, `job.rs` Verify | DOCUMENTED | verification.md | |
| Verification codes from HTML requests (`verification` request key) | `pressjet-html/src/lib.rs:78,673` | MISSING | html.md option list omits it | |

## 8. Template engine

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Tuple template format `{"v":1,"root":[...]}` | `template.rs:693` | DOCUMENTED | docs/agents/templates.md | docs/templates.md is a 20-line stub pointing there |
| `["field", key]` text binding (string or finite number) | `template.rs:603` | DOCUMENTED | agents/templates.md | |
| `["each", key, child]` loops, nested scopes | `template.rs:604` | DOCUMENTED | agents/templates.md | |
| Image `src` and barcode `value` bound to a field | `template.rs:503-509` | DOCUMENTED | agents/templates.md | |
| Chart `categories` / series `values` / `points` bound to a field | `template.rs:297-360`, template.schema `$defs/chart` | THIN | document-format.md (one sentence) | agents/templates.md "Authoring contract" says "Other properties and styles are literals" and its prompt lists only view/text/image; charts and barcodes omitted from the node list |
| Allowed template nodes: view, text, image, barcode, chart | `template.rs:615-619` | THIN | agents/templates.md prompt says "view, text or image" | `table`, `svg` and `field` nodes are NOT allowed in templates; that restriction is undocumented |
| Limits: depth 32, 500,000 steps, 16 Mi units, 100,000 per text | `template.rs:13-15` | DOCUMENTED | agents/templates.md | |
| `validate_template`, `template_text_fields`, `expand_template`, `render_parsed_template` | `lib.rs:84`, `job.rs` | THIN | CLI and JS `expandTemplate` documented; Rust functions not | |
| Conditionals, formatters, partials | not in code | n/a | docs correctly say app formats values | Not implemented; docs do not claim them |
| Template versioning/registry | server (`template_registry.rs`) | out of scope | | Engine has only `v: 1` |

## 9. HTML compiler (`pressjet-html`)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Cascade, specificity, `!important`, inheritance, `inherit` | `css.rs:1332` | DOCUMENTED | html.md | |
| `initial`, `unset`, `revert` keywords | `css.rs:826` | MISSING | none | |
| CSS custom properties `--x` and `var()` with fallback | `css.rs:82-290`, test `css.rs:1417` | THIN | html.md only inside a limits paragraph ("every `var()` resolution kept counts") | Never listed as supported. High-impact: readers assume no CSS variables |
| Selectors: type, class, id, attribute, descendant, child, `:first-child`, `:last-child`, `:only-child`, `:first/last-of-type`, `:nth-*` | `selectors.rs` | DOCUMENTED | html.md | |
| `:root`, `:not(.class)` | `selectors.rs:76,225` | THIN | html.md mentions `:not(.c)` only in limits | |
| `::before` / `::after` with strings, `attr()`, counters | `selectors.rs:1-3` | DOCUMENTED | html.md | |
| `@page` size, margins, 16 margin boxes, `counter(page)`, `counter(pages)` | `css.rs:606`, `build.rs:1207` | DOCUMENTED | html.md, guides/pagination.md | |
| Running elements `position: running()` / `content: element()` | `build.rs` | DOCUMENTED | html.md, guides/pagination.md | |
| `@media print` (and `all`, `not screen`) | `css.rs:531` | DOCUMENTED | html.md | |
| `@font-face` (data URL or attached file) | `lib.rs:1072` | DOCUMENTED | html.md | |
| `@import`, `@supports` and other at-rules ignored with `ignored_css` | `css.rs:563-590` | THIN | html.md general statement | |
| Shorthands: margin, padding, border*, background, font, flex, gap/grid-gap, list-style, text-decoration, place-items, `page-break-*` | `css.rs:643-820` | THIN | html.md lists some | `font` shorthand and `place-items` not stated |
| Units px, pt, pc, in, cm, mm, Q, em, rem, ex, ch, % | `css.rs:1172-1185` | THIN | html.md says sizes "keywords, em, rem, %" | No `calc()`, `min()`, `max()`, `clamp()`, `vw/vh` in the compiler (undocumented limitation) |
| Font-size keywords, `larger`/`smaller`, weight `bolder`/`lighter` | `css.rs:1130`, `build.rs:833` | THIN | html.md "sizes (keywords...)" | |
| Block flow, margin collapsing, inline formatting, `<br>`, whitespace collapsing | `build.rs` | DOCUMENTED | html.md | |
| `display`: block, inline, inline-block, flex, inline-flex, grid, inline-grid, table*, inline-table, list-item, contents, flow-root, none | `build.rs:1335,1691,2493-2494` | THIN | html.md names flex, grid, inline-block | `contents`, `flow-root`, `inline-flex/grid/table` undocumented |
| Flexbox properties | `build.rs` KNOWN list | DOCUMENTED | html.md | |
| Grid: `grid-template-columns` (fr, lengths, %, `repeat()`), `gap` | `build.rs:2494` | DOCUMENTED | html.md, README | No rows/areas/placement; html.md says "explicit" columns, correct |
| `position: absolute`, `fixed` (repeats per page) | `build.rs` | DOCUMENTED | html.md | |
| `float` (limited cases), `clear` | `build.rs:2700` | DOCUMENTED (limits stated) | html.md | |
| Borders, radius, background colour, opacity, visibility, transform, box-sizing | `build.rs:69-162` | DOCUMENTED | html.md | |
| Gradients and box-shadow | `paint.rs` | DOCUMENTED | html.md | |
| `object-fit`, `object-position` on images | `build.rs` KNOWN | MISSING | html.md does not list them | |
| `text-transform` uppercase/lowercase/capitalize | `build.rs:2080` | DOCUMENTED | html.md | |
| `white-space`: pre, pre-wrap, break-spaces, nowrap | `build.rs:1463,2126` | THIN | html.md says only `white-space: pre` | |
| `direction: rtl` | `build.rs:34,2709` | MISSING | none | Inherited property is read; extent of effect not verified beyond float exclusion check. typography.md says browser-equivalent `dir` styling is outside the documented surface |
| `vertical-align` (table cells: top/middle/bottom/baseline/text-top/text-bottom) | `build.rs:3344` | THIN | html.md "(vertical-align)" | |
| Lists: disc, circle, square, decimal, decimal-leading-zero, lower/upper alpha/latin, lower/upper roman; `start`, `value`, `list-style-position` | `css.rs:1074-1087` | DOCUMENTED | html.md | `decimal-leading-zero` not named |
| `<menu>`, `<dl>/<dt>/<dd>` defaults | `css.rs:15-52`, `build.rs:2812` | MISSING | none | UA sheet covers 60+ elements; html.md never lists supported elements |
| Tables: `<thead>` repeat, `colspan`, collapsed borders, `border-spacing`, content-proportional columns | `build.rs:3017` | DOCUMENTED | html.md | |
| Tables: `rowspan` (incl. `rowspan=0`), rows joined by a span kept on one page | `build.rs:3516,3053` | THIN | guides/pdf-profiles.md only | html.md "Tables" bullet lists `colspan` only, so readers conclude no rowspan |
| Tables: `<tfoot>` (rendered as rows in place, not repeated), `<caption>`, `<colgroup>`/`<col>` scope | `build.rs:3029,3038,3311` | MISSING | none | `tfoot` is not repeated per page; say so |
| Tables: `th scope`, `headers`/`id` associations, legacy cell `width` attribute | `build.rs:3305-3311`, `css.rs:1190` | THIN | guides/pdf-profiles.md | |
| Page breaks: `break-before/after/inside`, `page-break-*`, `avoid`, `avoid-page`, `always`, `page` | `css.rs:810`, `build.rs` | DOCUMENTED | html.md, guides/pagination.md | |
| `orphans`, `widows`, `text-align: justify`, `letter-spacing`, `line-height` | KNOWN list | DOCUMENTED | html.md | |
| `text-wrap`, `hyphens` (incl. `none`), `font-feature-settings`, `font-variant-numeric`, `line-clamp`, `text-overflow` | `build.rs:39-45` | DOCUMENTED | html.md | |
| Harmless properties silently accepted (cursor, outline, transition, animation, print-color-adjust...) | `build.rs:176` | MISSING | none | Useful: explains absence of warnings |
| Images: attachment by `src` name, `data:` URLs, `images` map, `omitImages` | `lib.rs:69,290` | THIN | html.md | `omitImages` is named but never explained |
| Inline SVG: raster path (resvg) or native svg node when it has text | `svg.rs` | DOCUMENTED | html.md | 8,000,000 px raster cap (`svg.rs:11`) undocumented |
| Links `<a href>` to URL or `#id` | `build.rs` | DOCUMENTED | html.md | Not on site |
| Form controls → AcroForm: input text/email/tel/search, checkbox, radio, textarea, select (dropdown, listbox, multiple, optgroup), `<pressjet-signature>` | `build.rs:1197,2337-2422` | DOCUMENTED | html.md "Fillable controls" | `password`/`file`/`hidden` inputs skipped; `disabled` → read-only; `optgroup` flattening: all undocumented details |
| `<fieldset>`/`<legend>` radio group naming | `build.rs:2337` | DOCUMENTED | guides/pdf-profiles.md | |
| `<pressjet-chart>` element | `chart.rs` | DOCUMENTED | html.md | |
| Semantic roles from HTML for tagged PDF | `build.rs:2812` | DOCUMENTED | html.md | |
| `lang` on elements | `build.rs` | DOCUMENTED | guides/pdf-profiles.md | |
| Request keys: stylesheets, images, omitImages, fontFamily, fonts, profile, conformance, created, lang, facturX, associatedFiles, engine, verification | `lib.rs:64-80` | THIN | html.md | `verification` missing from the list |
| Compiler diagnostics (cap 100, `html_too_large` always kept) | `diagnostics.rs:27-31` | THIN | layout-report.md lists codes | Cap of 100 undocumented; `html-table-grid` code (`build.rs:3059`) is emitted but not in check.schema.json or docs |
| Source map (node → HTML line/tag), phase timings | `lib.rs:86-110` | DOCUMENTED | layout-report.md, inspection schema | |
| Limits: depth 512, 500,000 elements, style budget, 64 `:nth`/`:not` markers | `dom.rs:70-83`, `selectors.rs:63` | DOCUMENTED | html.md | |
| Quirks-mode body margin handling | `build.rs` | DOCUMENTED | html.md | |

## 10. PDF output features

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Bookmarks (outline) from headings, nested by level, tagged or not | `paint.rs:1449-1487`, test `mod.rs:1656` | THIN | one sentence each in document-format.md and pdf-operations.md | Not on site/README/capabilities. Readers conclude "no bookmarks" |
| Named destinations from `id` | `paint.rs:1647` | THIN | document-format.md | |
| External and internal links, tagged link annotations | `paint.rs` | THIN (site) | document-format.md, html.md | |
| Metadata: title, author, language, creation date, producer | `paint.rs:1671-1689` | DOCUMENTED | pdf-operations.md | No subject/keywords/creator in code |
| Deterministic bytes (no date unless `created`) | `paint.rs:1684` | THIN | document-format.md (react-pdf section), rendering.md | Buried in a migration subsection |
| Tagged PDF (structure tree, artifacts, reading order) | `paint.rs:1653` | DOCUMENTED | document-format.md, standards.md | |
| PDF/A-2b | `tree.rs` conformance, schema `standard` | DOCUMENTED | standards.md, web/features | |
| PDF/A-3b | schema `standard` | DOCUMENTED | standards.md | web/features says only "PDF/A-2b, PDF/UA-1 or both" |
| PDF/A-4, PDF/A-4f | schema `standard` | DOCUMENTED | standards.md, web/index one line | |
| PDF/UA-1 | `paint.rs:1509` | DOCUMENTED | standards.md | |
| PDF/UA-2 (PDF 2.0, structure destinations) | `layout/ua2.rs` | DOCUMENTED | standards.md, document-format.md | |
| Combined conformance (array) | `paint.rs:1501` | DOCUMENTED | html.md | No PDF/A-1, no A-level (2a/3a), no PDF/X in code |
| Associated/embedded files (1 to 8, 2 MiB, source/data/supplement) | `layout/attachments.rs` | DOCUMENTED | document-format.md | Only allowed with pdf-a-3b / pdf-a-4f per docs; not verified whether plain PDFs accept them |
| Factur-X / ZUGFeRD: MINIMUM, BASIC WL, BASIC, EN 16931, EXTENDED | `layout/factur_x.rs:45-55` | DOCUMENTED | html.md, standards.md | Native JSON `facturX` document property not in document-format.md's document row |
| AcroForm creation (text, multiline, checkbox, radio, dropdown, listbox, signature) | `layout/fields.rs`, schema `$defs/field` | DOCUMENTED | document-format.md | |
| Field options: readOnly, required, defaultValue, multiple, tabIndex, appearance | schema field | DOCUMENTED | document-format.md | |
| Accessible (tagged) form fields | `layout/fields/accessibility.rs` | DOCUMENTED | document-format.md | |
| Stream compression | krilla default | MISSING | none | No user option; unsure of exact defaults |

## 11. PDF operations

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Merge PDFs (content streams byte-identical) | `merge.rs:144` | DOCUMENTED | api/operations.md | |
| Merge keeps tag trees of tagged inputs | `merge/tags.rs` | DOCUMENTED | pdf-operations.md | |
| Merge with one bookmark per input | `merge.rs:155` `merge_pdf_slices_with_bookmarks` | MISSING | none | Public Rust API |
| Merge preflight (page count, has form) | `merge.rs:210` | MISSING (Rust) | none | WASM export `pressjet_merge_preflight` |
| Page operations: reorder, duplicate, rotate (quarter turns), extract, split | `merge/pages.rs:86` `assemble_pdf_pages` | THIN | pdf-operations.md attributes it to "the browser packet builder" | Public Rust function and WASM export; reads as a web toy, not a library capability |
| Overlay/watermark marks (view, text, image, svg, barcode, table) | `overlay.rs` | DOCUMENTED | api/operations.md, web/index | |
| Overlay keeps PDF/A claim (marks rendered as PDF/A-2b) | `overlay.rs:285-340` | DOCUMENTED | api/operations.md | |
| Rasterize PDF pages to PNG (hayro), scale ≤ 4, default 1.25 | `raster.rs:18-19` | DOCUMENTED | api/operations.md | Default and maximum scale undocumented |
| Rasterize/normalize a single image (PNG, JPEG, WebP in) to PNG, max dimension | `raster.rs:23,104-118` | MISSING | none | `mimeType`, `maximumImageDimension` options |
| Preview (render + rasterize + PDF base64) | `job.rs` Preview | DOCUMENTED | api/render.md | |
| JBIG2 / JPEG 2000 decoding in rasterizer | Cargo deps hayro-jbig2, hayro-jpeg2000 | MISSING | none | Present as dependencies; not verified end to end |
| Redaction: plan / preview / apply, text, regex, image and rectangle selectors, review reasons, plan MAC key | `redact.rs` | DOCUMENTED | guides/redaction.md, web/redact-pdf | |
| Visual redaction (WASM, feature `visual-redaction`) | `pressjet-wasm/src/lib.rs`, `redact.rs` `visual_redaction_pdf` | DOCUMENTED | guides/redaction.md | |
| Metadata scrub (`scrubMetadata`) | guides/redaction.md | DOCUMENTED | guides/redaction.md | |
| AcroForm export values | `acroform.rs:300` | DOCUMENTED | document-format.md, guides/rust.md | Rust only |
| AcroForm import/fill | `acroform.rs:316` | DOCUMENTED | document-format.md | Rust only |
| Flatten form (keeps tags, PrintField) | `form_flatten.rs:15` | DOCUMENTED | document-format.md | |
| Encrypt AES-256 (V5 R6), owner/user password, 8 permission names, `encryptMetadata` | `encrypt.rs` | THIN | pdf-signatures.md | Permission names `printHighQuality`, `modify`, `annotate`, `fillForms`, `accessibility`, `assemble` and `encryptMetadata` are not listed; example shows only `print`, `copy` |
| Flow drawing (`/v1/draw`): text, space, reserve, page, image commands, footer with page numbers, `appendPdfs` | `flow.rs`, spec/flow.schema.json | THIN | capabilities.md row; no prose page | `flow.schema.json` is not linked from llms.txt; no guide explains the commands |
| OCR / text layer, optimize, compare | not in library crates | n/a | pdf-operations.md mentions pilots in `tools/` | Not library features |
| Decrypt | not implemented | DOCUMENTED (as absent) | api/operations.md | |

## 12. Digital signatures (`pressjet-pades`, `engine/sign.rs`)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| PAdES B-B, B-T, B-LT, B-LTA | `pades/src/sign.rs:31-39` | DOCUMENTED | pdf-signatures.md, web/index | capabilities.md row title still says "Basic PAdES B-B signing" separately |
| Extend an existing signature / renew archive time-stamp | `sign.rs:289` | DOCUMENTED | pdf-signatures.md | |
| Document time-stamp only (`add_document_timestamp`) | `sign.rs:432` | THIN | implied by B-LTA | Standalone function undocumented |
| Multiple signatures via incremental revisions | `engine/sign.rs:3` | DOCUMENTED | pdf-signatures.md | |
| Certification (DocMDP 1/2/3) | `pdf/prepare.rs:25` | DOCUMENTED | pdf-signatures.md | |
| Field lock (FieldMDP all/include/exclude) | `pdf/prepare.rs:48` | DOCUMENTED | pdf-signatures.md | |
| Sign an existing empty signature field or name a new one | `prepare.rs:82` | DOCUMENTED | pdf-signatures.md | |
| Visible signature: page, rect, up to 12 text lines | `engine/sign.rs:186-230` | DOCUMENTED | pdf-signatures.md | Limits (12 lines, 200 chars, WinAnsi only) undocumented |
| Visible signature with a PDF/graphic appearance (`Appearance::Pdf`) | `pdf/appearance.rs:19` | MISSING | none | Rust only; HTTP path uses text only |
| `location` in signature (HTTP key) and `contact_info` (Rust) | `engine/sign.rs:186`, `prepare.rs:85-86` | MISSING | field table in pdf-signatures.md omits `location` | |
| Algorithms: RSA PKCS#1 v1.5, RSA-PSS, ECDSA P-256/P-384/P-521; SHA-256/384/512 | `algorithm.rs`, `key.rs:18-22` | DOCUMENTED | pdf-signatures.md | No EdDSA for PDF signatures (Ed25519 is verification codes only) |
| `AlgorithmPolicy` (min RSA bits, allowed digests/curves) | `algorithm.rs` | DOCUMENTED | pdf-signatures.md | |
| Providers: PKCS#12, PKCS#8 (`SoftwareKey`) | `provider.rs:91,140` | DOCUMENTED | pdf-signatures.md | |
| PKCS#11 / HSM (feature `pkcs11`) | `provider/pkcs11.rs` | DOCUMENTED | pdf-signatures.md, web/index | |
| AWS KMS, Azure Key Vault, Google Cloud KMS; metadata-server tokens; `AwsCredentials::from_env` | `provider/remote.rs:201-209,43,97` | DOCUMENTED | pdf-signatures.md, web/index | `from_env` unlisted |
| `CallbackProvider` | `provider.rs:292` | DOCUMENTED | pdf-signatures.md | |
| Detached/deferred signing: `prepare_signature`, `PendingCms`, `PreparedPdf::embed` | `prepare.rs:581`, `cms.rs:130` | DOCUMENTED | pdf-signatures.md | |
| Durable external signing: `ExternalSignature` with `checkpoint` / `resume`, `PreparedPdf::resume_unsigned` | `sign.rs:115-208`, `prepare.rs:192` | MISSING | none | Lets a prepared PDF survive a restart while a remote signer answers |
| RFC 3161 TSA client with custom header, nonce | `tsp.rs:28-40` | DOCUMENTED | pdf-signatures.md | |
| OCSP and CRL fetching/validation, DSS + VRI | `revocation.rs`, `pdf/dss.rs` | DOCUMENTED | pdf-signatures.md | |
| Network transport with host allow-list (feature `network`) | `transport.rs`, Cargo `network` | THIN | env var `PRESSJET_REVOCATION_HOSTS` documented; Rust feature flag `network` not | |
| Validation: indications PASSED/FAILED/INDETERMINATE, modification levels, proof of existence, revocation modes | `validate.rs`, `pdf/diff.rs:20-31` | DOCUMENTED | pdf-signatures.md | `ValidationPolicy.revocation_grace` and `uncertified_allows` knobs undocumented |
| Shadow-attack / signature-wrapping checks | `pdf/inspect.rs`, `pdf/diff.rs` | DOCUMENTED | pdf-signatures.md, web/index | |
| ESS signing-certificate-v2, CMSAlgorithmProtection | `cms.rs:5-8` | DOCUMENTED | pdf-signatures.md (v2 only) | |
| Sequential approvals (`ApprovalChain`) | `engine/sign.rs:10` | DOCUMENTED | guides/rust.md | |
| Evidence primitives: `AuditTrail`, `CompletionCertificate` (CMS + timestamp), `qr_payload` / `verify_qr_payload` | `evidence.rs` | THIN | one paragraph in pdf-signatures.md | No example, no field list |
| Qualified-certificate checks (ETSI QcCompliance, QSCD, QcType esign), `verify_signing_credential`, `finish_hosted_signature` | `assurance.rs` | THIN | docs/cloud.md describes the behaviour for Cloud/eID Easy | The reusable Rust functions are not mentioned anywhere |
| Test PKI / TSA / OCSP (`testkit` feature) | Cargo `testkit` | THIN | pdf-signatures.md Acrobat fixture section | |

## 13. Storage-neutral envelope engine (`engine/envelope`)

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Operations prepare_template, prepare_pdf, open, view, decide, revoke, seal, void, void_copy, effects, verify | `envelope.rs:5-15` | DOCUMENTED | signing-library.md, guides/rust.md | |
| States open/declined/revoked/finalizing/available/voided (+expired view) | `envelope/model.rs:27-35` | DOCUMENTED | signing-library.md | |
| Ordered signers, up to 32, roles `signer-N` / legacy `cliente`/`empresa` | `envelope/fields.rs:26` | DOCUMENTED | signing-library.md | |
| Marks signature/initials, up to 256 boxes, minimum sizes | `fields.rs:27-42` | DOCUMENTED | signing-library.md | |
| Typed or drawn (PNG) signatures; 128 KiB / 1 MP | `rules.rs`, `stamp/image.rs` | DOCUMENTED | signing-library.md | |
| Consent text + version, prior-acceptance binding | `rules.rs` CONSENT | DOCUMENTED | signing-library.md | |
| HMAC-sealed envelope, key ring with rotation (`kid`) | `envelope/keys.rs`, `model.rs` Seal | DOCUMENTED | signing-library.md | |
| Hash-chained events, `event_chain_broken` | `envelope/chain.rs` | DOCUMENTED | signing-library.md | |
| Effects invite / seal / notifyCompletion with stable ids | `chain.rs` EffectKind | DOCUMENTED | signing-library.md | |
| Sealing: paint marks, certify PDF, CMS evidence v2 | `envelope/documents.rs` | DOCUMENTED | signing-library.md | |
| VOIDED copy watermark with custom label | `documents.rs` void_copy | DOCUMENTED | signing-library.md | |
| Expiry (default 7 days, max 365), `clock_behind` | `rules.rs` DEFAULT_LIFETIME_DAYS | DOCUMENTED | signing-library.md | |
| Pure: caller supplies clock, randomness, keys | `envelope.rs:17-19` | DOCUMENTED | guides/rust.md | |
| 34 stable error codes | `envelope/error.rs:59-93` | DOCUMENTED | errors.md, signing-library.md | Not individually cross-checked against errors.md |
| Canonical JSON tolerant of key order, `2.0`, `-0` | `envelope/canonical.rs`, `model.rs:12` | DOCUMENTED | signing-library.md | |
| Cloud fields: typed field values, vector signature drawing (strokes), extended name fonts | `envelope/cloud_fields.rs`, `cloud_text.rs`, `signing_flow.rs` | out of scope (Cloud) | docs/cloud.md | `pub mod cloud_fields` is public in the engine crate but serves the hosted product |

## 14. Inspection, checking, limits

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| Layout check with 26 diagnostic codes, JSON Pointer, fix text | spec/check.schema.json, `check.rs` | DOCUMENTED | layout-report.md, web | Doc table matches the schema enum exactly |
| `anchors`, `pages[].filled`, `dropped` | check.schema | DOCUMENTED | layout-report.md | |
| `check_and_generate` (one pass: report + PDF, optional source-fragment trace) | `job.rs:103` | MISSING | none | Rust API |
| Inspection: box tree, styles table, nodes map, breaks, fonts (builtIn/installed/request), timings (10 phases) | spec/inspection.schema.json, `inspect/report.rs` | DOCUMENTED | layout-report.md, web/index | Caps 20,000 boxes / 5,000 breaks only in schema |
| Inspect page range | `InspectOptions`, wasm `inspectPages` | DOCUMENTED | layout-report.md (`--pages`) | |
| HTML source lines in inspection | `inspect` `HtmlSources` | DOCUMENTED | layout-report.md | |
| `page_lines` (text of each page, line by line) | `lib.rs:103` | MISSING | none | |
| `Limits` (pages 200, pixels 24 M, nodes 10,000, response 32 MiB as library defaults) | `limits.rs` | THIN | document-format.md quotes server defaults | Library default node limit is 10,000; docs say 20,000 (server default). See contradictions |
| Other fixed limits: depth 32, 100,000 chars/string, ±100,000 numbers, style text 160 | `tree.rs:119-130` | DOCUMENTED | document-format.md | |
| `with_cache_scope` (per-caller cache isolation) | `cache_scope.rs` | MISSING | CHANGELOG only | |
| `ErrorKind` Request / Document / Limit | `error.rs` | THIN | guides/rust.md ("typed errors") | |
| `PROTOCOL_VERSION`, 18 request keys | `job.rs:19` | DOCUMENTED | OpenAPI / http-api.md | |

## 15. Facade (`pressjet`) and WASM

| Feature | Evidence | Doc status | Where documented | Note |
| --- | --- | --- | --- | --- |
| `Renderer`: render_document, render_html, render_template, merge, overlay, form_values, fill_form, flatten_form, plan/preview/apply_redaction, start_approvals/approve, sign, prepare_signing_*, seal_envelope, void_copy | `crates/pressjet/src/lib.rs:141-388` | DOCUMENTED | guides/rust.md | `render_document`/`render_template` have no example |
| `add_image`, `add_font`, `with_maximum_input_bytes`, `with_redaction_options` | `lib.rs:154-189` | DOCUMENTED | guides/rust.md | |
| `Accessibility` enum: Standard, PdfUa1, PdfUa2 only | `lib.rs:95` | THIN | guides/rust.md example | `Html` struct has no PDF/A, Factur-X, fonts-family, lang or created option; facade HTML is narrower than HTTP. Undocumented limitation |
| `Signature { certify: bool }` only (no level/visible/lock in facade) | `lib.rs:116` | THIN | guides/rust.md | Advanced options need `pressjet-pades` directly |
| No facade methods for rasterize, encrypt, inspect, check, verify codes, validate signatures | `lib.rs` (absent) | MISSING | none | Available only through `pressjet-engine`/`pressjet-pades`; guides/rust.md does not say which crate to use |
| WASM exports: `pressjet_render(flags)` (HTML bit, inspect bit), `pressjet_merge_preflight`, `pressjet_merge`, `pressjet_assemble_pages`, `pressjet_visual_redaction`, `pressjet_abi_version` (4 or 5) | `pressjet-wasm/src/lib.rs` | THIN | guides/browser.md documents the JS SDK | The raw WASI ABI (stdin/stdout/stderr contract, flags) is undocumented; fine if only the JS SDK is supported, but nothing says so |
| WASM features `document-rendering`, `visual-redaction` | `pressjet-wasm/Cargo.toml` | MISSING | none | |

---

## (1) MISSING features

1. HTML: `verification` request key (page verification codes from HTML).
2. HTML: `object-fit` / `object-position`.
3. HTML: `initial` / `unset` / `revert`.
4. HTML: `direction: rtl` is read (extent not verified).
5. HTML: `<tfoot>`, `<caption>`, `<colgroup>`/`<col>`, `<menu>`, `<dl>`; no list of supported elements exists at all.
6. HTML: list of harmless properties accepted silently.
7. Images: JPEG pass-through, ICC profile retention, PNG alpha.
8. Rasterize: single image normalization (PNG/JPEG/WebP → PNG, `mimeType`, `maximumImageDimension`); JBIG2/JPEG 2000 input decoding.
9. Merge with bookmarks per input (`merge_pdf_slices_with_bookmarks`), `merge_input_info`.
10. Signing: `Appearance::Pdf` graphic visible signatures; `location` / `contact_info`; `ExternalSignature` checkpoint/resume; `PreparedPdf::resume_unsigned`.
11. Rust engine APIs: `check_and_generate`, `page_lines`, `with_cache_scope`, `FontCatalog`/`generate_with_resources`, `generate_with_images`.
12. Cargo features: engine `hyphenation`, `charts`; pades `network`; wasm `document-rendering`, `visual-redaction`.
13. Which facade gaps exist (no rasterize/encrypt/inspect/check/validate on `Renderer`) and which crate to use instead.
14. Output stream compression behaviour.

## (2) THIN features (implemented, easy to miss)

Highest impact for "does PressJet have X?" questions:

1. **Bookmarks/outlines from headings**: one sentence in the reference; absent from site, README, capabilities.
2. **Hyperlinks and named destinations**: reference only.
3. **CSS variables (`var()`)**: only inside a limits paragraph.
4. **HTML `rowspan`**: only in the PDF profiles guide; `html.md` lists `colspan` alone.
5. **RTL/bidi and Arabic shaping**: in typography.md, but document-format.md says "covers Latin, Greek and Cyrillic".
6. **Hyphenation languages**: never listed.
7. **Total-fit (`pretty`) and balanced line breaking, OpenType features, line clamp**: reference only.
8. **Gradients, box shadows, transforms**: reference only (site mentions transforms for watermarks).
9. **Native `table` node, `tableColumns`, `rowSpan`/`columnSpan`**: reference only; missing from the Nodes table.
10. **`field` node** missing from the Nodes table and children lists.
11. **Page operations** (reorder/rotate/split/extract/duplicate): presented as a browser tool, not a library function.
12. **Encryption permissions**: eight names and `encryptMetadata` not listed.
13. **Flow drawing (`/v1/draw`)**: capability row and schema only, no guide; schema not in llms.txt.
14. **Template charts/barcodes binding**: contract says only image `src` and barcode `value` bind; prompt lists only view/text/image.
15. **Evidence primitives** (`AuditTrail`, `CompletionCertificate`, QR payload): one paragraph.
16. **Qualified-certificate checks**: Cloud doc only.
17. **PDF/A-3b, PDF/A-4, PDF/A-4f, PDF/UA-2, Factur-X**: documented in docs, but `web/features` and `web/use-cases` state "PDF/A-2b, PDF/UA-1 or both" / "PDF/UA-1 or PDF/A-2b".
18. **AcroForms, charts, redaction, merge, overlay, rasterize, encryption, templates, inspection**: none appear on `web/features/index.html` ("Everything the press can print"); README covers them in half a sentence.
19. Break-decision reasons, inspection caps, deterministic output, font subsetting, per-`page` different sizes, extra CSS units (pc, Q, ex, ch), `display` values (`contents`, `flow-root`, `inline-*`), `white-space` values, `:root` / `:not(.class)`, font `fontWeight` 1 to 1000 and keyword list.

## (3) Overclaims (docs say more than the code does)

1. **README "Flexbox and a print CSS Grid subset"** in the "Paginated documents" bullet reads as an engine layout mode. The native style has no grid properties (`style.rs`, schema `$defs/style`); grid is only `grid-template-columns` + `gap` in the HTML compiler, lowered to rows. `rendering.md` and `html.md` say this accurately; the README wording invites the wrong inference.
2. **web/features "Sign the finished PDF ... PAdES B-B to B-LTA · RSA · ECDSA"** is accurate, but **"Prove where a page came from ... signed with Ed25519"** next to it can be read as Ed25519 PDF signatures; the PAdES code has no EdDSA (`key.rs:18-22`).
3. **html.md "images ... in blocks or in a line of text"** versus **document-format.md "An image inside a text node is accepted and checked, but not drawn yet"** and `tree.rs:1994` (inline image only validated). I did not trace how the HTML compiler lowers inline images, so this is either an overclaim or a contradiction; one of the two statements needs a qualifier.
4. **pdf-operations.md** mentions "adding a search layer" and "lossless optimization" pilots. These live in `tools/document-workspace`, not in the library crates: there is no OCR, optimize or compare code in scope. The sentence is hedged ("pilots") but sits in the operations page.
5. No other overclaim found: barcodes (4 symbologies), chart kinds (6), Factur-X profiles (5), conformance levels (6), KMS clouds (3) and PAdES levels (4) all match code.

## (4) Stale or contradictory statements

1. **Node limit**: document-format.md "The defaults: ... 20,000 nodes" and html.md "320 MB at the default 20 000 nodes" are the server default; `Limits::default()` in the library is 10,000 (`limits.rs`) and its doc comment calls those "The server's defaults". Rust embedders get half of what the docs state.
2. **Standards on the website**: `web/features` and `web/use-cases` say PDF/A-2b and PDF/UA-1 only; `web/index.html` and docs say PDF/UA-2, PDF/A-4, Factur-X.
3. **Signing on the website**: `web/features` card says "with your PKCS#12 certificate"; `web/index.html` and docs list HSM, AWS KMS, Azure Key Vault, Google Cloud KMS.
4. **document-format.md Nodes table** disagrees with its own later sections and with the schema: `document` row omits `associatedFiles`, `facturX`; `page`/`view` children omit `field`; `view` row omits `tableColumns`, `lang`, `headerScope`, `columnSpan`, `rowSpan`, `tableHeaderId`, `headers`; `text` row omits `floatExclusion`, `href`, `lang` and the table-cell properties; `svg` row omits `wrap`.
5. **fontWeight**: document-format.md "100–900"; schema and code accept 1 to 1000.
6. **Script coverage**: document-format.md "Text covers Latin, Greek and Cyrillic" (true of the built-in fonts) versus typography.md describing Arabic/Hebrew bidi shaping with user fonts. The first sentence is what gets quoted.
7. **capabilities.md** keeps two rows, "Basic PAdES B-B signing" and "PAdES B-T, B-LT, B-LTA and validation", a Beta 7 era split; it also has no row for charts, hyperlinks/bookmarks, page operations or evidence-only features.
8. **Release availability**: README and llms.txt say npm is at Beta 7 and crates.io at Beta 8; guides/rust.md repeats crates.io Beta 8. If Beta 9 has since been published to those registries this is stale (cannot be verified from the source tree).
9. **typography.md** opens with HarfRust vs Rustybuzz history ("Beta 7 used Rustybuzz"), which is release history in a feature page.
10. **docs/templates.md** is a stub; the real template reference is under `agents/templates.md`, titled for agents, so "template syntax" is hard to find from the nav.
11. **Diagnostic code `html-table-grid`** (`pressjet-html/src/build.rs:3059`) uses a hyphenated name outside the `check.schema.json` enum and the layout-report table; either the schema or the code is out of step.
12. **llms.txt** links document, template, check and inspection schemas but not `spec/flow.schema.json`.
