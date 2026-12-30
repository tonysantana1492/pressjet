# Document format

A PressJet document is JSON: a tree of nodes, each `{ "type", "properties", "children" }`. The
SDKs build it for you; this page describes what they build. The authoritative definition is
[spec/document.schema.json](../spec/document.schema.json).

```json
{
  "type": "document",
  "properties": { "title": "Report" },
  "children": [
    {
      "type": "page",
      "properties": { "size": "A4", "style": { "padding": 40, "fontFamily": "Helvetica" } },
      "children": [
        { "type": "text", "properties": { "style": { "fontSize": 24 } }, "children": ["Report"] },
        { "type": "view", "properties": { "style": { "flexDirection": "row", "gap": 12 } }, "children": [] }
      ]
    }
  ]
}
```

Every object is closed: an unknown node type, property or style is refused with a message that
names it and its place (`invalid_document`, see [errors](errors.md)). Nothing is guessed.

## Nodes

| Node | Properties | Children |
| --- | --- | --- |
| `document` | `title`, `author`, `lang`, `hyphenationExceptions`, `created`, `conformance`, `verification`, `shrinkToFit`, `lineMetrics`, `splitMinHeight`, `splitFlexMargins`, `evenColumnShare`, `pagination` | one or more `page` |
| `page` | `size`, `style` | `view`, `text`, `image`, `svg`, `barcode`, `table`, `chart` |
| `view` | `style`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepTogether`, `keepWithNext`, `repeatAtFoot`, `sharedColumns`, `sharedColumn`, `columnWidth`, `columnShare`, `autoTableColumns`, `continueText`, `tableColumns`, `columns`, `columnSpan`, `role`, `level`, `alt`, `id` | `view`, `text`, `image`, `svg`, `barcode`, `table`, `chart` |
| `text` | `style`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepTogether`, `keepWithNext`, `pageNumberText`, `sharedColumn`, `columnWidth`, `columnShare`, `columnSpan`, `role`, `level`, `alt`, `id`, `inlineMiddle` | strings, `text`, `image` |
| `image` | `src` (required), `style`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepWithNext`, `role`, `alt`, `id`, `href`, `inlineBaseline`, `inlineMiddle`, `pixelSize` | none |
| `svg` | `src` (required), `style`, `fixed`, `hideOnFirstPage`, `break`, `keepWithNext`, `role`, `alt`, `id`, `href`, `inlineMiddle` | none |
| `barcode` | `format` and `value` (required), `errorCorrection`, `columns`, `style`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepWithNext`, `role`, `alt`, `id` | none |
| `table` | `columns` (required), `rows`, `style`, `headerStyle`, `rowStyle`, `repeatHeader`, `keepWithNext`, `break`, `id` | none |
| `chart` | `kind` (required), `alt`, `categories`, `series`, `points`, `stacked`, `horizontal`, `legend`, `valueLabels`, `grid`, `dataTable`, `axis`, `style`, `keepWithNext`, `break`, `id` | none |

`shrinkToFit: true` on the `document` prints content wider than its page as Chromium does: when
the widest content passes a page's content box, every page's content is drawn smaller, by the
same scale, to fit, though never below two thirds of its size. The content is laid out again
on a content box wider by that scale, so text wraps and pages break as they do in Chromium; the
page size and margins stay. Fields, links and signing boxes are placed where their nodes are
drawn. Content still too wide at two thirds is cut at the right edge of the page. A field that passes any edge is cut
there too, except a signature field, which refuses the document there. A fixed view with `pageMargin: true`, as the HTML compiler writes each `@page` margin
box, keeps the page's own geometry and size, as Chromium keeps margin boxes. The HTML compiler
sets `shrinkToFit`.

`lineMetrics` on the `document` sets how tall lines are. `"font"`, the default, takes each
font's ascent, descent and line gap as they are; `"pixel"` rounds each of them to a whole CSS
pixel (0.75 pt) at the text's size first, as Chromium does, so lines are as far apart as in a
browser. A `lineHeight` that a style sets is kept either way; only the leading around the
glyphs follows the rounded metrics. `"pixel"` also allows a line break after a hyphen between
a letter or digit and a digit (`E-302`, `12-34`), as Chromium does. The HTML compiler sets
`"pixel"`.

`splitMinHeight: true` on the `document` counts the `minHeight` of a view or a text once over
the pages it spans, as Chromium counts `min-height`: the part after a page break keeps only what the parts
before it left of it, so a grid taller than its least height does not stretch its rows on the
next page. Without it, each part keeps the whole `minHeight`. The HTML compiler sets it.

`splitFlexMargins: true` on the `document` splits the margin of a flex item at a page break, as
Chromium does: the part above the break stays on the page and the rest starts the next one, so
an item that a margin pushed past the foot starts that far down the next page, and an item that
moves on whole starts at its top. The items of the part of a column on a page are not shrunk to
fit it, and the margins inside an item that is cut are dropped as in block flow. An item after
the break is never higher than it was before it, less the room the column used above the break:
the margins the item before it lost there do not pull it up. A line of a wrapping row that moves
on whole starts as far down the next page as its items were below the break, or at the top, and
the lines after it that much further down again, as in Chromium. Without it, a margin at a break
that is not forced is dropped, as in block flow. The HTML compiler sets it.

The document's `pagination` is `smart` by default. Use `chromium` to
disable editorial page break preferences for short paragraphs and
completed tables. When compiling HTML, set the [pagination mode](html.md#choosing-a-pagination-mode)
on the HTML request so the compiler also applies the matching heading rules.

`evenColumnShare: true` on the `document` makes balanced columns as tall as an even share of
their content, with the margins at its ends, whenever the content fits them, as Chromium
balances columns: two columns of four 20-point lines with 10-point margins are 65 points tall,
where they are otherwise 60, the tallest column that share leaves. The HTML compiler sets it.

- **`page`** is a template, not a single sheet: its content flows onto as many pages of the same size
  and style as it needs. `size` is `LETTER` (default, 612 × 792 pt), `A4`, `LEGAL` or `A5`,
  optionally followed by `landscape`, or a width and a height (`"210mm 297mm"`).
- A `text` node's `firstLine` is a style for its first line, as CSS `::first-line` gives one:
  the first line is broken and drawn in it, and the rest of the text after it as before.
- **`text`** children are strings, or nested `text` nodes that act as spans with their own style
  (bold words in a sentence). Text inherits `color`, `fontFamily`, `fontSize`, `fontWeight`,
  `tabSize`, `letterSpacing`, `lineHeight`, `textAlign`, `textAlignLast`, `textDirection`, `textWrap`, `hyphens`, `fontFeatureSettings`,
  `fontVariantNumeric`, `opacity`, `visibility`, `overflowWrap`, `whiteSpace`, `wordSpacing`, `wordBreak` and
  `textIndent` from its ancestors. `textIndent` moves a text's first line in by a length or a
  percentage of the text's width, or out when negative. `baselineShift` raises a nested text
  above the baseline of its line by a length, or lowers it when negative, as CSS
  `vertical-align` does with a length; the line grows to hold it, and a span inside a shifted
  span moves with it. `zIndex` orders positioned siblings as
  CSS paints them: negative under the flow, positioned boxes over it, positive above those.
  `whiteSpace: "nowrap"` keeps the words of a text on one line. A word
  wider than its line is broken to fit, unless `overflowWrap: "normal"` keeps it whole to
  overflow its box, as CSS does; `check` then reports the overflow. Text with
  `visibility: "hidden"` takes its place but is left out of the page, so it cannot be copied or
  found; text with `opacity: 0` is invisible but still written. An `image` inside a
  `text` node is accepted and checked, but not drawn yet; put images in a `view`.
  An optional `floatExclusion` names a rectangular exclusion with `side`, `width` and `height`.
  The dimensions are in points. Position the float separately from the text node.
- **`image`** `src` is PNG or JPEG bytes as base64, or a `data:` URL. Images are never fetched from
  the network. JPEG camera orientation is honored.
  Use `href` to link the visible image to an HTTP(S) URL or a named destination. Linked
  images in PDF/UA use their alternative text to label the annotation.
- **`svg`** takes SVG markup in `src`, up to 128 KB, and keeps it vector in the PDF. Use the SVG
  namespace and supply a viewBox or dimensions. Nothing outside the SVG is ever read: a
  reference to anything but an element of the same SVG (`href="#id"`, `url(#id)`) is ignored and
  paints nothing, so a fill that names an outside file falls back as an unknown paint does. The
  native profile:
  - Shapes, paths and groups (`g`, `defs`, `title`, `desc`), with solid or gradient fills and
    strokes.
  - `use` and `symbol`. A `use` that would contain itself is refused. Copies count: an svg holds
    at most 2,000 elements and 32 levels once every `use` is expanded, and its path segments,
    copies included, count against the document's 20,000. Each copy is also charged for what is
    read again for it: 1 for every 16 bytes of the attributes it copies (names and values, of
    every element in it), and ⌈n² / 4,096⌉ for each `style` attribute of `n` bytes among them,
    whose parser takes time that grows with the square of its length. This work shares the
    250,000 of one svg and the document's 1,000,000 with style work (below).
  - `clipPath`, in user space or object bounding box units. A clip path is built again for each
    element it clips, so the elements times one more than the elements of the largest clip path
    must stay within 32,000. Nothing in a clip path may have a `clip-path` of its own, from any
    source and with any value (`none` and `inherit` included), and neither may the clip path or
    what a `use` inside it copies: `Nothing in an SVG clip path may have a clip-path of its own`.
  - `linearGradient` and `radialGradient` with `stop`s (at most 64 each), gradient transforms and
    `spreadMethod="pad"`. `reflect` and `repeat` are refused: a PDF draws them with PostScript
    functions, which PDF/A forbids.
  - `style` sheets with plain rules whose selectors are each one type (`rect`), class (`.label`)
    or id (`#logo`) selector, or `*`, alone or in a comma list (`.a, .b`). Combinators
    (descendant, `>`, `+`, `~`), compound selectors (`rect.label`), attribute selectors,
    pseudo-classes and pseudo-elements, and the `a` type selector are refused with
    `Unsupported SVG style selector`. A `style` element holds text (CDATA included) only: an XML
    comment or an element inside it is refused. An `@` anywhere in a sheet is refused, so
    `@import` and other at-rules are too. The sheets are read once, and the rules read are the
    rules the artwork is drawn with: a selector the CSS parser cannot read is ignored, and so is
    a declaration of a property that is not an SVG presentation attribute (nor `font` or
    `marker`), whatever its value. A declaration that is kept and whose value holds `{`, `}`,
    `;`, `!`, `\` or a comment is refused with `Unsupported SVG style value`. An svg's style
    sheets hold at most 16 KB, and so do they once written as one rule per selector of each
    comma list. Style work is counted as follows; an svg without a style element does none.
    - Reading: each sheet of `n` bytes costs ⌈n² / 4,096⌉, since the style sheet parser takes
      time that grows with the square of a sheet's length, and the sheet written in one rule per
      selector costs twice that, as it is read twice more.
    - Setting: for each element, copies included, the declarations of the rules that match it
      (a `*`, its type, its id or one of its classes), with a `font` counted as 18 declarations
      and a `marker` as 3 (the properties they set), and each declaration counted once more for
      every 16 bytes of its value. A rule that matches nothing costs nothing here.
    - Trying: every rule is tried on every element, copies included, for 1 each; a class or id
      rule costs 1 more for every 16 attributes and bytes of class list the element has.

    Reading, setting and the copies of `use` share 250,000 for one svg, and trying stays within
    1,000,000 for one svg. The svg nodes of a document share 1,000,000 for all of it, tries
    included. The refusal names the charge that crosses a bound first: style work (reading,
    setting or trying) is refused with `SVG style budget exceeded`, or `SVG style budget
    exceeded for the document`, and the copies of `use` with `SVG element budget exceeded`, or
    `SVG element budget exceeded for the document`. Since tries count in the document's budget
    too, a single svg whose rules are tried close to 1,000,000 times meets the document's budget
    before its own.
  - An svg that uses any element beyond shapes, paths, `g`, `defs`, `title` and `desc` (that is,
    `use`, `symbol`, `clipPath`, gradients, `stop`, `style`, `text` or `tspan`) may carry
    attributes in the SVG, XLink and XML namespaces only as `xlink:href`, `xml:space` and
    `xml:lang`; any other one (`xml:id`, `xlink:title`, a prefixed presentation attribute) is
    refused. An svg of shapes and groups alone keeps any attributes and renders as before.
    Attributes in other namespaces, such as an editor's, are ignored.
  - `text` and `tspan`, set as real text: it can be selected and searched, and its faces are
    embedded with the document's other text. One `x` and `y` per element, `font-size`,
    `font-family`, `font-weight`, `font-style` (and the `font` shorthand), `fill`,
    `fill-opacity`, `opacity`, `text-anchor`, `visibility` and `display`, from attributes, style
    sheets or `style`. `font-family` resolves like a text node's `fontFamily`, against the
    built-in, installed and request fonts, and falls back to Helvetica. Text without a size is 16
    units, CSS `medium`, as browsers draw it. An svg sets at most 4 KB of text.
  - Refused with `Unsupported SVG text feature`, because the text would have to be placed or
    painted in ways the engine does not set: text on a path (`textPath`); stroked text; a
    gradient fill on text; per-character positions (`x="1 2 3"`, `dx`, `dy`, `rotate`) and
    `textLength`; letter and word spacing; baseline shifts and alignment; decorations; vertical
    writing; a filter, mask, blend mode or transform origin on text; text inside a `clipPath`; and
    text inside an element a `use` copies. A text's `transform`, `clip-path` and `opacity` apply
    from attributes, style sheets or `style` alike.
  - A clip path in object bounding box units around text, on the text or on a group that holds
    it, is refused with `SVG text cannot be clipped by a clip path in object bounding box units`:
    the box would be measured without the text.
  - Raster images, masks, patterns, filters, markers, scripts and foreign content are outside the
    profile.
- **`barcode`** draws a QR, PDF417, Data Matrix or Code 128 symbol as vectors; `value` may hold
  `{pageNumber}` and `{totalPages}`. The document property **`verification`** stamps every page
  with a code that names the document, its source and the page. See
  [Barcodes and verification codes](verification.md).
- **`table`** builds a table from `columns` and `rows`. A column is a header string or
  `{ header, width, align, style }`; a column without a width takes an equal share of the rest. A
  row is a list of one cell per column: a string, a number, `null` or a node. The table becomes a
  view with role `table`: a header row with `fixed: true` that repeats on every page the table
  reaches (`repeatHeader: false` prints it once), and a row view with `wrap: false` per row, so
  no row is split. `headerStyle` and `rowStyle` are written over the defaults (bold header with a
  1 pt rule; rows with 2 pt vertical padding and a 0.5 pt `#dddddd` rule).
- **`chart`** draws a bar, line, area, pie, donut or scatter chart from `categories` and `series`
  (`points` for scatter). It becomes a view holding one `svg` node with role `figure` and the
  chart's `alt`, which draws the plot (shapes only), and `text` nodes with role `artifact` for its
  labels, so the chart reads as one figure and never splits across pages. It takes at most 12
  series, 2,000 values across them and 366 categories, and every value is a finite number. Tick
  and value labels use a fixed number of decimals and grouped thousands, the same on every
  platform. `alt` is required under `pdf-ua-1` and `pdf-ua-2`, and `dataTable` adds an invisible
  table so tagged output carries every number. Findings about the nodes it becomes name the
  chart. In a template, `categories` and each series' `values` may be a `["field", name]`. See
  [Charts](guides/charts.md).
- **`hideOnFirstPage`** on a node with `fixed: true` leaves it off the first page it would repeat
  on: a running header that starts on page 2.

## Pagination

- **`fixed: true`** repeats a node on every page its parent spans: headers, footers, watermarks.
  Usually combined with `position: "absolute"`.
- **`repeatAtFoot: true`** on a view written after its parent's content (a table's footer row)
  repeats it under the part of the parent on every page the parent reaches, as a browser repeats
  a `<tfoot>`: a page break leaves room for it, and on the last page it follows the last row as
  written. It implies `fixed: true`. Only other `repeatAtFoot` views and absolute nodes may
  follow it; anywhere else it is refused. The HTML compiler writes it for `<tfoot>` rows. A
  trailing node that is only `fixed` reserves no room.
- **`wrap: false`** keeps a node whole: if it does not fit in the rest of the page, it moves to the
  next. Images never split.
- **`keepTogether: true`** on a wrapping view moves it as a group when it fits on a fresh page.
  A taller group paginates through its children. Use it on a signature section and set
  `wrap: false` on each signer to keep the writing area with its label.
- **`keepWithNext: true`** forbids a page break between the node and the start of the next one
  (its first `orphans` lines, or its first row), as CSS `break-after: avoid`: put it on headings.
  Chains of them move together. A forced `break` wins, and a chain taller than a page is cut.
  On a `fixed` row it keeps the row with the first row that flows; a page holding only such
  rows moves the table on.
- **`orphans`** and **`widows`** (styles, inherited, 2 by default) are the fewest lines of a
  paragraph left at the foot of a page and carried to the next.
- **`break: true`** starts the node on a new page, also inside a container that fits. In a
  view's `columns` it starts the next column instead, and `break: "page"` starts a new page
  there: the columns before it end and are balanced, and the rest goes on in a new row of
  columns on the next page. Outside columns, `"page"` is the same as `true`. In a row of cells
  or a grid inside columns, it starts the next column. The table rows and views it repeats on
  the next page count toward the document's nodes.
- A margin that meets a page break is dropped on the next page (unless a `break` forced it) and
  never pushes a node that fits onto the next page, as in CSS.
- **`pageNumberText`** on a `text` node replaces its children with the template, filling in
  `{pageNumber}` and `{totalPages}`: `"Page {pageNumber} of {totalPages}"`.
- A row whose cells would be torn apart by a page break moves whole to the next page when it fits
  there.

## Signature fields and draft copies

Use an empty view for the writing area, followed by the signer's name. Apply the border only to
the writing area. These styles use points and reserve space for handwriting.

| Appearance | Writing area style |
| --- | --- |
| Line | `{"width":240,"height":52,"borderBottomWidth":0.75}` |
| Framed box | `{"width":240,"height":52,"borderWidth":0.75}` |
| Square | `{"width":84,"height":84,"borderWidth":0.75}` |

For a draft, place a fixed, absolutely positioned text or image first among the page's children
so the body paints over it. The [Python example](../sdks/python/examples/signatures.py) offers
a horizontal text watermark and an embedded transparent PNG for the diagonal version. Both
repeat on every sheet generated from that page template.

## Styles

Styles use CSS names in camelCase, applied in the order written (a longhand after a shorthand
overrides it).

**Layout.** A `view` is a flex container, column by default. `display: "block"` makes it CSS
block flow instead, where children fill the width and adjoining vertical margins collapse into
the larger (what an HTML document expects); `display: "grid"` makes it a grid (below), and
`display: "flow-root"` block flow that holds its floats (below). For flexbox:
`flexDirection` (`column`, `row`, `column-reverse`, `row-reverse`), `flexWrap` (`nowrap`, `wrap`,
`wrap-reverse`), `justifyContent` (`flex-start`, `flex-end`, `center`, `space-between`,
`space-around`, `space-evenly`), `alignItems` and `alignSelf` (`flex-start`, `flex-end`, `center`,
`stretch`, `baseline`), `flex` (`1` means grow 1, shrink 1, basis 0; also `auto`, `none`,
`initial`, or `"grow shrink basis"`), `gap` (row, then optional column).

**Grid.** `display: "grid"` places a view's children on a CSS grid, as Chromium lays one out.
`gridTemplateColumns` and `gridTemplateRows` are arrays of at most 256 tracks each: points
(`"120pt"` or `"120"`), a percentage (`"25%"`), a share (`"1fr"`), `"auto"`, `"min-content"`,
`"max-content"`, `"minmax(a, b)"` or `"fit-content(120pt)"`; write `repeat()` out. A `1fr`
track is `minmax(auto, 1fr)`, as in CSS, so it is never narrower than the longest word of its
items; `"minmax(0, 1fr)"` lets it shrink below. Items past the template get tracks sized by
`gridAutoColumns` and `gridAutoRows` (`"auto"` by default). `gridAutoFlow` (`row`, `column`,
`row dense`, `column dense`) places the items not given a place, and `gap` spaces the tracks.
A child takes its place with `gridColumn` and `gridRow`: a line (`"2"`, counted from 1, or
`"-1"` for the last), `"span 2"`, or `"start / end"` such as `"2 / 4"` or `"1 / span 2"`;
lines past the template add tracks. As in CSS, a grid item's unset `minWidth` and
`minHeight` are its content's, and `auto` tracks stretch to fill the grid unless
`justifyContent` is set (`flex-start` packs them at the start). An automatic table in a track
is as wide as the track, between its narrowest and widest content. A grid holds at most
4096 children. A grid taller than the page breaks between its rows: no item is cut unless its
row is taller than a page, an item spanning rows moves on with the rows it spans, the rest
keeps the columns' widths on the next page, `break` on an item starts its row on a new page,
and `keepTogether` and `keepWithNext` (on an item, for its row) apply as in a column. An
item that starts the next page keeps its top margin, and so does what is inside it, where a
block in a column loses it at a break that is not forced.
`aspectRatio`, a number above 0, keeps a box's width over its height when only one of them is
set: `width: 160` with `aspectRatio: 1.7778` is 90 tall.

**Floats.** `float: "left"` or `"right"` (`"none"` by default) takes a node out of block flow
and places it against that side of its parent, as CSS 2 floats: as high as it fits, beside the
floats before it on that side, or below them when it does not fit. A float without a `width`
is as wide as its content, at most its parent's width; its margins never collapse. A float is
placed only in block flow: its parent needs `display: "block"` or `"flow-root"`. A page and a
view are flex containers by default, and a child of a flex or grid container ignores `float`
(`/v1/check` reports it as `ignored_value`), and so does an absolutely positioned box. `clear` (`"none"`, `"left"`, `"right"`, `"both"`)
moves a box below the earlier floats of that side. A block view's height leaves out the floats
in it, which hang below it into what follows; `display: "flow-root"` makes a view block flow
that holds its floats, grows to their bottom and sits beside the floats around it, as a
rectangle, as flex, grid, image and barcode boxes do. A text in a float's block formatting
context, directly or inside block views, keeps its block's full width and wraps its lines
around every float written before it there: each line is as wide as the room the floats leave
over its whole height, and a word that does not fit beside a float moves below it. A page with
floats is laid out again until no line moves, at most 8 times (`/v1/check` reports a page that
has not settled by then as `unsettled_floats`). A block formatting context holds at most 1000
floats, counted through the block views in it (floats in a `flow-root` count apart); a document
with more is refused, as a grid with too many items is. Floats are painted over the backgrounds
and borders of the block views and texts of their block formatting context, wherever these are
written, as CSS paints them; text and images keep the order they are written in. A box sized to
its content, or an automatic table, beside floats is measured as if they were not there. A float that fits a page never splits across
pages, as a `wrap: false` box does not: one that does not fit the room left moves to the next page
with the lines beside it. A view or text float taller than a page, or than the room a repeated
`fixed` header leaves, is cut across pages as a block is, as Chromium cuts it, and goes on at the
top of the next page. Unlike Chromium, the paragraph written after a float
that dropped below an earlier one moves to the next page whole with it, even its lines above
the float. The part of a text
that a page break moves on from beside floats is broken again there, at the width it has on the
new page, and `orphans` and `widows` count its lines as broken there.

**Columns.** The view property `columns` sets a view's content in columns, as CSS
multi-column layout does: `{ "count": 3 }`, `{ "width": 150 }` or both, with an optional
`gap`, `rule` and `fill`. A `columns` view is a block container, as a CSS multi-column
container is: its children are laid out in block flow whatever its `display` (the default
flex, `block` or `flow-root`), so `columns` is refused together with `display: "grid"`,
`tableColumns` or `autoTableColumns`; a fixed or absolute view may have columns. `count` is an integer from 1 to 32; `width` is the narrowest a column
may be, in points above 0; at least one of them is needed. With only a `count` the view has
that many columns; with only a `width`, as many as fit, `floor((W + gap) / (width + gap))` for a
content box `W` wide and at least one; with both, the smaller of the two numbers. The columns
share the width left after the gaps equally, `(W − (count − 1) × gap) / count`, and never number
more than 32. `gap` (points, 0 or more) is the space between two columns, one em of the view's
`fontSize` by default. `rule` is a line drawn in the middle of each gap, written as a border is,
`"<width> <style> <color>"` (`"1pt solid #999999"`), with the style `solid`, `dashed`, `dotted` or
`none`. `fill: "balance"`, the default, makes the columns as equal in height as the content allows;
`"auto"` fills each column before the next, as pages are filled. Balanced columns are as high as the
`orphans` of their texts need, so a paragraph of two lines is not divided by default; a page without
room for that height fills them instead. Between columns, the last of a page included, `widows`
gives way to `orphans` where both cannot hold, as in Chromium: three lines are divided into two and
one, and no column is left empty for it. A block in the columns with `columnSpan: "all"` takes their
whole width, as CSS `column-span: all`; on a table cell, `columnSpan` stays a number of columns.
Columns do not nest: a `columns` view inside another is refused. Columns taller than the room left
on a page fill it and go on in a new row of columns on the next page, where the last row is
balanced; `break` (see above) starts the next column, or with `"page"` the next page, and the top
margin of the block after it is kept. A block that has to stay whole (`wrap: false`, `keepTogether`,
the `orphans` of a text, a `keepWithNext` heading with its block) and does not fit the columns a
page has left, but fits a column of the next page, goes on there with all that follows it, and the
columns after it on this page stay empty, as in Chromium. One that fits no page is divided, or
overflows its column, where it is. An absolute box in the columns is not divided between them,
unless the view that holds it is or a `break` in it starts the next column: what does not fit
overflows its column, and `/v1/check` reports what passes the page as `outside_page`. Content that
does not fit columns of a set `height` goes on in more columns to the right of the last, up to
14 400 points away and 1000 columns; one last column then holds all that is left.
What the columns copy counts toward the document's node limit with the nodes it was written
with: the boxes divided between them, and the `fixed` rows repeated in each, on all the pages
together, where a text, drawing or barcode counts one node more for every 64 glyphs, path
segments or modules, and each run of one style in a line as 8 glyphs more. A document that needs
more is refused with `limit_exceeded`.

On a page with columns in its flow, an absolute box placed below the foot of the page goes on to
the page its offset falls on, as in Chromium. Only pages with columns do this: on any other, keep
the box within the page. The notes of footnotes called in columns stand at the foot of the page, as
wide as the page, below all its columns; [Generated page content](#generated-page-content) tells
which notes a page refuses.

A document without `columns` renders as it did before they were added, except for rows of texts of
different lengths, which are now cut across pages through every cell. An empty `text` keeps its
place in such a row, so give each cell a `width` or `flex: 1`: beside a long text with neither, the
other cells may become very narrow or pass the edge of the page.

A view or a text with a set `height` that a page break divides takes all the room to the
break on its first page, and the rest of its height goes on to the next.

**Box.** `width`, `height`, `minWidth`, `minHeight` (`"auto"`: no shorter than its content, as a
CSS flex item's `min-height: auto`; unset, 0, so a flex item may shrink below its lines),
`maxWidth`, `maxHeight`, `padding*`,
`margin*` (`padding: "8 16"` follows CSS: top/bottom then left/right; `paddingVertical`,
`paddingHorizontal`, `marginVertical` and `marginHorizontal` too), `boxSizing` (`border-box`, the
default, or `content-box`), `position` (`relative`, `absolute`) with `top`, `right`, `bottom`,
`left`. `transform` (`rotate()`, `scale()`, `translate()`, `skew()`) and `transformOrigin` change
only how a node is painted, as in CSS: a fixed, absolute, semi-transparent text rotated `-35deg`
is a draft watermark on every page.

**Borders and background.** `borderWidth`, `borderColor`, `borderStyle` (`solid`, `dashed`,
`dotted`, `double`, `groove`, `ridge`, `inset`, `outset`, `none`; the last four shaded lighter and
darker than the color as Chromium shades them, and `double` solid below 2.25 points), or the shorthand `borderWidth: "1 solid #ddd"`; each side on its own with
`borderTop`, `borderRight`, `borderBottom`, `borderLeft` (the same shorthand) or their `Width`,
`Color` and `Style` longhands; `borderRadius` and the four corner properties such as
`borderTopLeftRadius`; `backgroundColor`; `opacity` (0–1). A side
without a border paints nothing.

**Gradients and shadows.** `backgroundImage` paints one CSS gradient over `backgroundColor`,
inside the same rounded box: `linear-gradient()` with an angle in `deg`, `to` a side or a corner
(`"linear-gradient(90deg, #0ea5e9, #6366f1)"`), or `radial-gradient()` with `circle` or `ellipse`
`at` a position in percentages or keywords (`"radial-gradient(circle at 25% 75%, #ffffff,
#e2e8f0)"`). It holds 2 to 16 stops, each a CSS color with an optional offset from `0%` to `100%`;
a color's alpha fades its stop. The gradient covers the border box, and a view split across pages
starts it again on each part. `boxShadow` takes up to 4 outer shadows written as CSS `box-shadow`,
the first on top: an x and a y offset, an optional blur from 0 to 64 and an optional spread, in
points, and a color before or after them (black when omitted), as in
`"0 4pt 12pt rgba(0, 0, 0, 0.25), 0 1pt 2pt #0000001a"`. A shadow follows the box's corner radii,
grown by its spread, is never painted under the box, and is painted whole around each part of a
box split across pages. Blurred shadows are mask images shared by every shadow of the same size,
with fewer pixels per point the wider the blur (2 at most, a quarter at least). A document's masks
share 4,000,000 pixels: a new mask that would pass them is made at half or a quarter of its
resolution, and a blurred shadow whose mask passes them even then is left out, the document still
rendering, and reported by `check` as `shadow_budget`. Use fewer distinct shadow sizes to stay
within it. `none` is no shadow; `inset`, other units and other
images (`url()`, `conic-gradient()`, `repeating-*`) are refused. Neither is inherited, and a
document that sets neither renders as before.
[`spec/fixtures/paint.document.json`](../spec/fixtures/paint.document.json) shows a card with a
gradient header, a blurred shadow and an SVG logo with a gradient fill.

**Text.** `fontFamily`, `fontSize`, `fontWeight` (100–900 or `normal`, `bold`, `semibold` …),
`fontStyle` (`normal`, `italic`), `textDecoration` (`underline`, `line-through`), `color`,
`tabSize` (a number of spaces, default 8, or a length such as `"24pt"`),
`letterSpacing`, `lineHeight` (a bare number or a percentage is a multiple of the font size and is
inherited as a multiple, as in CSS; a length such as `14pt` is absolute; the extra height is
shared above and below the glyphs), `textAlign` (`left`, `right`, `center`, `justify`),
`textDirection` (`ltr`, `rtl`), `orphans`, `widows`. The inherited `textDirection` sets the base
direction of each paragraph independently of alignment.
The inherited `textAlignLast` aligns a paragraph's final line and lines before forced breaks.
It takes the same values as `textAlign` or `auto` (the default), which follows the paragraph's
alignment but leaves the last line of a justified paragraph unstretched.
An inline text span may set `verticalAlign` to `top` or `bottom` to align its line box with
that edge of the containing line. The default is `baseline`. Without it, the first strong character
determines the base direction. For example, a left-aligned RTL paragraph keeps a final period
on the left even when the entire sentence is in English.

**Typography.** `textWrap` (`wrap`, the default, fills each line in turn; `pretty` chooses the
breaks of a whole paragraph together so no line is left much looser than the others; `balance`
evens out the lines of a short text such as a heading) and `hyphens` (`manual`, the default, breaks
words only at the soft hyphens U+00AD the text holds; `auto` also breaks them at the syllables of
the text's language, taken from its own `lang`, the nearest view's or the document's, so set one
of them). Words of fewer than 5 letters, or holding anything but letters, stay whole. The
document's `hyphenationExceptions` lists words that `auto` breaks only where a `-` marks them
(`["Press-jet"]`; letters only, up to 256 words of 64 characters, each once, compared without
regard to case). `fontVariantNumeric` (`normal`, `tabular-nums` so that columns of figures line
up, `oldstyle-nums`, `slashed-zero`) and `fontFeatureSettings` (OpenType features by
four-character tag, such as `{ "tnum": 1, "liga": 0 }`; up to 16 tags with integer values 0 to 99;
it wins over `fontVariantNumeric` for a tag both name) need a face that has the feature; Archivo
has `tnum`, `onum` and `zero`. `maxLines` (1 to 1000) keeps only that many lines of a text, and
the box is only as tall as the lines it keeps; `textOverflow` (`clip`, the default, or `ellipsis`)
ends the last line kept with an ellipsis when text was cut. All of these are inherited except
`maxLines` and `textOverflow`. A tagged PDF keeps the whole text of a clamped paragraph.
[`spec/fixtures/typography.document.json`](../spec/fixtures/typography.document.json) shows
`textWrap` (`pretty` and `balance`), `hyphens: "auto"` with `lang` and `hyphenationExceptions`,
`fontVariantNumeric: "tabular-nums"`, `fontFeatureSettings`, `maxLines` and
`textOverflow: "ellipsis"`.

**Images.** `objectFit` (`fill`, `contain`, `cover`, `none`, `scale-down`), `objectPosition`
(`"left top"`, `"center"`, lengths). The image property `inlineBaseline` reserves
the space below the parent font's baseline for an image in a bottom-aligned row. An image without
a `width` fills its room; with `pixelSize: true` it takes the size of its file instead, a CSS pixel
(0.75 points) for each of its pixels, shrunk in proportion when it is taller than the page. The
HTML compiler sets it.

**Lines of text and boxes.** In a row, `alignSelf: "baseline"` on a text lines it up on the
baseline of its first line, below its top padding and border; an image or an svg on the baseline
sits on its bottom. With `inlineMiddle: true`, a text, image, svg or field on the baseline sits with its
middle half the parent font's x-height above the parent's baseline, as CSS
`vertical-align: middle` places an inline box. In a row with `flexWrap: "wrap"`, a text that does
not fit beside the item before it moves below it whole; with `continueText: true` on the row it
starts in the room left on that line, and its other lines start at the row's edge, as in a
browser. One whose first word does not fit there still starts below. The HTML compiler builds a
line of text and inline images or inline-blocks this way.

**Units.** Numbers are points (1/72 inch). Strings may use `pt`, `in`, `mm`, `cm`, `px`, `rem`
(18 pt), `vw` and `vh` (of the page), `%` (of the parent) and `auto` where it makes sense.

**Colors.** Any CSS color: `#rgb`, `#rrggbb`, `#rrggbbaa`, names, `rgb()`, `rgba()`, `hsl()`.

## Fonts

| `fontFamily` | Faces embedded in the engine |
| --- | --- |
| `Helvetica` (default, also `sans-serif`) | Liberation Sans regular, bold, italic, bold italic |
| `Times-Roman` (also `serif`) | Liberation Serif regular, bold, italic, bold italic |
| `Courier` (also `monospace`) | Liberation Mono regular, bold, italic, bold italic |
| `Archivo` | Archivo 400, 600 and 700, upright and italic |

`fontFamily` may be a CSS list, `"Brand, Archivo, sans-serif"`: the first family the document has
wins. A face is chosen as CSS chooses it: the style, then the closest weight by the CSS rule. A
family without an italic is slanted; a weight or style the family lacks is reported by the layout
report as `font_substituted`.

Your own fonts, in two ways:

- **Per server:** every `.ttf` and `.otf` in the folder `PRESSJET_FONTS_DIR` names is installed at
  startup (the server, its workers and the CLI); `/v1/info` lists the families.
- **Per request:** `fonts: [{ "family": "Brand", "weight": 700, "style": "normal", "src": "<base64>" }]`
  beside `layout` (family, weight and style default to what the file says). Faces are cached by
  digest, so a font sent with every request is read once. The CLI also accepts a file path as
  `src`. A request takes at most 32 faces and 24 MiB of font files, and its faces may together
  need at most 64 MiB of shaping data (`fonts need more than 64 MiB of shaping data`); the
  largest Noto faces need under 2 MiB each. Fonts installed per server do not count.

Fonts whose license forbids embedding are refused. The Liberation faces have the metrics of the
PDF standard fonts. Text covers Latin, Greek and Cyrillic; characters a face lacks fall back to
Liberation Sans of the same weight and style, and then to DejaVu Sans for arrows, mathematical and
technical symbols, check marks and box drawing. Characters no face has are reported by the
[layout report](layout-report.md). Bidirectional shaping supports right-to-left runs when
your fonts cover the text. Check complex scripts and emoji with the fonts and reader you ship.
[Typography](typography.md)

## Structure, standards and anchors

- **`role`** places a node in the logical structure of a tagged PDF: `heading` (with `level` 1–6),
  `paragraph`, `list`, `listItem`, `label`, `listBody`, `table`, `tableHead`, `tableBody`, `row`,
  `headerCell`, `cell`, `figure`, `caption`, `section`, `quote`, or `artifact` for decoration. A
  text without a role is a paragraph, an image a figure (with `alt`), and a view without a role is
  transparent. A `listItem`'s content outside its `label` and `listBody` is tagged as its body, a
  run of other content in a `list` becomes one item, and a `listItem`, `label` or `listBody`
  outside a `list` is placed in one. Headings also become the PDF's bookmarks, tagged or not.
  Set `lang` on a view, text block or inline text node to override the document language for that content.
  A `headerCell` can specify `headerScope` as `row`, `column`, or `both` (default `column`).
  Set `columnSpan` when the cell's layout spans multiple columns. This property describes the
  logical table; under `autoTableColumns` (below) the cell also takes the width of the columns it
  spans. Native row-spanning cells can similarly declare `rowSpan`. A `headerCell` can supply a
  `tableHeaderId`. Specify associations with `headers`, an array of IDs that must resolve inside
  the same logical table.
- **`sharedColumns: true`** on a view whose children are rows lines up content-sized columns
  across them: a child of a row with `sharedColumn: n` (a view or a text) starts at the widest
  content of column `n` in any row, as a CSS grid sizes an `auto` track, while the rows still
  break between pages. The HTML compiler writes it for `auto` grid tracks.
- **`autoTableColumns: true`** on a view whose children are rows sizes their columns as
  Chromium's automatic table layout does (`table-layout: auto`). Each child of a row with
  `sharedColumn: n` that spans one column is measured once, at its narrowest content (its
  longest word) and its widest (no line breaks); a child with `columnSpan` takes the columns it
  spans. When the widest content of every column fits, each column takes it and a share of the
  room left over in proportion to it; short of room, each column gives up room by how much wider
  than its narrowest content it is, and never goes below that, so a word wider than the table
  overflows it instead of being cut. When no column has any content, the columns share a
  view's `width` equally. A view without a `width` is as wide as its widest content (measured
  once), as a browser sizes a table with `width: auto`: give it `maxWidth: "100%"` to stop at
  its room, and `alignSelf` to place it. A child over one column may state a width for its
  column with **`columnWidth`** (points), as an HTML cell's `width`: the column's widest is the
  largest such width, and never less than its narrowest content. Columns without one take the
  room left over and give up room first, while stated columns keep their width; when every
  column states one, they grow and shrink in proportion to it. It may ask for a part of the
  table instead with **`columnShare`** (a percentage, above 0 and at most 100), as an HTML
  cell's `width: 25%`: the share is of the whole table and holds the cells' padding and
  borders, it wins over a `columnWidth` in the same column, and a column is never less than its
  narrowest content. A view without a `width` is then as wide as its content needs for the
  shares to hold, up to its room; in an item of a flex row or a grid, or in a table's cell, it
  does not widen them for its shares. Shares past 100 in all are cut to it in column order. The
  HTML compiler writes `autoTableColumns` for a `table-layout: auto` table whose columns have
  no stated width or widths in points, or percentages in a table without a width, with
  `columnWidth` and `columnShare` for those widths. Without it, rows lay out as ordinary flex
  rows.
- **`tableColumns`** on a view with `wrap: false` lays out its `row` children on shared tracks.
  Each row contains `cell` or `headerCell` children. Use positive weights, point lengths such
  as `"96pt"`, or percentages such as `"30%"` for the tracks. Cell spans determine their
  positions. The view stays together across page breaks. On its own, a group makes a weighted
  column no narrower than its own longest word; in a view with `autoTableColumns`, the weighted
  columns of every group are measured over the whole table instead, as `autoTableColumns` sizes
  them, so the groups line up. A cell with `columnSpan` then widens the weighted columns it
  spans when they are narrower than its content. Columns in points or percentages keep their width.
- **`conformance`** on the document asks for `pdf-a-2b` (archiving: embedded output intent, XMP
  and identification), `pdf-ua-1` (accessibility: a tag tree in reading order, with repeated
  headers, footers and watermarks as artifacts) or both. PDF/UA needs `title` and `lang`, PDF/A
  needs `created` (the engine reads no clock; the CLI fills in today). A part of a paragraph or
  table on each page stays one element. The [layout report](layout-report.md) lists what is
  missing before rendering. Merged PDFs carry no conformance claim.
- **`pdf-ua-2`** opts into the PDF 2.0 accessibility profile. It requires a title, language and
  alternative text for figures. Bookmarks and internal links target tagged headings. Use
  `id` on a heading to name the destination. Combine it with `pdf-a-4` for archival output,
  or `pdf-a-4f` when attaching associated files. Archival output currently refuses interactive
  fields. Verify machine-checkable rules and review reading order with assistive technology before
  delivering a document.
- **`id`** names a node: the layout report's `anchors` say on which page and where it was placed,
  and the PDF carries it as a named destination. Name a signature line `sig:tenant` to place a
  signature box there without hidden text markers.
- **`href`** on text makes its spans clickable in regular PDFs. It accepts an absolute
  HTTP(S) URL or `#id` for a named destination. PDF/UA uses tagged link annotations.
  Internal links in PDF/UA-2 target headings.

## HTML

`/v1/html`, `pressjet render page.html` and `pressjet compile page.html` (which prints the
native document) read print HTML and CSS and compile it into this format, then render with the
same engine. See [HTML](html.md) for what the compiler reads.

## Generated page content

`pressjet compile` preserves the generated content from the
[HTML paged-media features](html.md#generated-content-for-paged-documents) in native JSON.

- A flow `text` or `view` can set `namedStrings` to a list of name and text
  pairs such as `[["chapter", "Installation"]]`. The first fragment of that
  node assigns the strings.
- The only child of a fixed, absolutely positioned margin box can be an
  empty `text` node with `marginContent`. Its parts are strings,
  `{"counter":"page"}`, `{"counter":"pages"}`, or objects like
  `{"string":"chapter","select":"first"}`. Selection also accepts
  `start`, `last` and `first-except`.
- An empty inline `text` child can use `pageTarget` or `textTarget` with a
  destination ID and no leading `#`. It resolves to the final destination
  page or the destination's ordinary text. A `leader` property on an empty
  inline `text` child supplies a single character to repeat across the line.
- For footnotes, a page holds a fixed, absolute, empty view with
  `footnoteArea: true`. An inline `text` child with `footnoteCall` holds the
  call's text in that property and one body `text` node in its children.
  Use `footnoteBlock: true` to keep the citing block together. Use
  `role: "note"` on the body for tagged PDFs.
- A note stands on the page of its call, in columns too: a page ends before the first line whose
  note has no room below it, and that line starts the next page. A text note taller than a page
  goes on, on pages of its own, when it is the only note called on its page. The document is
  refused with `invalid_document`, "A footnote and its citation do not fit together on a page",
  when a page would have to end before its first call: the notes called by what would fill the
  page are together about as tall as the page, or the first line calls more than fits below it.
  Use fewer or shorter notes, or start a new page between them.

A page can set `pageReset` to initialize the logical page counter. Its
`pageGeometry` overrides can change physical dimensions and padding
for matching margin masks while keeping the printable width fixed. In Chromium
pagination, masks may also widen or narrow the printable area. Flowing text
resumes at the new width when a paragraph spans those pages.
A fixed margin view can use `pageMask` and `runningContent`. An in-flow
zero-height view with `runningName` holds the styled element to place
in that margin. Use `breakSide` on a block to require its first fragment
on a left or right page.

An inline note reference can set `endnoteReference: true`. Add one
empty `endnoteArea: true` view after the citing pages to place the deferred
bodies. PressJet tags and links the calls and bodies in both directions.

## Text layout

Lines break at Unicode line-break opportunities. By default each line is filled in turn
(`textWrap: "wrap"`, First Fit); `textWrap: "pretty"` plans a whole paragraph at once to even out
the spaces, and `"balance"` narrows a short text so its lines come out about equally long.
Words break at the U+00AD soft hyphens in the text, and with `hyphens: "auto"` also at the
syllables of the text's language (English and Spanish among the languages the hyphenation patterns cover; a language without
patterns breaks nowhere new). A wider token can break at a shaping cluster boundary, and `justify`
spreads eligible spaces on non-final lines. `check` reports `loose_line` where a justified line's
spaces stretch too far and `hyphens_without_language` where `auto` has no language to use. A
document that sets none of these properties breaks and renders as before. See
[shaping, bidi and composition](typography.md).

## Limits

Each server sets its own limits (`GET /v1/info` reports them). The defaults: 200 pages, 20,000
nodes, nesting 32 deep (a group with `tableColumns` is not counted as a level), 24 million
image pixels, 100,000 characters per string, numbers within ±100,000.

## Coming from react-pdf

The native format uses familiar document, page, view and text nodes. The
[react-pdf adapter](guides/browser.md#render-framework-components) maps a supported subset.
When migrating, check these differences:

- Line breaking fills each line in turn by default (react-pdf uses Knuth–Plass with English
  hyphenation), so a paragraph can break at different words. Set `textWrap: "pretty"` and
  `hyphens: "auto"` (with a `lang`) to plan the whole paragraph and divide words at syllables.
- Rows stay whole across page breaks when they fit on the next page; react-pdf splits them.
- Standard fonts are embedded (with the same metrics), so PDFs are slightly larger and look the
  same everywhere.
- The layout format uses its own node types for links and fillable fields. It does not accept react-pdf `Svg`, `Canvas` or `Note` nodes.
- Rendering is deterministic: the same document gives the same bytes (no creation date is written
  unless the document states `created`).

## Fillable fields

Place a `field` inside a page or an untransformed, non-repeating view. Give it a name,
a label, a kind, and a width and height of 8 to 750 points or a percentage of the
containing box. Names use letters, digits, hyphens
or underscores. Field labels support Unicode. Text values and option labels use WinAnsi
for editable appearances, including accents such as `é` and `ñ`. Text that does not fit
the widget is clipped in its initial appearance.

| Kind | Value |
|---|---|
| `text`, `multiline` | String of up to 200 characters. Multiline accepts line breaks. |
| `checkbox` | Boolean. |
| `radio` | Boolean per widget. Use the same name, group `label` and flags. Give each widget a distinct `option` identifier and use `optionLabel` to name it for assistive technology. At most one widget can be selected and at most one can be the default. |
| `dropdown`, `listbox` | An option's export string. A listbox with `multiple: true` takes an array of export strings. Supply 1 to 100 `options` as strings or objects with `value` and `label` keys. For list boxes, optional `skipRows` (0–1000) leaves empty rows before the option in the initial appearance without adding selectable entries. An optional `groupLabel` prints a group heading before the indented option. Use an empty string to continue that group. |
| `signature` | Omit the value. A compatible PDF reader can sign the field. |

If export strings repeat, set `selectedIndices` to the zero-based option indices corresponding
to the initial values, including for single selection. Without indices, use unique export strings.
For an explicit list viewport, `listRows` contains each option index once in order, interleaved
with headings (strings) or blank rows (null). Headings never become selectable PDF options.
The initial viewport scrolls far enough to show the last selected option.

Set `readOnly` and `required` to apply reader flags. `defaultValue` sets the reset
value independently from `value`. Supplying just one uses it for both.
A text or multiline field can carry a `placeholder` drawn while the field is empty,
in `placeholderColor` (three RGB components, grey `#757575` by default); it is never the
field's value. The HTML compiler writes an input's `placeholder` attribute, and the mask
Chromium prints in an empty date or time control (`mm/dd/yyyy`), in the text colour.
`appearance` accepts `fontSize`, `fontFamily` (`Helvetica`, the default, or `Courier`),
`borderWidth`, `borderRadius`, `backgroundColor`, `borderColor`, `textColor` and `accentColor`.
Colors are three RGB components between 0 and 1. `borderRadius` rounds the field's corners, and
half the field or more draws a circle. With `accentColor`, a checked checkbox is filled with it
and drawn with a white check mark, and a checked radio button's ring and dot are drawn in it. `paddingLeft` (3 points by default) sets where the text starts. With
`lineHeight` and `baseline`, the text is set as lines of that height with the baseline that far
below the top of each: a one-line field's line is centred in the field, and a multiline field's
lines and a list's options, each one line tall, start `paddingTop` below its top. The HTML
compiler sets these as Chromium draws its controls. The optional `paddingRight` reserves
space on the right of the text appearance. For multiline Courier appearances, `wrapText`
enables soft line breaks. The PDF value retains tabs and explicit line breaks.
Multiline placeholders can span several lines. `letterSpacing` sets the spacing in points
and `textTransform` accepts `uppercase` and `lowercase` for the appearance. Setting
`transparentText` to true hides the ink while keeping the text and value in the PDF.
On each page, positive `tabIndex` values sort widgets before unordered widgets. Pages
with explicit tab order use PDF 2.0 annotation-array order. A field with `alignSelf: "baseline"`
in a row aligned on baselines has its baseline where Chromium puts a control's: a one-line
field's is its text's, a multiline field's its bottom, a list's 3 CSS pixels (2.25 points) above
its bottom, and a checkbox's or radio button's its bottom, its bottom margin hanging below. With
`inlineMiddle: true` it sits with its middle half the parent font's x-height above the baseline
instead, as an image does.

A field that passes an edge of its page is refused. With `shrinkToFit` on the document it is cut
there, except a `signature`, which still is refused.
```json
{
  "type": "field",
  "properties": {
    "name": "applicant",
    "label": "Applicant name",
    "kind": "text",
    "required": true,
    "style": { "width": 180, "height": 22 }
  },
  "children": []
}
```

Fields are available in default PDF output and the `pdf-ua-1` and `pdf-ua-2` profiles.
With PDF/UA, fields take their place in the structure tree and tab in the document's
logical order. Explicit `tabIndex` values must agree with that order. Give every field
a meaningful label. Readers vary in editing, keyboard navigation and signing support.

In Rust, `export_form_values` reads field values from PDF bytes. `import_form_values`
takes a partial `{"version":1,"values":{...}}` map and returns a new PDF after all
requested changes pass validation. Use qualified names such as `applicant.address`
for hierarchical forms. A checkbox is a boolean, a radio value is an option identifier
or `null`, and a multiple-selection list returns an array of export strings.
The import uses each button's existing on/off appearances. Text and choice editing
supports PressJet's WinAnsi default appearances and compatible external forms. PressJet
embeds a WinAnsi font and includes its Unicode mapping for PDF/UA appearances. Unsupported appearances, XFA and changes to read-only values return typed errors.

`flatten_form` paints saved widget appearances into an unsigned PDF and removes the
form while retaining other annotations. In a tagged PDF the static fields keep their
place in the reading order and carry `PrintField` attributes. Missing appearances,
widget relationships the engine cannot preserve, and signed or protected inputs cause
an error. Run the [native example](../crates/pressjet-engine/examples/acroform.rs) to
render, fill and flatten a form. From the CLI, `pressjet form flatten input.pdf output.pdf`
writes to a new file.

Reading, filling and flattening refuse an encrypted PDF with `FormError::InvalidPdf`, even
when its user password is empty. Decrypt it first, for example with
`qpdf --decrypt in.pdf out.pdf`.

```sh
cargo run -p pressjet-engine --example acroform -- ./target/form-example pdf-ua-2
```

## Associated files

`pdf-a-3b` and `pdf-a-4f` take a `created` date and one to eight `associatedFiles` on the
document. Each entry has a plain `name`, a `mediaType`, a human-readable `description`, a
`relationship` of `source`, `data` or `supplement`, and a `base64` payload. The decoded
files share a 2 MiB limit. The native HTML API also accepts `associatedFiles` when requested
with one of those profiles.

[Associated files in PDF](https://pdfa.org/files-inside-pdf)
