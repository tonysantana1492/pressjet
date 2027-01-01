# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org).

## Unreleased

### Added

- HTML requests accept `browserMargins: true` to keep running elements
  in flow and print page counters without repeating named headers.

- `POST /v1/edit-text` changes text an unsigned PDF already shows. The new text
  keeps the font, size and color of the old; the rest of the line and paragraph
  moves, and right-aligned, centered and justified text stays aligned. Text
  that does not fit, is ambiguous or needs a character the PDF's font lacks is
  refused; `onMissingGlyph: "substitute"` uses a similar font instead.
- `POST /v1/read-text` returns a PDF's text blocks with their place, font and
  alignment.
- Both are in `pressjet render --operation`, the TypeScript, Python, Go and PHP
  SDKs (`editText`, `readText`) and the Rust SDK. See
  [Edit text in an existing PDF](docs/edit-text.md).
- Add `columnShare` to a cell in an `autoTableColumns` view: the part of the
  table its column takes, in percent.
- Add `pixelSize` to an image: without a width it takes the size of its file, a
  CSS pixel for each of its pixels, instead of filling the room.
- Accept `inlineMiddle` on a field, as on an image: its middle sits half the
  x-height above the baseline of its row.
- Add `continueText` to a wrapping row of text and boxes: a text that does not
  fit beside the item before it starts there all the same and goes on below, as
  in a browser. HTML uses it for text beside a control, an image or an inline
  block, which moved below it whole.
- With `onMissingResource: "browser"`, set text whose font family is missing
  and has no generic fallback in `serif` and report it as a warning instead of
  refusing the document.

### Fixed

- Match native text input dimensions and rounded frames at fractional
  offsets. Use DejaVu Sans Mono for browser textareas, including edits,
  and Noto Sans Arabic for missing Arabic glyphs in pixel-based layout.
  Keep hanging spaces after RTL words out of the next visual position.

- Preserve a collapsed space between inline boxes only on the same line.
  Align a textarea with adjacent text using its bottom edge and count the
  parent line height once. Keep absolutely placed overlays on the initial
  page when a forced break occurs inside the flow.
- Follow RTL direction for flex rows, grids and newspaper columns. Respect
  print clipping, translated field rectangles and select padding.
- Match dictionary-free Linux Chromium for inherited and local language tags.
  Keep authored soft hyphens and support dictionary-enabled prints with
  `render --dictionary-hyphens` or smart pagination.
- Align inline gaps, monospace advances, justified runs, shared table edges
  and baseline-aligned textarea widgets more closely with Chromium print.

- PDF font descriptors now use the face's selected ascent and descent for
  text selection and reading order. HTML sizes automatic table cells in CSS
  layout units, excludes the outside collapsed border from proportional
  column weights and accounts for font advances between inline boxes.
  A line with a textarea retains the parent's ascent and descent.
- English hyphenation honors US dictionary exceptions for `en` and `en-US`.
  Visible automatic breaks in HTML now extract as U+2010. Author-supplied
  soft hyphens keep their mapping.

- Chromium pagination now evaluates nested media conditions and handles hidden
  form controls, collapsed transforms and editable textarea wrapping. Empty
  clips do not expose form values in a widget or text layer.
- Automatic tables with a specified width include cell padding and borders in
  percentage tracks. Inline text supports top and bottom alignment and paragraphs
  can set the final line alignment separately through `verticalAlign` and
  `textAlignLast` in native styles, or the corresponding CSS properties.

- Evaluate print media queries for `aspect-ratio` against the requested paper.
  In Chromium pagination, honor side breaks without extra blank pages and
  clip long nowrap lines at the printable edge after scaling.

- Keep zero-size text out of PDF glyph coordinates. Preserve mandatory breaks
  in preformatted text and split rows sized by their cells across printed pages.
- Keep option identity, nonbreaking spaces, empty group headings and the visible
  selection in printed controls. Wrap button captions and multiline fields,
  preserve tabs and placeholder lines, and respect control dimensions and clips.

- Keep private print content hidden across inline CSS comments and escapes,
  and resolve generated text, custom properties and print media conditions
  before rendering receipts and invoices.
- Distinguish HTML list ordinals from generated CSS counters. Recognize
  mixed-case marker types and preserve explicit values in automatic lists.
- Normalize single-line fields before printing or creating a PDF widget.
  Preserve fractional seconds and honor the step of date and time controls.

- Honor mixed-case CSS keywords in print styles, including `display: NONE`
  and `visibility: Hidden`. Preserve literal comments, braces and escaped
  quotes in generated text.
- Leave invalid numeric and calendar input values empty in printed forms,
  including impossible ISO weeks and malformed fractional seconds.
- Keep outside list markers clear of the body without narrowing the text
  when the page margin has room. Keep empty items on separate lines and
  inside markers independent of a leading block's style and visibility.
- Apply `list-style` position and type together, honor `::marker` suppression
  and CSS operations on `list-item`, and skip hidden counter references.
- Shrink a page to fit a `body` whose `width` is wider than it, as for any
  other box.
- Work out `calc()` in widths, heights, margins, padding and offsets, and ignore
  one that cannot be worked out with a warning. A table whose width used it
  could leave the page.
- Work out `min()`, `max()` and `clamp()` like `calc()`, and all four in
  `flex-basis`, `gap`, `font-size`, `line-height`, `letter-spacing`,
  `word-spacing`, `text-indent` and border widths too.
- Go below the floats at a `<br clear="all">`, `left` or `right`, or a `<br>`
  with the `clear` property.
- Take the height of a table row or cell as its least: the row grows with its
  content, and a cell is as tall as its row.
- Keep a float or a positioned box without a width within the room around it
  when it holds an image with a `max-width` in percent.
- Indent only the first line of a block with `text-indent` when a control, an
  image or an inline block is in it, and the box with it when it comes first.
- Keep a control or an image on the page of the text beside it.
- Give text in the `monospace` family Chromium's default size, 13 px instead of
  16 px: `code`, `pre`, `kbd`, `samp` and `tt` printed larger than in the
  browser. A size set as a length, and a list such as `Menlo, monospace`, stay.
- Place an absolute box with no positioned ancestor against the first page when
  it is set from the bottom or right, or as a percentage, and keep it from
  growing past the page area. One written inside a line no longer parts it, and
  one written after content is read after it in a tagged PDF.
- Print the margin, border and padding of a block split between named pages only
  where it starts and ends, and collapse its margins with those of its content.
- Apply `text-transform` in page margin boxes and in preserved text such as
  `pre`, and let an inline element set its own, `none` included.
- Keep `text-indent` out of tables, and spacing, line height, indent and
  `text-transform` out of form controls, unless they set their own.
- Print `font-size: xx-small` at 9 px, as Chromium does.
- Pass the whole text style of `html` to the content and the page margin boxes:
  `line-height`, `font-weight`, `font-style`, `text-align`, spacing and the rest
  were lost there, and only the font family, size and color got through.
- Keep the font, size, color, language and opacity that a box with
  `position: absolute` takes from `body` or another ancestor. One placed on the
  first page was set in the default font.
- Count an automatic margin on an inline image, box or control as 0.
- Size a table without a width by its content when its columns have percentage
  widths, instead of stretching it to the full width.
- Ignore padding, margins and separate borders on a table row.
- Resolve percentage margins inside a block with a `min-width` or a `max-width`
  against the width it is limited to.
- Keep a `<label>` around a checkbox or another control in its line.
- Place a control with `position: absolute` from the box around its line, and
  leave out one a page hides with `opacity: 0`, an offset off the page or a size
  of a pixel. One at `left: -9999px` refused the whole document. A checkbox or
  radio button hidden for a mark drawn with an empty `::before` or `::after`
  prints in the mark's place.
- End the line at a `<br>` beside an image, a control or an inline block, which
  was dropped.
- Print an HTML image without a width at its natural size, a CSS pixel for each
  of its pixels. It was a third larger in a line and as wide as its container as
  a block. One wider than the page now shrinks the page or passes its edge, as
  in Chromium; one taller than the page is still shrunk to fit on it.
- Cut a form field that passes an edge of the page, like the content around it,
  instead of refusing the document. A signature field there still does.
- Print a control with `vertical-align: middle` in the middle of its line. It
  refused the whole document.
- Apply `text-align: center` and `right` to a line with an image, a control or
  an inline block, which stayed at the left.
- Keep a line of text and controls that fits its table cell on one line.
- Line up the columns of a table whose cells state widths and have different
  padding or borders. The width of a `<col>` is the whole column's.
- With `onMissingResource` set to `"browser"` or `"omit"`, treat an image that
  cannot be read as a missing one instead of refusing the document.
- Warn about a form control in a footnote or an endnote, which is not drawn.

## 0.2.5

### Fixed

- Preserve cell columns across table row fragments and keep an avoided row
  together in smart pagination when it fits on the next page. Report changes
  in a fragmented row’s cell geometry as a layout error.
- Apply the editing-host break-word presentational hint below author CSS,
  including the word-wrap alias and textarea wrapping and font defaults.
- Round intrinsic text widths to layout-unit precision to prevent shrink-to-fit
  containers from wrapping their own measured content.
- Keep SVG intrinsic proportions when one dimension is set; preserve viewBox
  alignment in differently shaped raster or vector placements.
- Parse legacy percentage dimension values, including image and horizontal-rule
  sizes, below author CSS.
- Honor the configured native HTTP request limit without a separate 4 MiB cap.
  Keep fetched assets under a separate resource budget and pass their compressed
  data to the worker outside the request JSON.
- Count repeated image pixels once per file digest and include budget values
  in image and native request-size refusals.
- Reuse prepared images within a document even when they exceed the global
  image cache's entry limit.
- Accept explicitly attached images alongside registered or fetched resources.
  Reject combined binary attachment counts beyond the worker limit before
  dispatch instead of stopping the renderer.

## 0.2.4

### Added

- Print HTML or React components and edit existing PDFs with a single
  browser package. Install the `pressjet-wasm-browser-0.2.4.tgz` release
  asset with npm. The printer loads extra code, fonts and hyphenation
  dictionaries on demand. The editor loads on first use.
- Inspect existing PDFs, fill forms, apply stamps, assemble pages and
  optimize output in WebAssembly.

### Fixed

- Preserve complete static TrueType programs when embedding is permitted and
  subsetting is prohibited. Report the face and compressed size during checks.
- Honor tab stops in preserved whitespace and distinguish source sequences
  that share a TrueType glyph in PDF text extraction.
- Paint table backgrounds before cell text, report glyphs hidden by later
  opaque rectangles and size nested tables with automatic widths by content.
- Match print fallback sizing for missing images and avoid breaks inside
  wrapped tables where Chromium moves the group to the next page.

### Performance

- Cache failed downloads within a key scope, fetch independent assets in
  bounded groups and include resource hits in optional server timings.
- Share repeated styles and decoded web fonts within workers, bound expanded
  requests and release idle Linux workers after a quiet interval.

## 0.2.3

### Added

- Select `smart` (default) or `chromium` pagination per document. HTML
  rendering, checking and inspection share the selected mode.

### Fixed

- Keep headings and standalone labels with the start of their descriptions
  across page breaks, including inside rows with repeated table headers.
- Keep radio buttons circular and checkboxes square in rectangular layout
  boxes, including checked and unchecked fillable PDF fields.
- Resolve CSS font faces by family, style and weight before decoding.
  Unused faces no longer block printing. Selected fonts retain licensing checks.
- Prefer to keep short paragraphs of up to four lines together across
  page breaks. Respect custom widow and orphan limits.
- Honor break avoidance before a block without splitting a completed
  table to move its last row onto an approval page.
- Split page-leading keep chains at nested block boundaries. Collapsed
  tables ignore table padding and fixed columns account for cell borders.
- Honor more print selectors, hidden placeholders, empty editing hosts,
  hidden images and text styling in header and footer templates.
- Reuse remote connections within a document and skip unused linked CSS
  resources. Linux glibc workers release memory after large requests.

## 0.2.2

### Changed

- Native HTTP HTML requests print control values as page content by default.
  Send `"forms": "fillable"` to retain PDF widgets. Duplicate field names
  receive a suffix and a warning.

### Fixed

- Font admission ignores reserved OS/2 bit zero, names restricted faces and checks
  no-subsetting and bitmap-only restrictions on version 2 and newer tables.
- Collapsed HTML tables resolve competing table, row and cell borders once.
- Visible content in a block body with a percentage height continues past page one.
- HTML table body rows with `break-inside: avoid` can split when taller than a page.
  Page-leading keep chains can relax paragraph line limits before breaking the chain.

### Added

- Native HTML checks and renders accept browser print options, text header
  and footer templates, page ranges and missing-resource policies.
- Secret-key callers can register resources in memory and opt in to
  host-restricted HTTPS resolution. Fetching defaults to off.
- Web fonts, GIF, WebP and SVG image attachments are supported.
- HTML checks support a static Chromium compatibility report. Errors come
  first, and inactive print rules are grouped as information.
- A pinned Chromium gate compares raw HTTP output on 11 documents.
- Native `/v1/html` reports page errors in `X-PressJet-Layout`. Send
  `X-PressJet-Strict: true` to refuse PDFs with layout errors.

## 0.2.1

### Changed

- Server workers now reuse compressed streams and font subsets by default for eligible
  native requests. Set `PRESSJET_RENDER_MODE=legacy` and restart to disable reuse.
  Standard builds include compact font and HTML tables in both modes.
  The separate Linux reuse archive is retired.

## 0.2.0

This release adds an opt-in Linux x86-64 build and a dedicated-server validation
suite. The standard installers keep their existing rendering behavior.

### Added

- A dedicated-server benchmark runner compares musl, static GNU and an experimental
  static GNU worker with bounded reuse of compressed streams and font subsets.
- An optional Linux x86-64 archive in the GitHub release includes the experimental
  worker. Set `PRESSJET_EXPERIMENTAL_REUSE=true` to enable reuse. It defaults to off.
  Workers track recurring streams and font subsets independently and skip
  storing one-off outputs unless their fingerprints collide.
  The experimental binary uses compact font and HTML lookup tables to reduce
  private memory across server and worker processes.

### Changed

- Static glibc workers return free memory after large or spooled jobs.
- Updated the 0.1.1 performance comparisons, documentation and website with
  measurements and reproducible workloads.

## 0.1.1

A maintenance release: one TLS crypto library in every binary, and deployment manifests that let
the server keep large bodies on disk.

### Changed

- Outgoing TLS (time-stamp authorities, OCSP and CRL fetches, cloud KMS, S3 storage, webhooks,
  single sign-on, certificate providers, billing and SMTP) uses rustls with the aws-lc-rs crypto
  provider only, as rustls, ureq and lettre do by default. It replaces ring, offers hybrid
  post-quantum key exchange (X25519MLKEM768) where the server supports it, and leaves the binaries
  with one cryptographic library. cargo-deny refuses a dependency that brings ring or OpenSSL back.

### Fixed

- The Compose, Kubernetes and Helm manifests give the server a writable `/tmp` on disk (an
  `emptyDir` of 2 GiB in Kubernetes, `tmp.sizeLimit` in the chart). With their read-only root file
  system, 0.1.0 kept large request bodies and answers in memory instead of spooling them. Helm
  chart 0.1.6.
- The Helm test pod no longer carries the server's selector labels, so the Service does not route
  to it and the network policy does not block its health request. The chart's test passed or
  failed depending on how quickly the cluster applied the policy.

## 0.1.0

PressJet leaves beta. The document format, the HTTP API, the CLI and the SDKs released as
0.1.0 are the first stable release; HTML prints as Chromium prints it across the layouts the
fidelity corpus covers, and native documents keep their bytes.

### Added

- The new document property `splitMinHeight` counts a view's `minHeight` once over the pages it
  spans, as Chromium counts `min-height`: the part after a page break keeps only what the parts
  before it left. The HTML compiler sets it, so a grid with a least height that runs onto more
  pages no longer stretches its rows on the next page. In quirks mode a grid `body` is now at
  least as tall as the page area, so its rows stretch to fill the first page, as in Chromium.
  Documents that do not set it render as before.
- A cell of an `autoTableColumns` view may state a width for its column with the new
  `columnWidth` property (points), as an HTML cell's `width`: columns without one take the room
  left over and give it up first, and content that cannot be narrower widens it. The HTML
  compiler now sends tables whose stated cell widths are in points or pixels through the
  automatic table layout, so their columns are as wide as in Chromium. Documents that do not
  set it render as before.

- Lines are as tall as Chromium makes them: through the new document property
  `lineMetrics: "pixel"`, which the HTML compiler sets, each font's ascent, descent and line gap
  are rounded to whole CSS pixels before they set a line's height and where its text sits.
  Native documents keep the fonts' own metrics (`"font"`, the default) and render as before.
- The margins of an HTML block collapse with those of its first and last child, as in Chromium:
  content that starts with a paragraph or heading starts 6 pt higher, where the `8px` margin of
  `body` was added to it, and nested blocks no longer add up their margins. Documents whose
  `body` has no margin, and whose blocks have padding or borders, keep their layout. Native
  documents render as before.
- HTML sits on the same CSS pixels as in Chromium. The corner of a page's content goes to the
  nearest pixel and its width and height are rounded up, so content can be up to 1 pt wider;
  borders, outlines and column rules are a whole number of pixels wide, at least one (`0.5pt` and
  `1pt` are both drawn `0.75pt` wide); and with `lineMetrics: "pixel"` half the leading of a line
  is rounded down to a pixel. In a 50-page lease, 27,736 words are where Chromium puts them,
  instead of 7,123. Native documents with the default `"font"` render as before.
- HTML text breaks after a hyphen between a letter or digit and a digit, as in `E-302` or
  `12-34`, as Chromium does; `lineMetrics: "pixel"` allows the break. Native documents with
  the default `"font"` keep such a number whole.
- HTML tables have Chromium's column widths: through the new view property
  `autoTableColumns`, which the HTML compiler sets for a `table-layout: auto` table without
  column widths, each column is measured at its narrowest and widest content and shares the
  table's width as Chromium's automatic table layout shares it. A table without a width is as
  wide as its content up to its room, and a word wider than the table overflows it instead of
  being cut. Native documents without the property render as before.
- The columns of an HTML table with `rowspan` line up from row to row, at Chromium's widths: each
  group of rows that a span joins made its own columns as wide as its own longest word. With
  `autoTableColumns` on the table, its `tableColumns` groups take weighted columns from the
  content of the whole table. Such a table floats, and sits in a flex container, as wide as its
  content. A table that states `width: auto` no longer runs past the page. A form control whose
  width is a percentage gives its column the width of a control without one.
- HTML tables break across pages as Chromium breaks them: `<tfoot>` rows repeat under the last
  row on every page, through the new view property `repeatAtFoot`, which leaves room for them
  at each page break; and a `<thead>` is no longer left alone at the foot of a page, the first
  body row stays with it. Native documents without the property render as before.
- Native CSS grids: `display: "grid"` lays a view's children out on the tracks of the new styles
  `gridTemplateColumns` and `gridTemplateRows` (points, percentages, `fr`, `auto`,
  `min-content`, `max-content`, `minmax()`, `fit-content()`), with `gridAutoColumns`,
  `gridAutoRows`, `gridAutoFlow` (`row`, `column`, `row dense`, `column dense`) and an item's
  `gridColumn` and `gridRow`, by Chromium's grid algorithm. A `1fr` track is never narrower
  than its longest word. A grid taller than the page breaks between its rows, keeping its
  columns' widths on every page, and a forced break on an item starts its row on a new page; a
  grid holds at most 256 tracks on each axis and 4096 items. The new style `aspectRatio` gives
  a box the side it does not set. Native documents without them render as before.
- HTML grids are laid out by the native grid: the compiler writes `grid-template-*`,
  `grid-template-areas`, `grid-auto-*`, `grid-auto-flow`, gaps and each item's `grid-row`,
  `grid-column` and `grid-area` (numbered lines, spans and area names) as the native styles, and
  `aspect-ratio` as `aspectRatio`. A grid with `subgrid`, `masonry`, named lines or
  `repeat(auto-fill | auto-fit, …)` keeps the former rows of column tracks and is reported as
  `html-grid-fallback`.
- Native floats: the new styles `float` (`left`, `right`) and `clear` (`left`, `right`, `both`)
  place a box in block flow as a CSS 2 float, beside the earlier floats of its side or below
  them, as wide as its content when it sets no width; and `display: "flow-root"` makes a view
  block flow that holds its floats and sits beside the floats around it. A float whose parent
  is a flex or grid container is ignored and reported as `ignored_value`. Text in the block
  formatting context of floats, at any depth, wraps around every float written before it, line
  by line: a line is as wide as the room the floats leave over its whole height, and a word that
  does not fit beside a float moves below it. A page with floats is laid out again until no line
  moves, at most 8 times; a page that has not settled by then keeps its last pass and is
  reported as the new warning `unsettled_floats`. A float never splits across pages: one that
  does not fit moves to the next page with the lines beside it, and the part of a paragraph a
  page break moves on from beside a float takes the full width there. Floats are painted over the
  backgrounds and borders of the blocks beside them, as CSS paints them. A block formatting
  context holds at most 1000 floats; a document with more is refused. Native documents without
  floats render as before, and the text property `floatExclusion` renders as it did.
- HTML floats are native floats: `float: left | right` in block flow compiles to the `float`
  style and `clear` to `clear`, and `display: flow-root` or an `overflow` other than `visible`
  or `clip` compiles to `display: "flow-root"`, so text wraps around any number of floats on
  both sides, as Chromium lays it out. A clearfix holds its floats of the side it clears. Past
  1000 floats in one block formatting context, the floats that follow stay where they are written
  and are reported as `ignored_css`. A float in a flex or grid
  container, a table cell or a list item, or written after text in its paragraph, is still laid
  out where it is and reported as `ignored_css`. The compiler's three special cases (two opposing
  floats as a row, a sized float beside the next paragraph through `floatExclusion`, a right
  float beside an image in a fixed box) are gone. HTML without floats compiles as before.
- Multi-column layout in native documents: the new view property `columns` (`count` from 1
  to 32, a minimum column `width`, `gap`, a `rule` written as a border and `fill`) sets the
  number and width of a view's columns as CSS multi-column layout does, and the block property
  `columnSpan: "all"` marks a block that spans them. Nested `columns` are refused.
  Columns taller than the room left on a page go on on the next one, and a block kept whole that
  only a column of the next page can hold waits for it. What follows the columns waits for them
  to end, but the cells beside them in a row or a grid, and absolute boxes with an offset, do not.
  Balanced columns keep the `orphans` of their
  texts, and `widows` gives way to them between columns, as in Chromium. `break: true` inside them
  starts the next column, where the top margin of the block is kept, and the new `break: "page"`
  starts a new page; elsewhere it is the same as `true`. The boxes divided between columns and the
  rows repeated in each count toward the document's node limit. In a page with columns in its flow,
  an absolute box placed below the foot of the page goes on to the page its offset falls on, as in
  Chromium. Native documents without the property render as before, except for the rows of texts
  under Fixed.
- HTML multi-column layout: `column-count`, `column-width`, `columns`, `column-gap`,
  `column-rule`, `column-fill` and `column-span: all`, with their `-webkit-` names, compile to
  the native columns, and `break-before`, `break-after` and `break-inside` take `column` and
  `avoid-column`. A page break inside columns does nothing, as in Chromium, and is reported as
  `html-multicol-page-break`; before a `column-span: all` block it starts a new page. Columns
  inside columns are laid out as one column and reported as `html-multicol-nested`; a
  `column-span: all` block that is not a direct child of the columns stays in its column and is
  reported as `html-multicol-span-nested`. A fixed or absolute box in columns is placed outside
  them, against the box that has them; one whose place depends on the text around it stays in its
  column, or a fixed one at their left edge, and is reported as `html-multicol-position`. A text
  field, a text area or a list is at most as wide as its column, in a table, a grid or a float too.
  A `page` name on a block that spans the columns starts that page. A `column-rule` on a grid or a
  flex box is reported as `ignored_css`. Before, these properties were ignored. HTML without
  columns compiles as before.
- A span of text inside a text can be raised or lowered off the baseline of its line with the
  new `baselineShift` style property (points or a length; negative lowers it), and the line grows
  to hold it. The HTML compiler sets it for `vertical-align: sub`, `super`, a length or a
  percentage on inline text, so `<sub>` and `<sup>` sit where Chromium puts them, in Chromium's
  smaller font size (`font-size: smaller`, as `small` and `big` now are too). Documents that do
  not set it render as before.
- Borders may be `double`, `groove`, `ridge`, `inset` or `outset` (`borderStyle` and the side
  longhands and shorthands), shaded lighter and darker than their color as Chromium shades them.
  The HTML compiler now passes these styles through, where it drew them solid: a `fieldset`'s
  default border is grooved, as in Chromium, and a `3px double` rule under a total is two lines.
- A field's `appearance` takes `borderRadius`, which rounds its corners (half the field or more
  draws a circle), and `accentColor`, in which a checked checkbox is filled, with a white check
  mark, and a checked radio button's ring and dot are drawn. The HTML compiler sets them as
  Chromium draws its controls: a round radio button, a checkbox with rounded corners, checked in
  Chromium's blue or the `accent-color` CSS sets. Fields that do not set them draw as before.

### Changed

- Layout reads a node's properties faster: a 6,600-line invoice takes 5.4 % fewer processor
  instructions than before the change, with the same PDF bytes.
- The HTML compiler looks up styles, selectors and elements faster: its maps hash with foldhash
  instead of the standard library's SipHash. A 500-item HTML invoice takes 14 % fewer processor
  instructions, a one-item one 5 % fewer, with the same PDF bytes.
- `keepWithNext` on a `fixed` row now keeps the row with the first row that flows after it: a
  page that would hold only such rows (a table's header) moves the table on, as Chromium moves a
  `<thead>` with its first body row. Before, `keepWithNext` on a `fixed` row had no effect.
- Documents with many photos no longer take memory in proportion to their photos. A
  `/v1/generate` body of at least `PRESSJET_SPOOL_BYTES` (1 MiB) is written to a file in
  `PRESSJET_SPOOL_DIR` as it arrives; the worker reads it in place, decodes each JPEG only while
  writing it into the PDF, and writes the PDF straight back. 500 pages with a
  photo each take about 11 MiB of private memory instead of about 500 MiB, and half the CPU.
- JPEGs a PDF can carry unchanged (8-bit gray or RGB) are written into the finished PDF once,
  instead of being copied by the PDF writer; inline images are decoded one at a time and their
  base64 text released at once; identical images are kept once.
- Workers return large freed blocks to the system after their first large job, and the HTTP
  process does so from the start.
- Redaction and PNG output draw PDFs with hayro 0.10, which paints gradient meshes differently. The
  limit on a redaction's drawing work follows it, so redaction now also refuses a PDF that draws a
  CMYK triangle mesh inside a tiling pattern.

### Fixed

- An HTML radio group renders as Chromium prints it where it was refused: buttons without a
  `value`, or with the same one, each get an option of their own; a `value` with spaces or other
  characters an option cannot hold is spelled with letters, digits, `-` and `_`; and of two
  checked buttons the last is the checked one.
- HTML form controls draw Chromium's own one-pixel `#767676` border, or the border the author
  gives them (`border: none` drawing none), where they drew a black 1 pt box. A field filled
  later (`import_form_values`) sets its text as when it was made: the widget keeps its line
  height, baseline and padding, which the appearance made again had lost. Native fields that do
  not set them keep the same bytes.
- An `autoTableColumns` table is as wide as its columns' widest content together, as in
  Chromium, where it has room: a table whose widest cells sit in different rows no longer wraps
  them. A cell over several columns widens those columns where its content needs more room, so
  the columns of every row line up. Columns give up room in proportion to their slack, however
  much padding their cells have.
- `fontFamily: "DejaVu Sans"` uses the DejaVu Sans the engine embeds for symbols when no font of
  that name is installed or sent, as a browser with that font draws it; it fell back to the
  default sans-serif face before.
- HTML: white space at the start or end of a line of inline-blocks or images no longer adds a
  space's margin before the first box or after the last one, as CSS collapses it; a block that
  sets only `direction: rtl` aligns its text to the right, as `text-align: start` does in
  Chromium.
- HTML lines of text beside inline images and inline-blocks line up as in Chromium: on the
  baselines of their texts, a `vertical-align: middle` box centred half the x-height above the
  baseline, a `top` box at the top of the line, and the space beside a box as wide as a space of
  the text's font. A badge with padding, a middle-aligned icon and a top-aligned image moved the
  text beside them by up to 13 pt. In the native format, `alignSelf: "baseline"` on a text now
  lines it up on its first line's baseline, and the new `inlineMiddle` places a text, image or
  svg as `vertical-align: middle` does.
- HTML form controls print as in Chromium. A `fieldset` draws its `legend` on its top border,
  with its margins, padding and border; its content sat 13 pt to the left and the lines after it
  11 pt too high. A control in a line sits on its baseline (a text input's text on the line's,
  a checkbox's bottom, a text area's bottom with the room below the baseline under it), where
  lines with a control were up to 4 pt off. Checkboxes and radio buttons are 13 px with
  Chromium's margins, a list box shows four options of 17 px as wide as its widest, and a
  textarea leaves room for its scroll bar. The text in a control is placed as Chromium places it,
  and a textarea's is in Courier, as Chromium's monospace: its words were up to 10 pt apart.
- A native `field` on the baseline (`alignSelf: "baseline"`) has its baseline where Chromium puts
  a control's. Its `appearance` takes `fontFamily` (`Helvetica` or `Courier`), `paddingLeft`,
  and `lineHeight` with `baseline` and `paddingTop`, which set its text as lines of that height;
  fields without them draw as before. A field may be as small as 8 points, down from 12.
- HTML columns are balanced as Chromium balances them, each an even share of the content with
  the margins at its ends when it fits, through the new document property `evenColumnShare`,
  which the HTML compiler sets: what followed balanced columns sat up to 4 pt too high.
- A line of an HTML wrapping flex row that a page break moves to the next page starts as far
  down it as Chromium starts it, and the lines after it follow it as in Chromium. Only with
  `splitFlexMargins`, which the HTML compiler sets.
- The `width` of an HTML table holds its borders, as Chromium's tables are
  `box-sizing: border-box`: a nested table with a border was 2 px wider than in a browser.
- A text with a set height that a page break divides takes all the room to the break on its
  first page, as a view already did, and only the rest of its height goes on: before, the
  next page got its height less only the lines that stayed, and everything after it came up
  to its height too low. With `splitMinHeight`, which the HTML compiler sets, a text's
  `minHeight` is used up over the pages in the same way. In HTML, a fixed-height block cut by a
  page break now continues on the next page as in Chromium.

- HTML lengths in units of the viewport (`vh`, `vw`, `vmin`, `vmax`) are of the page area, as
  in Chromium, where they were left out: a `min-height: 100vh` page with a footer pushed to its
  foot now prints that way, and on a second page when the body's margins make it taller.
- An item of a long flex column after a page break is no higher than Chromium puts it: the
  margins the item before it lost at the break no longer pull it up. A footer under a long
  `main` sat up to 9 pt too high. Only with `splitFlexMargins`, which the HTML compiler sets.

- A long HTML flex column breaks across pages where Chromium breaks it. Its items are no
  shorter than their content (`min-height: auto`, now `minHeight: "auto"` in the native
  format), the part of the column on a page no longer shrinks them to fit it, and a margin at
  a page break is split, as Chromium splits it, through the new document property
  `splitFlexMargins`, which the HTML compiler sets. Native documents that do not set
  `minHeight: "auto"` or `splitFlexMargins` render as before.

- A grid item that a page break moves to the next page keeps its top margin, and so does what
  is inside it, as in Chromium: everything after the first break in a long grid sat one margin
  higher than in a browser. Blocks in a column still lose the margin at an unforced break.

- HTML columns with `column-fill: auto` and only a `max-height` put all their content in the
  first column, as Chromium does, instead of balancing it; the margin at the end of the column
  is left out. A `min-` or `max-` width or height is of the content box unless `box-sizing:
  border-box`, as a `width` or `height` already was.

- HTML layouts that Chromium prints differently from the common case now print as it does:
  - A float taller than a page is cut across pages and goes on at the top of the next, instead
    of being refused as `outside_page`. In the native format, a view or text float that is
    taller than a page or than the room under a repeated header is cut too.
  - The old table attributes `border`, `cellpadding`, `cellspacing`, `width`, `height`,
    `bgcolor`, `align` and `valign` are read, with Chromium's grey outset and inset borders.
  - A `table-layout: fixed` table takes its widths from `col` elements and its first row and
    shares the rest equally.
  - Inline form controls sit in their line of text at Chromium's default sizes, instead of a
    180 pt box on a line of its own.
  - Empty blocks and empty generated boxes let margins collapse through them; a margin or
    padding on `html` is kept; quirks mode drops the default margin through list items and
    with a body `overflow`, and keeps it in a flex or grid body.
  - A percentage top or bottom margin collapses with those around it where the width it is a
    share of follows from the page's.
  - An `inline-block` with a top or bottom margin is a box on the baseline of its text, instead
    of a span that dropped the margin; its bottom margin hangs below the line.
  - A cell's stated width is the least of its column, so a nested table with a set width widens
    the column instead of passing over the next one.
- The default page margin of HTML without an `@page` margin is 28 pt, Chromium's 1 cm in whole
  points, instead of 28.8 pt.
- `pressjet render` says why it refuses a document when the reason is not among the layout
  report's findings, such as a form field outside the page next to an `outside_page` error.
  Before, it printed the findings alone.
- In the inspection report, a page break inside columns names the block that moves on, not the
  columns twice.
- HTML-to-PDF follows Chromium in more layouts. Form controls with a percentage width or height
  take a share of their container instead of failing the render. Number, date and time inputs
  become text fields, and other unprintable inputs are reported. Inline children of flex and grid
  containers become items of their own. `auto` grid tracks take their content width beside `fr`
  tracks. Wrapped text in a padded table cell keeps its row tall enough to hold it.
- Pagination adds no blank page before the continuation of a section that starts on a right-hand
  page, and no page holding only a table's repeated header when its last row ends at the bottom
  of a page.
- A row whose cells are texts of different lengths is cut across pages through every cell. A
  text with no lines left, or an empty one, beside a longer text no longer stops the cut, which
  refused the document with "PDF page budget exceeded" or left the longer text out until the
  others had ended, after a gap or an empty page; and a forced break in a cell beside one falls
  once. Some native rows that did render change: their text moves up to the page where it fits,
  and an empty text cell keeps its place in its row. Where a long text beside it has neither
  `width` nor `flex`, the text takes the room it asks for, and the cells beside it may become very
  narrow or pass the edge of the page: give each cell of such a row a `width`, or `flex: 1` to
  share the row.
- A native footnote call without `footnoteBlock` stays inline with its text, and an `svg` node
  without a `src` string is refused with `invalid_document`.
- In HTML without a doctype, a box that makes a formatting context of its own (columns,
  `column-span: all`, or an `overflow-x` or `overflow-y` that hides or scrolls) keeps the default
  margins of its first and last children when it comes first or last in the body or in a table
  cell, as in Chromium. `display: flow-root` and `overflow: hidden` did already.
- `check.schema.json`, the table of diagnostics and the code lists of the SDKs name every code the
  HTML compiler reports. They lacked `html-table-grid`, `html-grid-fallback`, the codes of
  columns, `unsupported_generated_content`, `unsupported_footnote`,
  `duplicate_generated_destination` and `hidden_generated_destination`.
- Footnote calls and generated text such as `target-counter()` take the document language, so
  `hyphens: auto` no longer reports them as having none.
- Inline-block elements with a size, padding, border or background are drawn as boxes in their
  line instead of plain text. Elements with the `hidden` attribute are not printed. A `<tfoot>`
  written before the body is drawn after it. The `type` attribute of `ol`, `ul` and `li` sets
  the marker.
- `grid-column` spans (`span 2`, `1 / -1`) and flex `order` are laid out, and a grid's last row
  keeps its empty tracks instead of stretching its items. `:not()` takes structural
  pseudo-classes such as `:last-child`, and `:is()` and `:where()` lists of compound selectors
  apply.
- `font-family: Times`, `Times New Roman`, `Arial` and `Courier New` use the standard families
  instead of refusing the document. A form control under 12 points is drawn at 12 points instead
  of failing the render. A damaged embedded image is named
  in the error instead of "The PDF could not be written".
- A table with rowspan or colspan keeps each column at least as wide as its longest word, and
  pagination counts a text's top padding, splits a set height between its pages, and keeps a
  box that ends in only its bottom border with its content.
- Text with `visibility: hidden` or no opacity is left out of the page, so it cannot be copied or
  found, and a visible child of a hidden element is drawn. Controls without a name print as
  fields, named by their `id`. Date, time, month and week inputs show their value as Chromium
  does. Cells that span rows are no longer reported as overflowing their row.
- `text-indent`, `aspect-ratio`, `grid-template-rows` in lengths and `:empty` are read. The
  wrapping values the engine follows (`overflow-wrap: break-word` and `anywhere`,
  `word-break: normal`) and `grid-auto-flow: row` are no longer reported as ignored.
- A word too long for its line stays whole and overflows its box, as in Chromium, and
  `white-space: nowrap` text stays on one line; `overflow-wrap: break-word` or `anywhere` still
  breaks it. The native style takes this as `overflowWrap` (the native default still breaks).
  `nowrap` text keeps plain spaces, so copied text matches Chromium's, through the new native
  `whiteSpace` style.
  A slash before a letter, as in a path or URL, is no longer a place to break a line.
- Content wider than the page shrinks the whole document to fit, as Chromium prints it (one
  scale, no smaller than two thirds; page size, margins and `@page` margin boxes stay), through
  the new document property `shrinkToFit`, which the HTML compiler sets, and the view property
  `pageMargin`.
- `:has()`, `::marker`, `::first-letter` and `::first-line` are read, as Chromium sets them; the
  engine breaks and draws a text's first line in its own style (native `firstLine`). A no-break
  space at the end of a line keeps its width, as CSS keeps it, so list markers sit where
  Chromium puts them.
- `word-spacing`, `word-break: break-all` and `keep-all`, `text-indent` in percentages and
  hanging negative values, and `z-index` on positioned boxes are read, through the new native
  styles `wordSpacing`, `wordBreak`, `textIndent` and `zIndex`.
- Without a doctype, the body and table cells drop their default edge margins, as in Chromium's
  quirks mode; `text-align: start` and `end` follow the writing direction. Empty date and time
  controls print Chromium's mask and empty controls their `placeholder`, through the new field
  properties `placeholder` and `placeholderColor`, without becoming the field's value.
- An `auto` grid column lines up across rows and pages, as wide as its widest content, as
  Chromium sizes it, through the new native `sharedColumns` and `sharedColumn` properties.
- A form field with `break-before: left`, `right`, `recto` or `verso` no longer refuses the
  document.
- An invalid `gap` or `column-gap` (a bare number, an unknown unit, a negative length) is ignored,
  as in browsers, and an earlier valid one stands.

### Security

- Updated `lettre` to 0.11.26 (RUSTSEC-2026-0665 to RUSTSEC-2026-0669) and `p521` to 0.14.1
  (RUSTSEC-2026-0662). PressJet was not exposed: signing emails have a short body and fixed
  headers, and PressJet signs only SHA-256, SHA-384 or SHA-512 digests with P-521 keys, which the
  key leak does not reach, so its use of a key is no reason to rotate it. Signing emails now refuse
  a recipient address whose bracketed domain is not an IP address, such as `name@[example.com]`.

## 0.1.0-beta.12

### Added

- HTML-to-PDF supports running headings from `string-set`, same-page footnotes and
  page references with `target-counter()`. It also supports running elements, named pages,
  scoped counters, endnotes and lists of figure and table captions.
- The paged-media Playground includes an editable field guide and opens local HTML files.
  The `pressjet-pdf` skill explains how to author and verify running headings, footnotes
  and page references.

### Fixed

- The TypeScript, Python and PHP SDKs accept the new native document properties for paged media.
- Updated Serde to 1.0.230 after 1.0.229 was withdrawn.

## 0.1.0-beta.11

### Added

- The PressJet Agent Skill includes on-demand workflow guides and a working invoice template.
  Releases bundle it with the native installer, Claude Code plugin and npm SDK, and publish a
  standalone ZIP for each skill. Node projects can link the installed guide with `npx skills sync`.
- On first use, the PDF skill can locate a local PressJet CLI or ask to fetch a pinned
  release with npx and continue rendering in the same task.
- The PDF skill can summarize CSV, TSV, JSONL, Excel and Parquet data. Save a report recipe
  to repeat a close with validated inputs, exact sales and margin calculations, charts and a
  PDF checked against the calculated totals. Statistical tests and advanced readers are optional.
- Operators can schedule reports and expose approved reports through a project-scoped analytics
  MCP server. Project builds validate cache integrity and support cancellation and retention.
- `POST /v1/generate/jobs` queues native JSON documents with the existing durable jobs API.
  Upgrade all workers before submitting native jobs.
- The web playground updates its PDF preview as you edit. The packet builder has a more compact layout.

### Fixed

- HTML table cells keep their longest word visible during minimum-width measurement.

## 0.1.0-beta.10

### Changed

- The documentation site publishes this changelog at `/docs/changelog/`, and the site's
  Changelog links open it instead of GitHub.
- The signing modes have one name each: **PressJet Sign** (the signing server with sender and
  signer pages), the **Signing API** (agreements stored in your own database) and **PressJet
  Cloud** (the self-hosted e-signature platform). Every shipped feature is labelled Beta, like the rest of the product.
- The product name is written PressJet everywhere.
- The website adds a searchable template catalog with 31 starter templates and a quickstart for users and agents.

### Fixed

- `POST /v1/sign` uses `PRESSJET_TRUST_ANCHORS` to complete PAdES B-LT and B-LTA signatures with
  TSA chains that need a configured anchor, including DigiCert. With `PRESSJET_LOG_FAILURES=true`,
  completion failures log their cause and request ID.
- The render server drains unread uploads within a size and time limit when returning a `413`,
  `429` or `503`. An HTTP/1.1 client waiting for `100 Continue` can receive the final refusal before
  sending the body. Overload responses retain `Retry-After`.
- The website's sample HTML invoice has aligned totals and consistent spacing between rows.

### Security

- Updated `serde_json` to 1.0.157 to address RUSTSEC-2026-0649 and RUSTSEC-2026-0650.

## 0.1.0-beta.9

### Added

- PressJet Cloud, a self-hosted e-signature platform served by the signing server at
  `/cloud/v1` and described by `spec/cloud.openapi.yaml`: envelopes of up to 16 PDFs and 128
  recipients; signer, approver, witness, reader and copy roles; eleven field types placed on
  the page in the sender panel; reminders, deadlines, reassignment and delegation; email codes,
  private access codes and eID Easy identity checks; embedded signing with `postMessage` events;
  signed webhooks with a delivery log and an event stream; versioned envelope templates, CSV bulk
  send, public forms, conditional workflows and scheduled sending; teams with roles, OIDC single
  sign-on, Google and Microsoft sign-in and MFA; scoped integration keys; a tamper-evident audit
  chain with SIEM export, a completion certificate and a public verification page; individual
  certificates, CSC remote signing and eID Easy advanced and qualified signatures; branding,
  retention, legal hold and data export and erasure; plans and Stripe billing; and encrypted
  backups. [PressJet Cloud](docs/cloud.md)
- PressJet Sign runs signers in sequential or parallel stages (`signingStages`).
- Browser tools on pressjet.dev: the visual template builder, the packet builder (reorder,
  rotate, duplicate, extract and split pages) and the redaction tool.

- A horizontal scaling benchmark, `bench/scale/run.py`, with a Compose stack of PostgreSQL, MinIO,
  two `api` and N one-CPU `worker` processes. Run on 1, 2 and 4 workers with a 10,000-record batch
  and 2,000 single jobs, it lost and duplicated no document, including when a worker was killed in
  the middle, and measured 1.7 to 2.2 times the throughput of one worker at four on its host (2.6 to 2.7 with the
  object store's disk taken out); what limits it is in `docs/performance.md`.
- The local console can manage a tenancy server. With `PRESSJET_ADMIN_URL` and
  `PRESSJET_ADMIN_TOKEN_FILE` it lists and creates organizations and projects, issues and revokes
  keys (the secret is shown once and never kept), edits template revisions with a preview, reports
  usage per day, and lists saved documents and batch status, as a server-side proxy: the admin token
  never reaches the browser. Without them it keeps its SQLite mode unchanged.
- PostgreSQL tenancy. `PRESSJET_AUTH=postgres` with `PRESSJET_TENANCY_DATABASE_URL` and
  `PRESSJET_ADMIN_TOKEN_FILE` keeps organizations, projects, API keys (stored as SHA-256 hashes),
  plans, daily usage and stored template revisions in PostgreSQL, managed through the admin API
  under `/admin/v1` (token-only, never reachable with an API key). A project is the unit of
  isolation: a key sees only its project's templates, jobs, batches, documents and usage. Keys are
  cached for 5 seconds, so a revoked key and its render tickets stop on every replica within 5
  seconds. A plan limits an organization's monthly operations (`429 quota_exceeded` with `limit`,
  `used` and `resetsAt`), request size and number of templates; usage is counted in memory and
  written every second. Jobs and the records of batches count once, when they succeed. A template
  revision is validated when it is stored and is inactive until activated. Key-file and
  single-key authentication are unchanged. See `docs/guides/tenancy.md`.
- An artifact store for durable-job PDFs. `PRESSJET_ARTIFACT_STORE` chooses the table
  `pressjet_artifacts` in the jobs database (`postgres`, the default) or files under
  `PRESSJET_ARTIFACT_DIR` (`file`), one key per job, `<project>/<yyyy>/<mm>/<job id>.pdf`. A job
  is marked succeeded only after its PDF is stored, in the update that records its key, size and
  SHA-256; while the store is unreachable the job stays queued without spending attempts.
  `PRESSJET_ARTIFACT_RETENTION_DAYS` keeps PDFs seven days by default, as before; `0` keeps the
  PDFs and their jobs for ever. Each job's expiry is fixed when it succeeds, so a new value
  applies to later jobs only. Rows written before keep their PDF in the row for seven days, so no
  data migration is needed. See `docs/durable-jobs.md`.
- An S3-compatible artifact store, `PRESSJET_ARTIFACT_STORE=s3`, for AWS S3, MinIO and services
  with the same API, configured with `PRESSJET_S3_ENDPOINT`, `PRESSJET_S3_BUCKET`,
  `PRESSJET_S3_REGION`, `PRESSJET_S3_ACCESS_KEY_ID`, `PRESSJET_S3_SECRET_ACCESS_KEY_FILE` and
  `PRESSJET_S3_PATH_STYLE`. Requests are signed with AWS Signature Version 4 and the secret key is
  only read from a file. `PRESSJET_ARTIFACT_REDIRECT=true` answers an API-key download of a job's
  PDF with a `302` to a presigned URL valid for one hour. `deploy/storage.compose.yml` runs
  PressJet with PostgreSQL and MinIO.
- Saved documents. `"store": true` on `/v1/generate`, `/v1/html` and
  `/v1/templates/{id}/render` keeps the PDF in the artifact store and answers `201` with a
  document (`id`, `bytes`, `sha256`, `pages`, `url`, `createdAt`, `expiresAt` and the caller's
  `metadata`, at most 16 string keys of 64 characters with values of 256).
  `GET /v1/documents`, `GET`/`DELETE /v1/documents/{id}` and `GET /v1/documents/{id}/pdf` list,
  read, delete and download them, for the key's project only. Documents expire with
  `PRESSJET_ARTIFACT_RETENTION_DAYS`. Without the durable jobs database `store` answers
  `409 storage_unavailable`; requests without it are unchanged. The four SDKs add a
  `documents` group.
- Batch rendering. `POST /v1/templates/{id}/batch` renders one stored template for 1 to 10,000
  records and answers `202` with a batch; `GET /v1/batches/{id}` reports its state (`running`,
  `succeeded`, `partial` or `failed`), counts, the `index` and reason of each failed record, and its
  documents. Every record is a durable job, queued with the batch in one transaction, so a record
  that fails fails alone and a stopped server leaves the rest to be claimed again.
  `"output": "files"` keeps each record's PDF as a saved document; `"merged"` joins them in
  record order into one document with a bookmark for each record, once the last record has
  finished. The same `idempotencyKey` answers the same batch. The worker keeps up to 64 parsed
  templates, so a batch parses its template once per worker. Needs the durable jobs database;
  requests without it, and every other route, are unchanged. The four SDKs add a `batches` group.
- Charts. A native `chart` node draws bar, line, area, pie, donut and scatter charts as vectors and
  selectable text, with a legend, value labels, a value axis, stacked and horizontal bars, `alt`
  text and an optional invisible data table for tagged output. The TypeScript (`chart`, `<Chart>`),
  Go (`Chart`), PHP (`chart`) and Python (`chart`) SDKs build it, and an authoring template can
  bind a chart's `categories` and each series' `values` to fields of the data. See
  `docs/guides/charts.md`.
- Single-use render tickets and links. `"singleUse": true` spends a ticket on its first successful
  answer (`409 ticket_used` afterwards). The durable jobs database remembers spent tickets for every
  replica; `PRESSJET_TICKET_SINGLE_USE=memory` remembers them in a single replica. `"link": true`
  makes a ticket carry its body (4 KiB at most) and open as a plain URL,
  `GET /v1/tickets/{ticket}`, for an `<iframe>`, a link or a download, with an optional
  `filename`. A `job-pdf` ticket opens one durable job's PDF as
  `/v1/jobs/{id}/pdf?ticket=…`. The SDKs take the new fields, and TypeScript adds `ticketUrl`.
- Render tickets. A backend calls `POST /v1/tickets` with its secret key and gets a short-lived
  `pj_tk_` ticket. The ticket lets a browser render one operation (`generate`, `html`, `preview`,
  `check` or `template-render`) directly. It can also be limited to one template, one exact body
  and one origin, and expires in 5 minutes by default (1 hour at most). The PDF no longer has to
  pass through the backend, and a copied ticket opens nothing else. Tickets are stateless HMAC
  tokens under `PRESSJET_TICKET_KEYS` (`pressjet keys ticket`), checked by every replica, and
  revoked by disabling the issuing key. New codes: `ticket_expired`, `ticket_mismatch` and
  `tickets_not_configured`. The TypeScript, Python, Go and PHP SDKs add `createTicket`
  (`create_ticket`, `CreateTicket`), and TypeScript adds `renderWithTicket` for the page. See
  `docs/guides/render-tickets.md`.
- A Helm chart in `deploy/helm/pressjet` for Kubernetes 1.29 or later. Its values turn on API
  keys from a Secret (re-read without a restart), any server setting, durable jobs (PostgreSQL in
  the pod, or yours behind a loopback proxy sidecar), stored templates, fonts, signing, the
  reference HTML service as a sidecar, an ingress, autoscaling, a disruption budget, metrics with a
  `ServiceMonitor` and a network policy. It refuses at render time the combinations the server would
  refuse at start. CI lints it, renders every example and installs it in kind. `tickets.keys`
  sets `PRESSJET_TICKET_KEYS` for render tickets.
- Typography. Native styles `textWrap` (`wrap`, `pretty`, `balance`: optimal and balanced line
  breaking), `hyphens` (`manual`, `auto`: automatic hyphenation by the text's `lang`, with the
  document property `hyphenationExceptions` for words broken only where a `-` marks them),
  `fontFeatureSettings` and `fontVariantNumeric` (OpenType features such as tabular figures),
  `maxLines` and `textOverflow` (a line clamp with an ellipsis). `check` reports two new codes,
  `loose_line` (a justified line whose spaces each widen by more than twice their own advance) and
  `hyphens_without_language`. The TypeScript, Go, PHP and Python SDKs type the new properties and
  codes, take `hyphenationExceptions` and a `lang` on views and text, and build the new
  conformance fixture `spec/fixtures/typography.document.json`. A document that sets none of
  these properties renders the same bytes as before.
  HTML: `text-wrap`, `hyphens`, `font-feature-settings`, `font-variant-numeric`, `line-clamp`,
  `-webkit-line-clamp` and `text-overflow: ellipsis` (on a `white-space: nowrap` box that hides its
  overflow) are read and mapped to those native styles; `hyphens: none` also removes the soft
  hyphens from the element's text. They were reported as `ignored_css` before, so an HTML document
  that sets one changes its output (a paragraph with `hyphens: auto` and a `lang` now hyphenates,
  as a browser prints it). Values outside the supported set are still reported as `ignored_css`,
  now naming the declaration.
- Gradients, shadows and a wider SVG profile. Native styles `backgroundImage` (one CSS
  `linear-gradient()` or `radial-gradient()` with 2 to 16 stops, painted over `backgroundColor`
  inside the same rounded box) and `boxShadow` (up to 4 outer shadows in points with a blur from 0
  to 64, following the box's corner radii; `inset` is refused). Blurred shadows are mask images
  shared by every shadow of one size, with fewer pixels per point the wider the blur, within
  4,000,000 mask pixels per document: a new mask past that budget is made at a lower resolution,
  a blurred shadow past it even then is left out, the document still renders, and `check` reports
  the shadows left out once per document, at the first, with the new warning code `shadow_budget`
  and their `count`. The `svg` node now draws `use` and `symbol`, `clipPath`, linear and
  radial gradients (`spreadMethod="pad"`), `style` sheets of simple selectors, and `text` and
  `tspan` set as selectable text with the document's fonts; the rest stays outside the profile.
  HTML: `background-image`, the image of the `background` shorthand and `box-shadow` are mapped
  to those native styles (lengths in points), and an inline SVG with `text` becomes a native `svg`
  node with selectable text instead of being refused. They were reported as `ignored_css` before,
  so an HTML document that sets a gradient or a shadow changes its output, as a browser prints it.
  The TypeScript, Go, PHP and Python SDKs type `backgroundImage`, `boxShadow` and `shadow_budget`,
  add an `svg` builder (`Svg` in JSX), and build the new conformance fixture
  `spec/fixtures/paint.document.json`. A native document that sets neither style and whose SVGs
  use only the earlier profile (shapes, paths and groups with solid paints) renders the same bytes
  as before; SVG references outside the artwork are still ignored rather than refused. New SVG
  refusals, all for features the earlier profile refused outright: a `use` that refers to itself
  or to an element that contains it; more than 2,000 elements or 32 levels once `use` copies are
  expanded (`SVG element budget exceeded`, and `… for the document` past 1,000,000 units shared by
  a document's SVGs); style sheets with at-rules, comments or elements inside `style`, selectors
  other than one type, class or id selector, `*` or a comma list of them, values holding `{`, `}`,
  `;`, `!`, `\` or a comment, more than 16 KB of sheets, or past the style work budget (`SVG style
  budget exceeded`, per SVG and for the document); a `clip-path` on anything inside a `clipPath`;
  attributes in the SVG, XLink or XML namespaces other than `xlink:href`, `xml:space` and
  `xml:lang` in an SVG that uses the new elements; gradients with more than 64 stops, or spread
  with `reflect` or `repeat` (PDF/A forbids the functions they need); text on a path, stroked or
  gradient-filled text, per-character positions, `textLength`, letter and word spacing, baseline
  shifts, decorations, vertical writing, effects on text, text inside a `clipPath` or a `use`
  copy (`Unsupported SVG text feature`), more than 4 KB of text (`SVG text budget exceeded`), and
  a clip path in object bounding box units around text. Masks, patterns, filters, markers, raster images, scripts and
  foreign content stay refused.
- Release binaries for macOS 12 and later on Apple silicon (`aarch64-apple-darwin`) and Intel
  (`x86_64-apple-darwin`). CI builds and smoke-tests both on every pull request.
- macOS packages for the SDKs: npm `pressjet-darwin-arm64` and `pressjet-darwin-x64`, which
  `pressjet` lists as optional dependencies and finds on macOS, and Python wheels tagged
  `macosx_12_0_arm64` and `macosx_12_0_x86_64` that install the `pressjet` command. CI installs
  both from local packages on each macOS architecture. On macOS, workers run without the
  `PRESSJET_WORKER_HEAP_MB` cap, which the system's allocator reservation would trip at startup.
- `https://pressjet.dev/install.sh` installs `pressjet` on Linux and macOS without sudo, checks
  the release's SHA-256, and adds the MCP server and the `pressjet-pdf` skill to Claude Code,
  Codex and Cursor when they are installed. `https://pressjet.dev/get-started.md` is the setup
  playbook a coding agent follows.
- `pressjet inspect`, `pressjet dev`'s inspection route and the WASM `inspect` option report the
  box tree, page-break reasons, phase timings and fonts of a render. `inspectionPointer`, in
  `@pressjet/wasm` and `pressjet`, spells the JSON Pointer of a node the report names.
- `pressjet-pades`, the PDF signature core: PAdES B-B, B-T, B-LT and B-LTA (ETSI EN 319 142-1),
  CMS built with the RustCrypto ASN.1 crates, RSA PKCS#1 v1.5 and RSA-PSS (2048 to 8192 bits),
  ECDSA on P-256, P-384 and P-521, SHA-256/384/512, an `AlgorithmPolicy` that refuses SHA-1, MD5
  and small keys, RFC 3161 time-stamps, OCSP and CRL checks, certificate path validation, the
  Document Security Store, document time-stamps and their renewal, DocMDP (P=1, 2, 3), FieldMDP
  locks, visible signatures, external signing (`prepare_signature`, `cms::PendingCms`), signing
  providers for PKCS#12, PKCS#11 HSMs (feature `pkcs11`), AWS KMS, Azure Key Vault and Google
  Cloud KMS, a validator that reports PASSED, FAILED or INDETERMINATE per signature and detects
  signature wrapping, incremental saving and shadow attacks, and evidence primitives (hash-chained
  audit trail, sealed completion certificate, signed QR payload). See `docs/pdf-signatures.md`.
- `/v1/sign` takes `level`, `certify` 1-3, `field`, `visible`, `lock`, `digest`, `rsaPadding` and
  `location`. Levels above B-B use `PRESSJET_TSA_URL` (and `PRESSJET_TSA_AUTHORIZATION`,
  `PRESSJET_REVOCATION_HOSTS`); without a TSA they answer 501 `timestamp_authority_not_configured`.
- `/v1/validate-signatures` validates every signature of a PDF offline, against request trust
  anchors or `PRESSJET_TRUST_ANCHORS`.
- `/v1/encrypt` protects an unsigned PDF with AES-256 (V5, R6) passwords and permissions.
- The Python, TypeScript, Go and PHP SDKs send the new `/v1/sign` options (`level`, `certify`
  1-3, `field`, `visible`, `lock`, `digest`, `rsaPadding`, `location`) and add
  `validate_signatures` / `validateSignatures` / `ValidateSignatures` and `encrypt` / `Encrypt`.
- `pressjet-pades` builds for `wasm32-unknown-unknown`, using the Web Crypto API for randomness.
- `pressjet signatures validate` and `pressjet signatures extend` (time-stamp, add validation data
  and renew archival time-stamps without a key).
- CI job "PAdES interoperability, HSM and robustness": pyHanko (including offline AdES LTA
  validation) and pdfsig over every level, SoftHSM2, and mutation tests; cargo-fuzz targets in
  `crates/pressjet-pades/fuzz`.
- Deploy the PDF API or the PDF API with a temporary signing demo to Vercel.
- Add native SVG artwork using basic vector shapes, paths and solid paints.
- Wrap the next ordinary HTML paragraph around one explicitly sized left or right float.
- Render supported react-pdf components directly with `@pressjet/wasm/react-pdf`.
- Record the signer IP address and reported browser in acceptance receipts and signed evidence.
- Support up to 32 ordered signers, with multiple visible signature and initials boxes per signer.
- `/v1/verify` takes `keyScope` (and `pressjet verify` takes `--key-scope`) to accept only the
  verification codes issued for one API key, and answers `keyScope`, `legacy` and, whenever
  `valid` is false, a `reason`.
- Key file entries take `signVerificationCodes` (default `true` for secret keys).
- `pressjet_engine` adds `RedactionOptions` with a `plan_key` (`RedactionPlanKey`) and a time
  budget (`maximum_millis`, default 30 000; `u64::MAX` sets none), the `plan_redaction_with`,
  `preview_redaction_with`, `apply_redaction_with` and `redact_flattened_with` functions that take
  it, and the errors `TimeLimitExceeded`, `InvalidPlanKey` and `PlanKeyUnavailable` (the system's
  random number generator could not make the per-process key) and `UnsupportedContent` (a Type 3
  glyph that looks up resources neither it nor its font defines). `Limits` is unchanged. The
  `pressjet` SDK takes the options through `Renderer::with_redaction_options` and re-exports
  `RedactionOptions`, `RedactionPlanKey`, `RedactionPageReview` and `RedactionReviewReason`.
- Add stateless signing operations under `/v1/signing/*` that keep every record in the integrator's own database.
- Add `pressjet_engine::envelope`: the multi-signer signing flow as a pure library over a sealed JSON envelope the
  integrator stores in their own database; own PDFs, drawn signatures and voided copies.
- Add `pressjet::signing` and `Renderer::{prepare_signing_template, prepare_signing_pdf, seal_envelope, void_copy}`; `Error` gains `Signing`.
- Add a signing group to the TypeScript, Go, PHP and Python SDKs, and a guide to signing with your own database
  (`docs/signing-library.md`) with storage recipes for PostgreSQL, MySQL and MongoDB.
- The TypeScript, Go, PHP and Python SDK errors expose the problem document's other members (such as `max`,
  `expected`, `maxBytes`, `seq` and `diagnostics`) as `extensions` (`Extensions` in Go, `extensions()` in PHP).
- Add a runnable example that signs an uploaded PDF with your own SQLite database
  (`examples/signing/own-database/`).
- Add `scripts/check-signing-recipes.py`, which runs the guide's storage recipes against PostgreSQL, MySQL and
  MongoDB.
- Paint marks, such as signature images, stamps and watermarks, over the pages of an unsigned PDF
  with `POST /v1/overlay`, the SDKs' `overlay` and `Renderer::overlay`.
- `/metrics` reports `pressjet_responses_cut_total`, the answers closed because the client took
  them too slowly, by `reason` (`rate`, `deadline` or `stall`).
- `pressjet_engine` adds `with_cache_scope`, which keeps the process-wide caches of request fonts
  and decoded images of one caller apart from another's, and `generate_with_images_owned`, which
  takes the layout and fonts by value and releases them once the document's tree is built.
- `PRESSJET_WORKER_RECYCLE_RSS_MIB` (default `96`, `0` turns it off): on Linux, a worker whose
  resident memory is above this many MiB after a job is replaced by a fresh process before the
  next job takes its place, so the memory kept after a large document goes back to the system.
  At start, each worker also renders a small built-in document before the server takes requests.

### Changed

- **Breaking:** Linux releases ship a glibc build (glibc 2.28 and later) of the `pressjet` binary
  as the default, alongside the static musl build for Alpine and older systems: tarballs
  `pressjet-<tag>-<arch>-unknown-linux-gnu.tar.gz` next to `…-unknown-linux-musl.tar.gz`. The npm
  packages `pressjet-linux-x64` and `pressjet-linux-arm64` now carry the glibc build (`"libc":
  ["glibc"]`); the static build moves to the new `pressjet-linux-x64-musl` and
  `pressjet-linux-arm64-musl` (`"libc": ["musl"]`), and the SDK picks the one for the running C
  library. The Python CLI wheels are tagged `manylinux_2_28` (glibc build) and `musllinux_1_2`
  (static build) instead of one wheel with both tags. The glibc build renders about 1.4 times as
  many one-page documents per second on one core (bench/perf/ALLOCATOR.md).
  On a glibc older than 2.28 (Amazon Linux 2, CentOS 7, Ubuntu 18.04) the default tarball's binary
  does not run, the npm package does not run (npm installs the glibc package there too, since its
  `libc` field has no version), and pip finds no CLI wheel and installs the universal HTTP-only
  wheel. Use the static musl build there: the `…-unknown-linux-musl` tarball, and for the
  TypeScript SDK `PRESSJET_BINARY` set to its binary, or
  `npm install --force pressjet-linux-<arch>-musl@<version>` at the SDK's version (later installs
  that add or update it need `--force` again).
- Decoded images are reused across documents rendered by the same API key; request fonts and
  images cached in a worker are kept apart per API key. Installed fonts (`PRESSJET_FONTS_DIR`) are
  read once per worker and shared by every key, like the embedded ones, and take no room in the
  cache of request fonts.
- Base images of the local console, the benchmark containers and the Vercel demo are pinned by digest.
- The TypeScript and Python SDKs make `signingTime` optional and the Go SDK omits a zero
  `SigningTime`, so the server's clock is used.
- **Breaking:** PHP `Client::sign()` takes `?\DateTimeInterface $signingTime = null`; subclasses
  that override `sign` must declare it the same way.
- The engine's envelope key ring wipes its secrets when dropped.
- The signing certificate is sent only to the envelope operations that certify a PDF (`seal`,
  `void-copy`); the other envelope operations receive only the key ring.
- A worker that received the envelope key ring never serves another kind of job. At most one
  worker that received only the key ring is kept apart for the next envelope operation that does
  not certify a PDF; any other job that finds only that worker idle ends it and runs on a fresh
  process, and a worker that received the signing certificate is still replaced after its job.
  The kept worker counts toward `PRESSJET_WORKERS`.
- `/v1/sign` and `sign_pdf` add each signature as an incremental revision, so a signed PDF can be
  signed again (unless it is certified with no changes allowed). The output starts with the input's
  bytes; a damaged unsigned input is rewritten once before signing.
- `Identity::from_pkcs12` accepts EC keys and refuses keys the default algorithm policy rejects,
  such as RSA below 2048 bits (previously any RSA size was accepted).
- Every CMS PressJet writes (signatures, envelope certification, agreement evidence) now carries
  CMSAlgorithmProtection and names the digest in its signature algorithm, and is verified against
  the certificate before it is embedded. The hand-written DER module is gone.
- **Breaking:** HTML that nests elements more than 512 levels deep (`<html>` counts as the first
  level) is refused with the `html_too_deep` diagnostic (HTTP 422), instead of being walked to any
  depth. `/v1/check` reports a compiled document that is too deep for the renderer as a layout
  diagnostic rather than as invalid JSON.
- **Breaking:** HTML that makes the parser create far more elements than its size explains is
  refused with the `html_too_many_elements` diagnostic (HTTP 422). The HTML compiler grows its
  stack on demand, so deeply nested documents compile on threads with small stacks.
- **Breaking:** HTML with more elements and comments than a document within the node limit can
  hold (6 per native node of `PRESSJET_MAX_NODES`, of the SDK renderer's `maximum_nodes` or of
  the WebAssembly SDK's 25 000 nodes, and at most 500 000) is refused with the `html_too_large` diagnostic, answered as
  `limit_exceeded` (HTTP 422), while the markup is read instead of after it is compiled. So is
  HTML whose styles hold more than 16 000 bytes per allowed node (declared and computed
  properties, structural pseudo-class markers, resolved variables), or that builds more than
  twice the allowed layout nodes. `pressjet_html` adds `compile_with_node_limit`. Raising
  `PRESSJET_MAX_NODES` needs a proportionally larger `PRESSJET_WORKER_HEAP_MB`.
- The cache of fonts sent with requests is bounded by memory as well as by count: it keeps at
  most 48 MiB, charging each face its file size plus the most shaping data its layout tables can
  make the shaper build, and a face that would take more than a quarter of that is used for its
  request without being cached. Output is unchanged.
- **Breaking:** A font is refused, with a message naming what to fix, when its layout tables
  would make the shaper build more than 16 MiB of data ("the font's layout tables are too large"),
  when it has more than 256 `kern`, `kerx`, `morx` or `mort` subtables, when its features list
  more than 16 384 lookup indices together, or when GSUB or GPOS has more than 4 096 feature
  variation or lookup variation records. Real fonts, including the Noto families, use under a
  fifth of each limit (the largest of 302 Noto faces measured, Noto Serif Tibetan, 1.63 MiB of
  the 16 MiB), and reading a font's tables is bounded by them. The request-font cache charges each face its file size plus
  the same bound.
- Each face keeps up to 8 shape plans for right-to-left and non-Latin text besides its Latin
  ones, and the shaping data charged to a face counts them (Noto Sans CJK 1.31 MiB, Noto Serif
  Tibetan 1.63 MiB). Output is unchanged.
- **Breaking:** The fonts of one request, together with those of a `FontCatalog` it renders
  with, may need at most 64 MiB of shaping data by the same bound; more is refused with "fonts
  need more than 64 MiB of shaping data" (`invalid_document`, HTTP 422). The largest real faces,
  Noto Serif Tibetan, need under 2 MiB each, and any 32 different Noto faces fit together.
  Installed fonts do not count.
- A document with 100 or more warnings and an error lost the error from its diagnostics and was
  rendered; it is now refused with that error.
- Style sheets may use at most 64 different `:nth-*()` and 64 different `:not(.class)`
  pseudo-classes; rules past them are ignored with an `ignored_css` warning.
- The HTML compiler's work on an element's children grows linearly with their number (structural
  pseudo-classes, list numbering, content the parser moves in front of a table).
- **Breaking:** An inline SVG that an HTML document repeats is rasterised once and charged once
  against the inline-SVG pixel budget, instead of once per placement; each placement's copy of its
  PNG is still bounded. A document that places one very often is refused by the image pixel budget
  ("Image pixel budget exceeded", `limit_exceeded`) instead of with the `unsupported_svg`
  diagnostic.
- **Breaking:** Signed verification codes name the key scope they were issued for (the first 16
  hex digits of the SHA-256 of the API key that asked for the document), and the signature covers
  it: the text form is `PJV1:<id>:<digest>:<page>/<total>:<key scope>:<signature>` and the url
  form adds a `k` parameter. Codes signed before keep verifying and are answered with
  `"legacy": true`. Earlier versions of `/v1/verify` and `pressjet verify` report the new codes'
  signatures as invalid, so upgrade verifiers with the server. With `PRESSJET_AUTH=disabled`, and
  for `pressjet render` and other renders in your own process, the scope is `0000000000000000`.
  A code is read only when its id and digest have the shapes a stamp writes. An unsigned url-form
  code without an `id` parameter takes its last path segment as its id, so the unsigned codes of a
  `url` that puts `{id}` in its query are still read; a signed code whose `url` puts `{id}`
  anywhere but the last path segment does not verify.
- **Breaking:** When a public key is known (`PRESSJET_VERIFICATION_KEY` is set, or the request
  sends `publicKey`), `/v1/verify` answers an unsigned code with `"valid": false` and
  `"reason": "unsigned"`. Without a key, unsigned codes are answered as before.
- **Breaking:** Documents rendered with a publishable key carry unsigned verification codes; render
  the documents you issue with a secret key. A key file entry with `"signVerificationCodes": false`
  stamps unsigned codes too.
- Durable jobs record the key scope of the key that queued them. Jobs still queued from before
  this version render with unsigned verification codes.
- **Breaking:** `Server-Timing` is sent only when `PRESSJET_SERVER_TIMING=1`.
- **Breaking:** `deploy/docker-compose.yml` publishes the port on `127.0.0.1` only. To publish on
  all interfaces, change the mapping to `"8080:8080"` (only behind a TLS proxy).
- `docs/self-hosting.md` describes the TLS reverse proxy required for internet exposure. Base
  images in the Dockerfiles are pinned by digest.
- **Breaking:** The signing service records a signer's address in a receipt only when its source
  is authenticated. A connection from loopback with no trusted proxy now records
  `"ipAddress": null` and `"ipAddressSource": "unavailable"` instead of the loopback address.
  `PRESSJET_SIGNING_TRUSTED_PROXY_IP` now also requires `PRESSJET_SIGNING_PROXY_SECRET`, at least
  32 visible ASCII characters (no spaces, control characters or non-ASCII), and the proxy must
  send it as `X-Pressjet-Proxy-Secret`; the service refuses to start with one and not the other or
  with any other secret, and ignores `X-Real-IP` on requests without the secret.
- **Breaking:** A secret key in `PRESSJET_API_KEYS_FILE` without an `operations` list may no
  longer sign: `/v1/sign` and the MCP `sign_pdf` tool answer `403 forbidden`. To restore signing
  for a key, list its operations with `sign` among them; for every operation, add
  `"operations": ["generate", "draw", "merge", "overlay", "preview", "rasterize", "sign", "html",
  "check", "verify", "template-render", "signing"]` to its entry. The single `PRESSJET_API_KEY`
  keeps every operation, signing included. The envelope operations under `/v1/signing/*`
  (`signing`) are opt-in the same way: a secret key runs them only when its list names
  `signing`.
- **Breaking:** A server with `PRESSJET_AUTH=disabled` and a signing certificate
  (`PRESSJET_SIGNING_P12_BASE64`) refuses to start. Set
  `PRESSJET_ALLOW_UNAUTHENTICATED_SIGNING=1` to keep letting every caller sign.
- **Breaking:** `/v1/sign` and the HTTP server's MCP `sign_pdf` tool record the server's clock as
  the signing time. A `signingTime` more than 300 seconds from it is refused with
  `400 invalid_request`; one within that window is replaced by the server's time, and the field
  may now be left out (the HTTP MCP `sign_pdf` schema no longer requires it). Signed answers are
  not kept in the result cache, so each request gets a new signature. A worker process that
  receives the signing certificate, for `/v1/sign`, MCP signing, a PressJet Sign seal or an
  envelope `seal` or `void-copy`, is ended after that job and a fresh one takes its place; jobs
  waiting for it run on the fresh worker. A worker that receives only the envelope key ring may
  instead be kept apart for envelope operations, as the key-ring worker entry above describes. The
  key and the key ring are wiped from the buffers that carry them to the worker.
- MCP artifacts have a per-key quota of 32 files and 16 MiB (instance totals stay 256 files and
  64 MiB). Going over it removes that key's own oldest files first, and one artifact or group over
  the quota is refused with 422 `limit_exceeded`.
- Signing and overlay share the code that paints marks over existing pages.
- PressJet Sign applies the same rules as the envelope library; that change alone leaves its
  answers and evidence unchanged.
- GitHub releases queue verified npm publication of the WebAssembly SDK through a trusted publisher.
- One client address may hold at most 64 open connections
  (`PRESSJET_MAX_CONNECTIONS_PER_ADDRESS`; an IPv6 `/64` counts as one address, `0` turns it
  off). The machine's own loopback address is not counted, and proxies listed in the new
  `PRESSJET_PROXY_ADDRESSES` are not either. A new connection must send its first byte within
  `PRESSJET_FIRST_BYTE_SECONDS` (default 2).
- A connection over `PRESSJET_MAX_CONNECTIONS` or over the per-address cap is now closed as soon
  as it is accepted instead of waiting in the kernel's queue. Sixteen further connections are
  kept for loopback, so a health check run inside the container still answers; the Kubernetes
  example now probes with `pressjet healthcheck`.
- The signing service limits requests per client address and per credential
  (`PRESSJET_SIGNING_RATE_LIMIT_PER_MINUTE`, `PRESSJET_SIGNING_RATE_LIMIT_BURST`), answering
  `429 rate_limited`, and answers `503 database_unavailable` with `Retry-After` after waiting two
  seconds for a database connection.
- Every signing request without an authenticated client address, including one from a loopback
  address other than the trusted proxy's (such as `127.0.0.2`), shares the allowance for requests
  without an address instead of getting one of its own.
- The metrics token and the signing proxy secret are compared through their SHA-256 digests, so
  the time taken does not depend on how much of the presented value matches.
- With more than one API key, a busy key may still use every idle worker, but while another
  key, not itself held at its own share, has a job waiting, the busy key may have at most one job
  fewer than the workers running (`PRESSJET_MAX_RUNNING_PER_KEY`), so the other key's job takes
  the next free worker, within one job's time.
- **Breaking:** With more than one API key, by default a key may have its running share plus a
  quarter of `PRESSJET_MAX_QUEUE` (at least one) requests in progress
  (`PRESSJET_MAX_CONCURRENT_PER_KEY`, previously half of workers plus queue) and gets
  `429 rate_limited` beyond it. A single key keeps the previous defaults.
- Durable jobs are taken from projects in turn, and completion webhooks are sent up to eight at a
  time, one at a time per receiver; a receiver that fails five times in a row gets no
  notifications for 60 seconds.
- **Breaking:** A rendered answer keeps its request admitted, globally and per key, until the
  client has taken its last byte, and its bytes count against
  `PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES` (default four times `PRESSJET_MAX_RESPONSE_BYTES`, at most
  just under 4 GiB); an answer that finds no room waits until its job's deadline, then gets
  `503 server_busy`. With several keys, one key may hold a share of it
  (`PRESSJET_MAX_INFLIGHT_RESPONSE_BYTES_PER_KEY`, default a quarter and at least one largest
  answer; a share set there applies to a single key too) and gets `429 rate_limited` beyond it.
  A client whose average since the answer started falls below
  `PRESSJET_MIN_WRITE_BYTES_PER_SECOND` (default 16384, checked every 10 seconds after the first
  10, which are not counted) is disconnected before the declared `Content-Length`; with that check
  off (`0`), `PRESSJET_RESPONSE_WRITE_SECONDS` (default 120) bounds the transfer. Both apply to the
  whole answer, however many parts it is written in; time the server spends with nothing to send,
  such as between answers on a kept-alive connection, is not counted against the client.
- Downloading a durable job's PDF counts toward the key's requests in progress and the in-flight
  response byte budget until the client has the file, the same way as a rendered answer.
- A connection from the address the server is bound to, such as `pressjet healthcheck` with
  `PRESSJET_HOST` set to the machine's own address, is treated like one from loopback: it is not
  counted per address and may use the sixteen reserved connections.
- The server warns at start when `PRESSJET_PROXY_ADDRESSES` holds a range wider than an IPv4 `/8`
  or an IPv6 `/32`, whose connections are all exempt from the per-address cap.
- Shape document and flow text with HarfRust.
- **Breaking:** A redaction plan's ID is an HMAC-SHA256 of the plan under a plan key, compared
  in constant time, so an edited plan (for example one with `reviewedPages` added) is refused even
  when its ID is recomputed. Without a key, the engine and the SDK use a random key made once per
  process: a plan is accepted only by the process that issued it. Pass a `RedactionPlanKey` to use
  plans across processes. Plans made by earlier versions must be built again.
- **Breaking:** `pressjet redact plan`, `preview`, `apply` and `batch` issue and check plans
  under `--plan-key-file <file>` (32 to 1024 secret bytes, for example from
  `head -c 32 /dev/urandom > plan.key`), or else under a per-user key made on first use at
  `$XDG_CONFIG_HOME/pressjet/redaction-plan.key` (or `~/.config/pressjet/redaction-plan.key`) with
  mode 600. A per-user key that is a symbolic link, that another user owns or can access, or
  whose folder another user owns or can change, is refused; a key in a folder that cannot be
  written is still used. An explicit key file that others can access draws a warning. Without `HOME`, the flag is required. Plans now move
  between users or machines only with a shared `--plan-key-file`; a plan issued under another key
  is refused with "a plan issued under another plan key; build a new plan".
- **Breaking:** `pressjet redact batch` accepts only manifest paths relative to the manifest's
  folder, without `..` and without symbolic links that lead outside it; such a job fails with
  `invalid_path` and writes nothing.
- **Breaking:** `pressjet redact` interprets and renders every PDF (plan, preview, apply, the
  rectangle command and each batch job) in a child process that limits its own memory
  (`PRESSJET_REDACTION_HEAP_MB`, default 1 024) and processor time (`PRESSJET_REDACTION_CPU_MS`,
  default the time budget) and is killed once the time budget has passed. A redaction stopped by
  a limit fails with `redaction_resources_exceeded`, and one whose redacted PDF passes the
  response limit with `redaction_output_too_large`; neither writes anything. Batch jobs run one
  after another, each with the full time budget.
- The engine and SDK redaction functions run in the caller's process, where their static bounds
  are best effort and do not model every rendering cost. Redact untrusted PDFs with
  `pressjet redact` or in a subprocess you limit.
- **Breaking:** `RedactionReviewReason` is `#[non_exhaustive]` and gains `VectorTextPossible`:
  a `match` on it needs a wildcard arm.
- **Breaking:** Redaction plans flag a page with the review reason `vectorTextPossible` when it
  shows more than 40 glyph-shaped vector paths (filled, stroked or used as a clipping path) in
  text rows with no searchable text under them (text converted to outlines), and, for a text or
  regex selector without a `page`, every page where it found nothing but which holds a
  glyph-sized vector shape without text under it. Such pages must be listed in `reviewedPages`
  before the plan applies. Glyphs drawn only with axis-aligned edges, and rotated or vertical
  outlined text, are not detected.
- **Breaking:** Planning, previewing and applying a redaction stop after
  `RedactionOptions::maximum_millis` (the CLI reads `PRESSJET_REDACTION_TIMEOUT_MS`, default
  30 000). The clock is read between pages, every 256 drawing operations while a page is read or
  measured, and around each page's rasterization; one page's rasterization cannot be interrupted
  and can overrun the deadline, so it is bounded by work instead. Before any page is interpreted,
  a document whose content operators, with forms, soft masks and annotation appearances expanded
  and every tiling pattern and Type 3 font (selected by `Tf` or a graphics state's `/Font`)
  charged for the paints and shown bytes after it is selected (in forms drawn later too), would
  exceed 2 million, whose forms draw themselves, that draws an image decoding to more than 64 Mi
  pixels anywhere, whose image drawings together decode more than 256 Mi pixels, whose Type 3
  glyphs, counting the glyphs of the text they show, make more than 4 096 paints or show text in
  their own font, whose functions take more than 1 024 calculator operators or 4 096 steps per
  evaluation, or whose shadings, colour-space tint transforms and transfer functions in pattern
  cells, soft masks and Type 3 glyphs would run more than about a billion function operations, is
  refused;
  before any page is rasterized, a document whose drawing work (elements, plus the page area
  each path, clip, image and group covers, for shadings that area times the work of one
  evaluation of their functions, for dashed strokes one unit per dash along the whole path, and
  for mesh shadings the pixels of each triangle's box) exceeds a fixed budget is refused. Mesh
  shadings are limited to 262 144 triangles, content streams are read operator by operator up to
  the operator cap, and the walk visits at most 2^24 drawing events. Documents
  accepted before may now be refused as "Redaction budget exceeded". None returns partial output.

### Fixed

- Preserve the accessibility tags and reading order of tagged PDFs when merging pages.
- Preserve links on images and emit tagged link annotations in PDF/UA output.
- Merge, draw `appendPdfs`, overlay, signing, form and redaction operations now refuse every encrypted PDF, including one with an empty user password. Merge, draw, overlay and sign answer `Encrypted PDFs are not supported; decrypt the file first`; decrypt such a file first, for example with `qpdf --decrypt`.
- A page break before a page's first content (`break: true`, or `break-before: page` and `page-break-before: always` in HTML) no longer leaves that page blank, as in Chromium. Repeated and absolute nodes do not count as content before the break.
- A layout report with more than 50 findings no longer leaves out an error to list a warning: an
  error takes the place of the last warning listed, and `dropped` still counts what is left out.

## 0.1.0-beta.8

Published only to crates.io (`pressjet`, `pressjet-engine`, `pressjet-html` and
`pressjet-pades`), with no GitHub release or server image. Its changes are listed under
0.1.0-beta.9.

## 0.1.0-beta.7

### Added

- Generate PDF/UA-2 together with PDF/A-4 or PDF/A-4f from native JSON and HTML. Validate both
  profiles and check structure, navigation and image alternatives across PDF readers.
- Package Factur-X invoices as PDF/A-3b from native JSON or HTML, with optional PDF/UA-1 tags.
- Run durable render jobs backed by PostgreSQL, with project quotas, idempotent submissions,
  template revision snapshots, usage tracking and signed webhook delivery.
- Render SVG vector images in the WebAssembly SDK across Node.js, browsers and edge workers.
- Run paired benchmarks against Forme and follow migrations from Puppeteer and react-pdf.

### Fixed

- The local CLI honors `PRESSJET_MAX_PIXELS` for image-heavy documents, previews and redaction.
- Repeated images reuse decoded resources while still counting each occurrence toward the pixel limit.

## 0.1.0-beta.6

### Added

- Browser and edge rendering with the WebAssembly SDK and adapters for React, Preact, Vue and Svelte.
- Local live preview, source navigation for JSON documents in VS Code and reproducible template gallery bundles.
- Stored templates over HTTP and a local console for testing credentials, revisions and usage.
- PDF form fields, PDF/A-3b and PDF/A-4f attachments, local redaction and document certification.
- Opt-in PDF/UA-2 output for tagged PDF 2.0 documents with structural destinations.

### Fixed

- **HTML:** an element that is the only content of its parent keeps its own styles. A paragraph
  alone in a bordered `div`, or an absolutely placed `span` alone in a signature line, used to
  take the parent's box and lose its colour, font size, margins and position, so hidden 1 pt
  signature markers printed as body text. In ordinary block flow, a plain wrapper (no box, role,
  id or other property) around such an element is left out, so deeply nested plain wrappers stay
  within the 32-level limit.
- **HTML:** Running headers and footers keep the typography they inherit at their source,
  including relative line height and letter spacing. Running images can be placed in page
  margins without author-specified styles. Elements under `display: none` are skipped.
- **HTML:** The CSS `font` shorthand resets omitted font style, weight and line height.
  Invalid shorthands are ignored, and `font: revert` restores the user-agent cascade.
  Explicit resets of weight, letter spacing and line height survive inheritance.
- **Native layout:** `lineHeight: "normal"` restores the selected font's natural line height.

- **Text layout:** a discretionary hyphen remains available after an earlier line break.
  Complex runs are reshaped at contextual line boundaries so letters use the appropriate joining forms.
- **PHP SDK:** associated files use the same document properties as the API schema.

## 0.1.0-beta.5

- Added official MCP Registry package metadata for `dev.pressjet/pressjet` and the
  server manifest for locally installed stdio clients.
- Moved the official website and MCP setup links to [pressjet.dev](https://pressjet.dev/).

## 0.1.0-beta.4

- Added `pressjet mcp` over stdio and `POST /mcp` over Streamable HTTP. Both
  transports support MCP revisions 2025-11-25 and 2026-07-28.
- MCP tools check and render documents and v1 templates, preview PDF pages, merge PDFs,
  and sign when a certificate is configured. HTTP tool results include temporary
  artifact links scoped to the caller's credential.
  [MCP setup](docs/agents/README.md#connect-an-mcp-client-over-http)

## 0.1.0-beta.3

- The native CLI checks and renders v1 template files with JSON data. It uses the existing
  layout engine and supports nested repetitions, text fields, embedded images and barcodes.
  [Multipage invoice example](docs/agents/templates.md#check-and-render-an-invoice-with-the-native-cli)
- The CLI and server now round JSON decimals to the nearest binary64 value during parsing.
  Inputs near a rounding boundary may render differently from Beta 2.
- **HTML:** `ul`, `ol` and `menu` are tagged as lists and their `li` as list items, also an `li`
  whose CSS `display` is block, flex or grid, so each item is an `LI` with an `LBody` inside an `L`
  as PDF/UA-1 requires. Before, a tagged document with an HTML list failed veraPDF rule 7.2-17.
- Tagged lists follow PDF/UA-1's list rules: content of a `listItem` outside its `label` and
  `listBody` is tagged as an `LBody`, a run of content in a `list` that is not an item, a list or a
  caption becomes one item, and a `listItem`, `label` or `listBody` outside a `list` is placed in
  one. A `listItem` that held its text directly now tags it as an `LBody`; documents with the
  other shapes failed veraPDF rules 7.2-17 to 7.2-20.

## 0.1.0-beta.2

Documents such as leases render page for page as Chrome prints them, from JSON or from their
original HTML. Measured on a synthetic lease set in [bench/leases](bench/leases/README.md).

### Added

- **Native CLI packages.** On Linux x86-64 and ARM64, installing the npm SDK with its platform
  package or installing a Python platform wheel adds the `pressjet` command. The universal Python
  wheel remains available for HTTP-only applications.

- **Fewer agent turns.** `pressjet render build.py` (or `.js`, `.mjs`) runs the script with
  `python3` or `node` and renders the JSON it prints. After a clean render the report lists the
  first and last line of each page as the PDF's text reads, and `--text` prints every line, so an
  agent checks the result without pdftotext or page images. `pressjet guide <topic>` prints one
  section of the guide. The Agent Skill is now a short guide that sends the agent to those topics for the rest:
  reading it adds about 1,650 tokens to Claude Code's context, against about 3,600 before.
- **`table` node.** `columns` and `rows` become a table whose header row repeats on every page
  and whose rows never split, tagged for PDF/UA, with no helper code in the caller.
- **`hideOnFirstPage`** on a fixed node leaves it off its first page: a running header from
  page 2 on.
- **HTML on the native engine.** `/v1/html`, `pressjet render page.html` and the new
  `pressjet compile` compile print HTML and CSS into the native format: the cascade, block flow,
  flexbox, grids, lists, tables with repeated headers, `@page` with margin boxes and counters,
  running elements, `::before`/`::after`, `@font-face`, `break-*`, `orphans`, `widows`. The
  WeasyPrint service is used only with `engine: "reference"`. `/v1/check` accepts HTML.
- **Binary HTML images.** `/v1/html` accepts multipart requests with up to 64 PNG or JPEG
  attachments. All four SDKs can send the attachments without Base64.
- **Text links.** HTML anchors and native text `href` can link to HTTP(S) URLs and named PDF
  destinations in standard output.
- **Pagination as in CSS:** `keepWithNext`, inherited `orphans` and `widows`, `display: "block"`
  with collapsing margins, `keepTogether` on text.
- **Fonts:** request `fonts`, `PRESSJET_FONTS_DIR`, CSS family lists, `fontStyle`, embedded
  Archivo 700 and italics and Liberation italics, `textDecoration`, `font_substituted` in the report.
- **Standards:** `conformance` (`pdf-a-2b`, `pdf-ua-1`), `lang`, `created`, `role`, `level`,
  `alt`; bookmarks from headings in every document.
- **Anchors:** `id` on a node; the report's `anchors` and the PDF's named destinations say where it
  was placed.
- **Styles:** each border side (`borderLeft`, `borderRightColor`, `borderTopStyle` …),
  `transform` and `transformOrigin`, `boxSizing`, `marginVertical`, `marginHorizontal`; page sizes
  with `landscape` or two lengths.
- **Barcodes:** a `barcode` node draws QR, PDF417, Data Matrix and Code 128 symbols as vectors,
  with `{pageNumber}` and `{totalPages}` in the value.
- **Verification codes:** the document property `verification` stamps every page's margin with a
  code naming the document, a digest of its source and the page, signed with
  `PRESSJET_VERIFICATION_KEY` (`pressjet keys verification`). `/v1/verify` and `pressjet verify`
  read scanned codes back; `/v1/info` lists the public key. The report adds `barcode_too_small`
  and `barcode_covered`, and measures boxes where `transform` paints them.
- `x-pressjet-served` (`rendered`, `shared`, `cache`) on every response, and `x-pressjet-engine` on
  HTML responses.
- The reference HTML service lists every refusal at once, takes `pdf-a-2b`, refuses fonts it does
  not have, and reads `PRESSJET_HTML_CONCURRENCY`; its source limit goes up to 4 MiB.

- `THIRD-PARTY-LICENSES.txt` with the license of every Rust crate compiled in, shipped with the
  release archives, the npm renderer and both Docker images (under `/usr/share/licenses/`), which
  now also carry `LICENSE.md`, `NOTICE` and the font licenses. CI checks it is current.

### Changed

- HTML pagination preserves more forced breaks through empty or nested blocks. Narrow print
  headers can place a right float alongside a logo. Inline image widths and baselines now
  influence the size of table cells, and quirks-mode documents can start higher on the first page.
- A margin that meets an unforced page break is dropped, and a node whose bottom margin alone
  does not fit no longer moves to the next page. Some documents take fewer pages.
- The leading of a line is shared above and below its glyphs, as in CSS, so text sits a little
  lower in lines taller than the font.
- Square-cornered borders paint each side on its own: a side without a border paints nothing.
- `fontWeight: 700` in Archivo uses the new 700 face instead of 600.

### Fixed

- A node whose page break falls above its first line of text, such as a table row cut in its
  top padding, moves to the next page whole instead of leaving an empty piece and losing its top
  padding and border.
- A `break` inside a container that fits on the page now starts a new page.
- The licenses of `services/`, `experiments/` and every other folder are stated in one table.

### Earlier in this cycle

- A view can set `keepTogether: true` to keep a section on one page when it fits and allow a
  longer section to paginate. Nested groups can move past preceding content on the same page.
- The Python signature example includes line, box and square fields and optional draft watermarks.

## 0.1.0-beta.1 · 2026-11-28

First public prerelease. [Install the binary and SDKs](docs/beta.md). The launch includes the benchmark explorer, six static guides, a local PDF SDK, reusable JSON templates and a static website with a WebAssembly PDF playground and optional on-device AI.

### Performance

- The optional HTML worker lays out repeated, single-line invoice rows in Rust and uses the print engine for complex HTML and page boundaries. The deployment can select the reference path with `PRESSJET_HTML_NATIVE_ROWS=0`.

### Changed

- Supported runtimes follow their projects' support windows. The SDKs now need Node 22, Python
  3.11, Go 1.26 and PHP 8.3 or newer; Node 18 and 20, Python 3.9 and 3.10, Go 1.22 to 1.25 and
  PHP 8.1 and 8.2 have reached or are about to reach their end of life. CI tests every supported
  version up to Node 26, Python 3.15, Go 1.27 and PHP 8.5.
- The crates use Rust edition 2024. Output is unchanged.
- Rust 1.100 builds the engine and the server (was 1.92). The server image runs on distroless
  Debian 13 and the HTML service on Python 3.15.
- Python SDK: `ErrorCode` and `DiagnosticCode` are `StrEnum`s, so `str(code)` is the code itself
  (`"invalid_document"`) rather than the member name.
- Go SDK: `Bool` and `Float` are marked `//go:fix inline`; Go 1.26's `new(true)` does the same.

- `lineHeight` given as a number or a percentage is now a multiple of the font size of the text
  it reaches and is inherited as a multiple, as in CSS. Before, it was turned into points with
  the `fontSize` written in the same style (18 when there was none) and inherited as points, so a
  `lineHeight: 1.3` on a page made a 22 pt heading overlap its own lines. Documents that set
  `lineHeight` without `fontSize` beside it, or inherit it into text of another size, change.

- Characters missing from the chosen face and from Liberation Sans are now drawn with an embedded
  DejaVu Sans (arrows, mathematical and technical symbols, check marks, box drawing) instead of an
  empty box. Documents without such characters render the same bytes as before.

- A publishable key may call `check` by default, beside `generate` and `preview`.

### Fixed

- The validator rejects properties defined for a different node type and blocks inside inline text.
  Earlier versions ignored those properties and omitted the blocks during painting.
- Documents with an explicit `fixed: false` now honor the same page breaks as an omitted flag.
- Documents using CSS color functions such as `color(srgb 1 0 0)` now paint the specified
  color. The older parser could ignore these declarations and paint the fallback color.
- Signed PDFs with multiple certificates use DER certificate-set ordering.

### Added

- Layout report: `POST /v1/check` and `pressjet check` say what is wrong with a document as data,
  each finding with its place as a JSON Pointer and a stated fix. It lists every unknown key at
  once with its replacement, characters without a glyph, nodes that reach past the page or their
  parent, words broken by a narrow column, a nearly empty last page, a heading left at the foot of
  a page and enlarged images. The format is [spec/check.schema.json](spec/check.schema.json).
- Command line: `pressjet render` prints the layout report after writing the PDF (`--quiet`
  turns it off), writes pages as PNG files with `--png`, `--scale` and `--pages`, and accepts an
  image `src` that names a PNG or JPEG file. A document that cannot be rendered is answered with
  everything wrong in it. `pressjet guide` prints the document format guide.
- SDKs: `check` in TypeScript, Python, Go and PHP returns the layout report as a typed value,
  with the diagnostic codes as constants (`DiagnosticCode`).
- Agent Skill `pressjet-pdf` for AI agents ([skills/](skills/README.md)), and a benchmark of
  agents making PDFs with and without it ([bench/agents](bench/agents/README.md)).

- Optional isolated HTML invoice endpoint and clients in all four SDKs. Print populated templates with attached images, repeated table headers, deployment fonts and PDF/UA-1 output.

- Engine: flexbox layout, windowed pagination, PDF writing, flow drawing, rasterization, merging and
  PAdES B-B signing, with four embedded font families.
- Server: API keys (single key or a key file reloaded on change), secret and publishable keys,
  per-key operations, origins and rate limits, CORS, RFC 9457 errors with JSON Pointer details,
  request ids, access log, Prometheus metrics, worker processes with memory caps and deadlines, a
  per-key result cache.
- Pagination: a block that would leave nothing of itself on a page stays there when nothing else
  flows on the page, instead of moving on forever behind a repeated header.
- Hardening: connection cap, header and body deadlines, and a per-key share of in-flight requests.
- Command line: `pressjet render`, `pressjet keys new`, `pressjet healthcheck`.
- Specification: JSON Schemas for documents and flows, OpenAPI 3.1, conformance fixtures.
- SDKs: TypeScript (with JSX), Go, PHP and Python.
