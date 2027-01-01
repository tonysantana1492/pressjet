# HTML

PressJet prints HTML with the same engine as JSON documents. The HTML and its print CSS are
compiled into the [native document format](document-format.md), then laid out, paginated and
written like any document: the same rendering pipeline, font resources, diagnostics and supported PDF profiles.

```bash
pressjet render lease.html -o lease.pdf      # images and font files beside it are read
pressjet check lease.html                    # errors before warnings and print information
pressjet compile lease.html > lease.json     # the native document, to keep as a template
```

Over HTTP, `POST /v1/html` takes `{ "version": 1, "html": "…" }` with optional `stylesheets`,
`images` (names mapped to base64), `omitImages`, `fontFamily` (the default family), `fonts`,
`profile` (`pdf-ua-1`, `pdf-ua-2`, `pdf-a-2b`, `pdf-a-3b`, `pdf-a-4`, `pdf-a-4f`),
`conformance`, `created` and `lang`. For accessible PDF 2.0 archival output, send
`"conformance":["pdf-ua-2","pdf-a-4"]` with a document title, a language and a creation date. `POST /v1/check` takes the
same body and answers with every finding at once. The server fetches nothing by default.

## Matching browser headers

Set `"browserMargins": true` on an HTML request to print running elements
in their original position and omit margin content set by a single
`element()` or `string()` function. Literal margin text and page counters
still print. This matches browsers without running headers and works
independently of pagination. Leave the option off to repeat the headings
and named strings supported by Pressjet. Use the same option for checking
and rendering the document.

## Choosing a pagination mode

Set `pagination` at the top level of the HTML request. Use the same value
for `POST /v1/check` and `POST /v1/html`. It applies to one document and
can be combined with Puppeteer print options.

```json
{
  "version": 1,
  "html": "<h2>Summary</h2><p>Quarterly results</p>",
  "pagination": "chromium",
  "options": { "format": "A4" }
}
```

| Mode | How PressJet chooses page breaks |
| --- | --- |
| `smart` (default) | Keep titles with their descriptions and prefer whole short paragraphs. Leave a completed table intact when a kept approval needs its own page. |
| `chromium` | Follow CSS fragmentation without these editorial preferences. A four-line paragraph can split two and two. A request to avoid a break before an approval may carry the last table row with it. |

Both modes use the native PressJet engine. Selecting `chromium` does not
launch a browser. Forced page breaks still take priority. Fonts,
metrics and unsupported CSS can cause differences from Chromium. Check
the page count in the selected mode before specifying `pageRanges`.

```bash
pressjet check report.html --pagination chromium --json
pressjet inspect report.html --pagination chromium
pressjet render report.html --pagination chromium -o report.pdf
```

## HTML recovery

PressJet parses the input as a complete HTML document with html5ever. A second
`<body>` start tag adds missing attributes to the existing body and keeps
the original values for attributes already present. Content after a stray
`</html>` can still belong to that body. A section closes an open paragraph,
and a table with direct rows gets an implicit `tbody`. Include
`<!doctype html>` for standards mode, where a table also closes a paragraph.
In quirks mode a table can remain inside it.

## Checking page boundaries

The native engine checks the pages it paints. A successful HTTP response carries
`X-PressJet-Layout: ok` or `X-PressJet-Layout: error`. The latter means the PDF
has a layout error such as content extending outside the page. Send the same
request to `/v1/check` for the affected page, location and suggested fix.
Warnings alone leave the header at `ok`.

Send `X-PressJet-Strict: true` to `/v1/html` to get HTTP 422 with
`layout_invalid` in place of a PDF with layout errors. This also applies when
the PDF came from the render cache. Strict mode requires the native engine.

A normal-flow block body with visible vertical overflow continues across
pages even when screen styles set `html, body { height: 100% }`. Shorter
body heights act as minimums when there is more content.

Use `tr { break-inside: avoid }` to keep a table row together when it fits
on a fresh page. A taller body row can split across pages. Repeating table
headers and footers must fit on each page. When a chain of blocks with
`break-after: avoid` begins a page and the next paragraph cannot move with
them, the engine can relax `orphans` and `widows` to fit its first lines.
See [CSS Fragmentation §4.4](https://www.w3.org/TR/css-break-3/#unforced-breaks).

## Binary images

Use `multipart/form-data` on `POST /v1/html` to send JPEG, PNG, WebP, GIF or SVG files as binary
parts. Put the JSON request in the text field `request`. Use each image's exact
`src` as its file field name. A field name can be a relative path such as
`photos/kitchen.jpg`. Its segments may contain letters, digits, dots, hyphens
and underscores. An attachment name must be unique, including names in `images`.

```bash
curl --fail-with-body http://localhost:8080/v1/html \
  -H "Authorization: Bearer $PRESSJET_API_KEY" \
  --form-string 'request={"version":1,"html":"<img src=\"photos/kitchen.jpg\" alt=\"Kitchen\">"}' \
  -F 'photos/kitchen.jpg=@kitchen.jpg;type=image/jpeg' \
  -o report.pdf
```

Multipart uses the native engine and accepts up to 64 binary attachments in total,
including resources resolved through `assets` or `fetch`. The full body follows
`PRESSJET_MAX_REQUEST_BYTES` (20 MiB by default). Native JSON and multipart
manifests use the configured limit, with tenant plans able to lower it.
Binary photos count toward `PRESSJET_MAX_PIXELS` just like inline images;
a repeated image is charged once per document by its decoded file digest. For example, 24 images of 2000 by
1500 pixels need a budget of at least 72 million pixels. When that load is
expected, size the worker memory and set `PRESSJET_MAX_PIXELS` accordingly.
The server admits up to one in-flight binary upload or render per worker.

## What the compiler reads

- **The cascade.** Browser defaults (margins of paragraphs and headings, list indents, bold
  headings, `body { margin: 8px }`), `<style>` elements, `stylesheets`, `style` attributes,
  specificity, `!important`, inheritance, `inherit`. Selectors: type, class, id, attribute,
  substring attributes (`^=`, `$=`, `*=`), subsequent sibling (`~`),
  descendant, child, `:first-child`, `:last-child`, `:only-child`, `:first-of-type`,
  `:last-of-type`, `:nth-*(an+b)`, `:empty`, `:not()` with a list of supported
  selectors, `:is()` and `:where()` lists of compound selectors, and `:has()` with
  descendant or child (`>`) selectors. Pseudo-elements: `::before`, `::after`, `::marker`
  (style and `content` of list markers), `::first-letter` and `::first-line` (the first line is
  set in its own style and broken there, as Chromium does).
- **Boxes.** Block flow with collapsing margins, inline formatting with nested spans, `<br>`
  (with its old `clear` attribute, or the property, it goes below the floats),
  white-space collapsing, `display: flex` with its properties (an item of a column is no
  shorter than its content, and a column breaks across pages as in Chromium, with a margin at
  the break split between the pages, and an item after the break no higher than it was before
  it), `display: grid` (below), flex `order`, `display: inline-block` boxes in a line, `position`
  (`absolute`; `fixed` repeats on every page), widths, heights, `box-sizing`, margins, padding,
  borders on each side, radius, background colour, opacity, `visibility`, `transform`, and
  `aspect-ratio` (`16 / 9`, `1`, with or without `auto`), kept as the native `aspectRatio`, so the
  missing side follows from a width or height in points or percentages. Hidden text is left out
  of the page, so it cannot be copied or found.
- **Grid.** `display: grid` and `inline-grid` compile to the engine's own grid (`display: "grid"`
  in the [document format](document-format.md)). The compiler reads `grid-template-columns` and
  `grid-template-rows` (lengths, percentages, `fr`, `auto`, `min-content`, `max-content`,
  `minmax()`, `fit-content()` of a length, and `repeat(n, …)`, which it writes out track by
  track), `grid-template-areas`, `grid-auto-columns` and `grid-auto-rows` (one track each),
  `grid-auto-flow` (`row`, `column`, either with `dense`), `gap`, `row-gap` and `column-gap`, and
  on the container `justify-content` and `align-items`; on an item, `grid-row`, `grid-column`,
  `grid-area` and their `-start` and `-end` longhands (line numbers, negative ones counted from
  the end, `span N`, `auto`, and the names of areas, also as `name-start` and `name-end`, which
  become line numbers), and `align-self`. As in CSS, `justify-content: normal` stretches `auto`
  tracks, a `1fr` track is never narrower than its longest word, and an item stretches over its
  row unless `align-items` or `align-self` says otherwise. A grid with `subgrid`, `masonry`, named
  lines (`[name]` in a template, or an item on a line no area names),
  `repeat(auto-fill | auto-fit, …)`, a `repeat()` inside another, an implicit track list of more
  than one track, areas that are not rectangles, more than 256 tracks on an axis or more than
  4 096 items is laid out as before, as rows of its column tracks (each item spanning the columns
  its `grid-column` asks for, rows of points keeping their height), and reported as
  `html-grid-fallback` with the reason. A grid taller than the page breaks between its rows, as
  in Chromium: an item is cut only when its row is taller than a page, and `break-before: page`
  on an item starts its row on a new page. An item that starts the next page keeps its top
  margin, and so does what is inside it, as in Chromium. The native grid does not read `order` on grid items
  (they are placed in source order), `justify-items`, `justify-self`, `place-self`, the inline
  half of `place-items`, `align-content` and `place-content`, or the `grid-template` and `grid`
  shorthands: write the longhands.
- **Columns.** `column-count`, `column-width` and `columns` on a block compile to the engine's own
  columns (the view property `columns` in the [document format](document-format.md)), with
  `column-gap` or `gap`, `column-rule` and its longhands, and `column-fill`; `column-span: all` on
  a block directly in the columns spans them. The `-webkit-column-*` names Chromium takes are read
  too. As in CSS, a flex or grid container, a table or an inline element is never made into
  columns, though an inline element that floats or is out of the flow is a block and can be. A
  browser draws a `column-rule` between the tracks of a grid and the items of a flex box too;
  PressJet does not, and reports it as `ignored_css`. See [columns](#columns) for breaks and
  limits.
- **Wide content.** As in Chromium, content wider than the page, such as a table that a long
  URL widens or a `body` with a `width` past the page's, shrinks the whole document to fit, by
  one scale no smaller than two thirds. The page size, margins and `@page` margin boxes stay as they are.
  In Chromium pagination, a `white-space: nowrap` line can extend beyond its element.
  If it still exceeds the printable area after scaling, only glyphs intersecting
  that area are printed. Horizontal translations and scaling apply before the cut.
  A single nowrap line with `overflow: hidden` also clips to its own width.
  The check still reports boxes outside the sheet.
- **`calc()`, `min()`, `max()` and `clamp()`.** They are worked out in widths, heights and their
  limits, margins, padding, border widths, the offsets of positioned boxes, `flex-basis`, `gap`,
  `font-size`, `line-height`, `letter-spacing`, `word-spacing` and `text-indent`: numbers, lengths
  and percentages with `+`, `-`, `*`, `/` and parentheses. One that mixes or compares a length
  with a percentage needs the width the percentage is of, known for blocks in the flow of
  blocks, for the tables in them and for the items of a flex box in them, within their
  `min-width` and `max-width`. One that cannot be worked out, or is longer than 1024 bytes, is
  ignored and reported (`ignored_css`).
- **Text beside a box.** Text that does not fit beside an image, a control or an inline block
  starts in the room left on that line and goes on below it from the edge of the block. A box
  after a text of more than one line starts a line of its own, where a browser puts it after the
  text's last word.
- **Line spacing.** As in Chromium, each font's ascent, descent and line gap are rounded to whole
  pixels before they set a line's height (`line-height: normal`) and where its text sits in a
  taller line; the compiled document asks for this with `lineMetrics: "pixel"`.
- **Whole pixels.** As in Chromium, the corner of a page's content goes to the nearest CSS pixel,
  its width and height are rounded up, and borders, outlines and column rules are rounded down to
  whole pixels but never to zero: a `0.5pt` and a `1pt` border are both `0.75pt` wide.
- **Breaks after a hyphen.** As in Chromium, a line may break after a hyphen between a letter or
  digit and a digit, as in `E-302` or `12-34`, which Unicode's rules keep whole (also through
  `lineMetrics: "pixel"`).
- **Margins through a parent's edge.** The first and last margins in a block collapse with the
  block's own, as in a browser: a heading that starts the page sits at its own margin, not at
  that plus the `8px` of `body`. Text, padding, a border, a formatting context (`flow-root`,
  `overflow`, flex, grid, columns), generated content or, at the bottom, a height keeps them
  apart. An empty block lets them through. A percentage margin collapses too where its basis,
  the width of the box around it, follows from the page's (a block in the flow of blocks); two
  cases still add up instead of collapsing: a percentage margin whose basis only the layout
  knows (in a flex or grid item, a float, or on named pages), and a block split between named
  pages.
- **Quirks mode.** Without a doctype, as in Chromium, the default margins at the edges of the
  body and of table cells are dropped, and a table resets the font it inherits (`font-size:
  medium`, normal weight, style and line height, `white-space: normal`, `text-align: start`).
- **Gradients and shadows.** `background-image` (and the image of the `background` shorthand,
  whose colour is read as before) takes one `linear-gradient()` or `radial-gradient()`, written as
  the native `backgroundImage`: angles in `deg`, `grad`, `rad` or `turn` become degrees, `to` a
  side or a corner, `circle`, `ellipse`, `farthest-corner` and a position in percentages or
  keywords pass through, and 2 to 16 stops each take a colour (`currentcolor` is the element's
  colour) and an optional offset from `0%` to `100%` (a bare `0` is `0%`). `box-shadow` takes up
  to 4 outer shadows, written as the native `boxShadow` with their lengths in points
  (`0 4px 12px rgba(0,0,0,.25)` is `0 3pt 9pt rgba(0,0,0,.25)`); a shadow without a colour takes
  the element's colour, as browsers draw it. The blur is at most 64 pt and offsets and spread
  within 1000 pt. A gradient fills the element's border box: with a `background-size` other than
  `auto`, `100%`, `cover` or `contain` (one or two values), or a `background-position` that moves
  it by a length other than 0 (keywords and percentages leave a filling gradient in place), from
  the shorthand or the longhands, the gradient is left out and the declarations that place it are
  named. `background-repeat` changes nothing once the gradient fills the box. In the shorthand,
  one gradient layer followed by a final layer with a colour (`linear-gradient(…), #eee`) is the
  gradient over that colour. Anything else (`url()` images, `conic-gradient()`,
  `repeating-*-gradient()`, several images, offsets in lengths, colour hints, `inset` shadows,
  values past those bounds) is reported as `ignored_css`, naming the declaration, and left out.
  Both paint the element's box, so on an inline element (a `span` in a line of text, or an
  `inline-block` element without a box of its own, which is set as one) they are reported as
  `ignored_css` too. An `inline-block` with a size, padding, border, background or margin is a
  box that sits on the baseline of its text; its bottom margin hangs below the line, as in
  Chromium. A line of text, images and inline-blocks without blocks inside is aligned on the
  baselines of its texts, as Chromium lines it up: `vertical-align: middle` centres a box half
  the x-height above the baseline, `top` puts it at the top of the line, and the space beside a
  box is a space of the text's font. `text-align` places the whole line, boxes included. A text area in a line sits on the baseline, which is its
  bottom. Inline text with `vertical-align: sub` or `super`, a length or a percentage (`<sub>`
  and `<sup>`) is lowered or raised as Chromium does it, through `baselineShift`; `middle`,
  `top`, `bottom`, `text-top` and `text-bottom` leave inline text on the baseline.
- **Lengths.** Units of the viewport (`vh`, `vw`, `vmin`, `vmax`, and their `s`, `l` and `d`
  forms) are of the page area, as a printing browser takes them: `min-height: 100vh` is as tall
  as the page less its margins.
- **Text.** Font family lists, sizes (keywords, `em`, `rem`, `%`), weights, `italic`,
  `text-decoration`, `text-transform`, `letter-spacing`, `line-height`, `text-align: justify`,
  `text-indent` (lengths, percentages and hanging negative values), `word-spacing`,
  `word-break` (`break-all`, `keep-all`), `z-index` on positioned boxes, `orphans`, `widows`,
  `white-space: pre` and `nowrap`. The HTML `dir` attribute (`ltr` or `rtl`) sets the base
  direction of paragraphs and the order of table columns. CSS `direction` takes precedence.
  As in Chromium, a word too long for its line stays whole and overflows its box (the check reports
  it), unless `overflow-wrap: break-word` or `anywhere` (or `word-wrap`, or
  `word-break: break-word`) lets it break; a slash before a letter, as in a path or URL, is no
  place to break a line.
- **Typography.** `text-wrap` (`wrap`, `pretty`, `balance`); `hyphens` (`auto` breaks words at the
  syllables of their `lang`, `manual` only at soft hyphens, `none` also removes the soft hyphens
  from that element's text); `font-feature-settings` (`"tnum" 1`, `"liga" off`, a bare `"smcp"`
  is on; `normal` sets none; up to 16 four-character lowercase tags with values 0 to 99);
  `font-variant-numeric` (`normal`, `tabular-nums`, `oldstyle-nums`, `slashed-zero`, one keyword
  only). `line-clamp: N` and `-webkit-line-clamp: N` keep N lines of a text block with an
  ellipsis, as does `text-overflow: ellipsis` on a block with `white-space: nowrap` and
  `overflow: hidden` (one line). Every one of these is inherited except the clamp, which applies
  to the block that sets it and only to a paragraph, heading or list item that holds only text:
  on an inline element, a box that holds other boxes or any other element it is reported as
  `ignored_css`, naming the declaration. A declaration with a value outside this list, a malformed
  `font-feature-settings`, or `text-overflow: ellipsis` without both `white-space: nowrap` and
  `overflow: hidden` is reported as `ignored_css`, naming the declaration, and left out.
- **Lists.** Markers drawn outside as browsers draw them (disc, circle, square as shapes; decimal,
  roman and alphabetic numbers as text), signed `start` and `value`, `reversed`, and
  `list-style-position: inside`. An explicit item value resets the numbering of subsequent
  siblings. A reversed list without a start counts down from its number of list items.
  Generated `counter(list-item)` follows Chromium’s separate CSS sequence. A reset on
  the list container changes that sequence. An HTML `li[value]` changes the automatic
  ordinal. In Chromium pagination, outside markers are clipped at the printable edges.
  Allow enough list padding to keep the full marker visible. Use an explicit `start` for a reversed list with a custom counter marker.
- **Tables.** Rows as rows, cells centred in their row (`vertical-align`), `<thead>` rows repeated
  on every page and kept with the first body row, `<tfoot>` rows repeated under the last row on
  every page (`repeatAtFoot`), header and footer rows never split across pages, columns sharing
  the width in proportion to their longest content or their stated width, `colspan`, collapsed
  borders drawn once or cells spaced by `border-spacing`. In Chromium pagination,
  header and footer groups taller than a quarter of the printable area do not repeat.
  A row can use its minimum height across fragments. Use `break-inside: avoid` to
  keep a row together when it fits on a fresh page.
- **Pages.** `@page` size (named, `landscape`, or two lengths) and margins; margin boxes
  (`@top-left` … `@bottom-right`) with strings and `counter(page)` and `counter(pages)`.
  Margin box declarations honor `!important` before selector specificity and source order.
  The engine also supports running elements (`position: running(name)` placed by `content: element(name)`);
  `::before` and `::after` content with strings, `attr()` and the page counters; `break-before`,
  `break-after` and `break-inside` (and the `page-break-*` names). Print queries support
  `width`, `height`, `aspect-ratio` (width over height), `color` (8 bits per channel) and `resolution` (300 dpi),
  including their `min-`, `max-` and range forms such as `(400px < width <= 900px)`.
  They also support `orientation`, `prefers-color-scheme` (light), `monochrome` (0),
  `color-gamut` (sRGB) and `prefers-reduced-motion` (no preference). Conditions use
  the requested paper size (Letter by default), before CSS page overrides.
  Unsupported media conditions are skipped with an `ignored_css` warning.
- **Fonts and images.** `@font-face` with an embedded `data:` URL or an attached file; images
  as attachments or `data:` URLs, in blocks or in a line of text. Inline SVG shapes and paths
  render as raster images in the PDF. An inline SVG with `text` becomes a native `svg` node
  instead, so its text is set with the document's fonts and stays selectable: it may then hold
  only what that node draws (shapes, paths, groups, `use`, `symbol`, clip paths, gradients,
  `style` sheets, `text` and `tspan`; see the `svg` node in the
  [document format](document-format.md)), and an SVG with text and anything else is refused
  (`unsupported_svg`) as before. Use `aria-label` or an SVG `title` for an informative graphic, or
  `aria-hidden="true"` for decoration.
- **Structure.** Headings, paragraphs, lists, tables, header cells, sections, captions and image
  alternatives carry their roles, so `profile: "pdf-ua-1"` writes a tagged PDF from ordinary
  semantic HTML.

What it cannot honour (`filter`, unsupported selectors such as `:has(+ p)`, scripts) is
reported as `ignored_css` or `ignored_html` and left out, as a browser ignores what it does not
know. Two things stop a document: an image that is not attached (`missing_resource`) and a font
family that is not available with no generic family after it (`font_substituted`);
`onMissingResource` can let both through (see [missing resources](#missing-resources)). A family
that is not available but has a fallback is reported and the fallback is used.

Markup may nest elements at most 512 levels deep, counting `<html>` as the first level (so `<body>`
is the second and 510 nested elements fit inside it). Deeper markup stops the document with
`html_too_deep`. The parser also stops when it would create far more elements than the size of the
markup explains (more than a third of the number of bytes plus 10 000); that stops the document with
`html_too_many_elements`. It also stops past the number of elements and comments a document
within the node limit can hold: 6 per native node of `PRESSJET_MAX_NODES` (the SDK uses its
renderer's `maximum_nodes`), and never more than 500 000. Elements and comments are not native
nodes (comments, plain wrappers, `<head>`, hidden elements, inline SVG content and spans merged
into a run of text produce none); 6 is twice the most measured in real documents. These limits
are checked as the markup is read, so refused markup is not parsed in full.

The styles a document holds are bounded by the node limit too: every property declared on or
computed for an element, every attribute a structural pseudo-class (`:nth-child()`, `:not(.c)` and
the like) marks an element with, and every `var()` resolution kept counts 256 bytes plus its name
and value; generated `content` counts twice its length. A document may hold 16 000 such bytes per
native node of the limit (320 MB at the default 20 000 nodes; the documents measured use 3.7 to 11.3
KB per node). Style sheets may use at most 64 different `:nth-*()` pseudo-classes and 64 different
`:not(.class)` ones; rules past them are ignored with an `ignored_css` warning. The compiler also
stops building once it has made twice as many layout nodes as the limit allows, since the renderer
would refuse the result. Each of these stops the document with `html_too_large`. All of them scale
with the node limit, and so does the memory a document within them may need: raising
`PRESSJET_MAX_NODES` needs a proportionally larger `PRESSJET_WORKER_HEAP_MB`. The server answers
`html_too_large` as `limit_exceeded` (422). The renderer's own nesting limit for the layout (32
levels, after plain wrappers are left out) applies on top of these and is reported on its own, so
`/v1/check` shows it as a layout diagnostic.

An absolute box with a top or bottom inset, a length or a percentage, inside the page area of
the first page resolves against the initial containing block, that area, through ordinary static
block ancestors. Its placement on the page and
its original position in the pagination flow are tracked separately. Positioned ancestors,
transforms and unresolved insets keep the existing local positioning behavior.

`float: left` and `float: right` compile to the native `float` style, and `clear` to the native
`clear`: floats stack against their side, drop below one another when they do not fit, and the
text of every paragraph in the same block formatting context wraps around them line by line, as
in CSS 2. A float with no width takes its content's width. A float that fits a page never breaks
across pages: one that does not fit the room left moves to the next page with the text that
follows it. A float taller than a page is cut across pages, as Chromium cuts it. A box with
`display: flow-root`, or with an `overflow` other than `visible` or `clip` on either axis, starts
a block formatting context of its own (the native `display: "flow-root"`): it sits beside the
floats outside it instead of wrapping them, and grows to hold the floats inside it. A clearfix
(`::after { content: ""; clear: both }`) makes its box hold its floats too, those of the side it
clears. `overflow` still clips
nothing. A document without floats compiles exactly as before: `clear` and the formatting-context
boxes only reach the native document when something floats.

Some floats are not placed, and report `ignored_css` (the element is laid out where it is
written): a float in a flex or grid container (CSS does not float an item), in a table cell or a
list item, and a float written after text in its paragraph, such as an `<img style="float:right">`
in the middle of a `<p>`. A browser floats that one from the line it is in; PressJet floats it
only when it comes before the paragraph's text (inline images before it, such as a logo beside
a floated title, are taken to share its first line), so move it there. The engine holds at most
1000 floats in one block formatting context: past that, the floats that follow are laid out where
they are written, and `ignored_css` says so once. Inside block flow, margins in a
formatting context that holds a float collapse through their parent's edge, as in CSS.

### Columns

Columns are balanced as Chromium balances them, each an even share of the content when it fits, and ones taller than the room left on a page fill it and go on on the next.
In them:

- `break-before` and `break-after: column` start the next column. Beside a block that spans the
  columns, and after the last content, they do nothing. Outside columns `column` does nothing.
- `break-before` and `break-after: page` (or `left`, `right`, `recto`, `verso`, and
  `page-break-before` or `page-break-after: always`) do nothing, as in Chromium, and are reported
  as `html-multicol-page-break`. Use `break-before: column` to start a new column, or end the
  columns before the page break.
- A block that spans the columns is not in one, so `break-before: page` on it does start a new
  page, and so do page breaks between the blocks inside it. `break-after: page` on it does
  nothing, and is reported.
- A `page` name on a block that spans the columns, or inside one, starts that page, which lasts
  until the next such block, as in Chromium. In a column it does nothing.
- Chromium pagination ignores `break-before: always` and `break-after: always`. Use `page`
  with these properties, or `always` with the legacy `page-break-before` and
  `page-break-after` aliases. Smart pagination still accepts `always` outside columns.
- `break-inside` and `break-after: avoid` or `avoid-column` keep a box in one column, or with the
  next one. `avoid-page` does nothing in columns, as in Chromium.

A `position: fixed` or absolute box in columns is placed against the box that has the columns, not
against its column, and a fixed one prints once on every page that box is on. In the native
document it stands beside the columns: before them when it has a `top`, after them when it has only
a `bottom`, and that is the order a screen reader takes. It keeps the text style, the language and
the opacity of the boxes it is written in, but not their `z-index`: text in a column with a higher
one is painted under the box all the same. An absolute box inside a positioned block of a column
stays there with it.

What the columns do not do is reported:

- Columns inside columns are laid out as one column (`html-multicol-nested`).
- A page break inside columns is ignored (`html-multicol-page-break`).
- A block with `column-span: all` inside another box of the columns stays in its column, where a
  browser spans it out of plain blocks (`html-multicol-span-nested` names it). Make it a direct
  child of the element that has the columns.
- A fixed or absolute box that would be outside the columns but has no offset on one axis (neither
  `left` nor `right`, or neither `top` nor `bottom`) takes that place from the text around it, so
  it stays in its column and is placed against that, once (`html-multicol-position`). Give it an
  offset on each axis, or make it the first child of the columns. An absolute box with no offsets
  at all stands where it is written, as in CSS, and is not reported.
- A fixed box with a `top` or a `bottom` and neither `left` nor `right`, as many footers are, does
  leave the columns, and prints on every page from the left edge of the box that has them. Where
  a browser may place it elsewhere, because text comes before it or a box around it is indented,
  it is reported too.
- `::before` and `::after` are set as text of their element, not as blocks: `column-span: all`, a
  column break and columns on them are ignored (`ignored_css`).
- Columns on a footnote or an endnote, or inside one, are ignored (`ignored_css`): a note holds
  only lines of text.
- `ignored_css` reports a `column-count` above 32 (laid out as 32), a percentage `column-gap`
  (read as one em), a `double`, `groove`, `ridge`, `inset` or `outset` rule (drawn solid), a rule
  in a system color such as `CanvasText` (drawn in the text's color), a `column-width` or a rule
  with `calc()`, and a value with a unit the compiler does not read (`vw`, say).

A `column-width` so narrow that more than 32 columns fit makes 32, which is not reported. Nor is
this: a text field, a text area or a list in the flow of a column is at most as wide as the column,
and in a table, a grid, a float or another box sized by its content it shrinks to half the column if
it must. A browser lets it cover the next column or leave the page, which cuts it. That can still
happen to a control with a `max-width`, with a `min-width`
wider than the room, or out of the flow, in a table whose stated width is wider than its column,
beside a label wider than what is left, by the padding and
border of a control that does not have `box-sizing: border-box`, or where the columns leave the page.
`column-fill: auto` fills the first column first when the element has a `height`, a list item or a
caption too. With only a `max-height`, everything goes in the first column, at the width of one
column, as in Chromium, and the margin at the end of the column is left out. Without either the
columns that fit the page are balanced, where Chromium fills them to
the foot of the page, and on a table cell, whose height is only its least, they are always
balanced, where Chromium puts everything in the first; both are reported as `ignored_css`. A box
sized by its content (a float without a width, say) takes the room it has when it holds columns.

Text and images inside `<a>` can link to an HTTP(S) URL or a named destination in the PDF.
For repeated HTML IDs, the first occurrence is the destination and CSS still sees all IDs.
PDF/UA output uses tagged link annotations. PDF/UA-2 internal links target headings.

## Generated content for paged documents

Open the [field guide in the Playground](https://pressjet.dev/playground/?mode=html&example=field-guide)
to render an A5 manual with roman-numbered front matter, a generated contents page, running
chapter titles, footnotes, "see page" references, chapters that start on a right-hand page and a
landscape specification sheet. Rename a chapter or add a paragraph and watch the contents, the
references and the blank pages follow. Use **Open file** to try your own self-contained HTML; the
Playground renders it in the browser. You can also
<a href="https://pressjet.dev/assets/playground/examples/html/field-guide.html.txt" download="field-guide.html">download the sample HTML</a>
and render it locally:

```bash
pressjet render field-guide.html -o guide.pdf
```

Use `string-set` on a block heading and `string()` in a page margin box. The string can
combine quoted text, an attribute and `content()`. The margin box supports the first,
start, last and first-except selections, and carries the previous value onto pages
without a new assignment.

```css
h2 { string-set: section content(); }
@page { @top-right { content: string(section, first) " · " counter(page); } }
a.page::after { content: " (see page " target-counter(attr(href), page) ")"; }
a.toc::before { content: target-text(attr(href)); }
a.toc::after { content: leader(dotted) target-counter(attr(href), page); }
.note { float: footnote; footnote-policy: line; }
@page { @footnote { border-top: 1pt solid #999; padding-top: 6pt; } }
```

References accept local IDs. A missing rendered destination is a layout error.
`target-text()` reads ordinary text, including nested spans in headings. A leader takes the
available room on its line and supports `dotted`, `solid`, `space` or one printable ASCII
character. Page references are resolved again when their final text affects pagination.

An in-flow footnote has a numbered call and a body at the bottom of the page. Use
`::footnote-call` and `::footnote-marker` with quoted text and `counter(footnote)` to format
the markers. The default placement moves the citation line when needed.
Use `footnote-policy: block` to move the citing text block as a unit when possible.
A text note taller than a page goes on, on pages of its own, when it is the only note called on
its page. Notes that cannot share a page with their calls refuse the document
(`invalid_document`), in columns too: [when](document-format.md#generated-page-content). Shorten
them, or use endnotes. Keep note bodies to inline text and links. A form control in a note is not
drawn: any text inside it is set, with a warning (`unsupported_footnote`). The footnote area
supports a top border and vertical padding.

Use `position: running(name)` with `element(name, first)`, `start`, `last`, or
`first-except` to update styled artwork and text in a margin. The renderer selects
the first assignment by default when several elements share the name. A single
element used through `element(name)` keeps its original repeated placement.

A `page` name on a block starts a new page when the name changes. An `@page name`
rule can set the named section's size, margins and margin boxes independently.
Combine names with `:first`, `:left`, `:right` and `:blank`. Page selectors may
change geometry when the printable width stays the same. In Chromium pagination,
the printable width may also change between pages. A paragraph that crosses
the break reflows its remaining text at the new width. Chromium pagination
treats `left`, `right`, `recto` and `verso` as forced page breaks without
inserting a blank page. In smart pagination, `break-before` with a requested
side inserts a blank page when needed, and `:blank` styles that page.

For section numbering, set `counter-reset: page` with its initial number in the
named `@page` rule. Use `counter(page, lower-roman)` in front matter and an optional
style argument on `target-counter()` for a matching printed reference. Ordinary
element counters accept reset, increment and set. Use `counters()` and
`target-counters()` for hierarchical numbering. For a list of figures or tables,
link to caption IDs and combine `target-text()`, `leader()`, and
`target-counter()`. Headings and captions are tagged destinations in PDF/UA-2.

PressJet also accepts `float: endnote`, `::endnote-call`, and `::endnote-marker`
as HTML print extensions. It adds a notes section at the end, styled by
`@page endnotes`. Set `data-endnote-title` on `html` to change its heading. Calls
and note markers link to each other for both footnotes and endnotes.

## How close it is to Chrome

A synthetic lease set (a notice, an addendum and three leases of 10 to 47 pages, in
[bench/leases](../bench/leases/README.md)) is rendered from its print HTML and compared with
Gotenberg (Chromium) by poppler: same text word for word, same page count, and every page
starting at the same word, in all five documents. Over HTTP (median of 7 requests), the 20-page
lease took 53.22 ms from the same HTML against 284.11 ms in Gotenberg, and the 47-page lease
116.16 ms against 405.55 ms, with a peak of 22.44 MiB against 569.25 MiB.

A `table-layout: auto` table whose columns have no stated width (no `width` on a cell, no
`width` attribute), or widths in points or pixels, is sized as Chromium sizes it: the compiled
table sets `autoTableColumns`, and each column takes its widest content when it fits, or gives
up room by how much wider than its longest word it is when it does not. A stated width becomes
the cell's `columnWidth`, its padding and border added unless `box-sizing: border-box` (a
`col`'s width is the whole column's): the
column keeps it while columns without one take the room left over or give up room first, and
content that cannot be narrower, such as a nested table with a set width, widens it. Without a width, the table is as wide as its content
up to the room it has. Percentage widths in such a table become the cells' `columnShare`: as in
Chromium, the table is as wide as its content needs for the percentages to hold, not as wide as
the page. A cell over a column with a percentage and one without, but not over the whole table as
a title is, leaves the table to the estimate below. This also applies to nested tables and to `table-layout: fixed`
when the table width is automatic. A table with `width: 100%` fills the available width.
A word wider than the table overflows it, and the page shrinks to fit.
A table with `rowspan` is sized so too, and its columns line up in every row, also when some
columns have a stated width; only the part of a table beside a float, which Chromium moves
below it, has other columns than the part under the float. In Chromium pagination, simple rows with specified cell heights and collapsed
borders can split at the page edge, keeping the spanning cell's content on its first
fragment. Other groups joined by a `rowspan` stay together and must fit on one page. A `table-layout: fixed` table with a
width takes its column widths from its `col` elements and its first row, and shares what they
leave equally among the other columns, as Chromium does; a word wider than its column passes it.
Other tables (percentage columns in a table that has a width or a `rowspan`) estimate a shared width from text
and declared inline image widths or width limits, so their column widths and page breaks can
differ from Chromium's. A stated width is a column's least, as in Chromium: content that cannot
be narrower widens the column. Chromium also narrows stated widths that do not fit, down to
their content, where PressJet keeps them.

The old table attributes are read as Chromium reads them, below any author style: `border` (an
outset border on the table and a one-pixel inset border on each cell), `cellpadding`,
`cellspacing`, `width` and `height` (pixels or percent), `bgcolor`, and `align` and `valign` on
rows and cells. Padding and margins on a row do nothing, as in CSS, and neither do its borders
unless they are collapsed. With `border-collapse: collapse`, the table, rows and cells compete for
each edge. A hidden edge suppresses the line. Wider borders win, followed by
line style and then cell, row and table priority. A cell paints the winning
edge once. Spanning cells currently use one style along each whole side.
A table's `width` holds its borders, as Chromium's tables are
`box-sizing: border-box`.

Inline images with baseline alignment reserve space below the line according to the
containing font and line height. This covers the line spacing of thumbnails next to
text. Mixed-font baselines, short images, and other vertical alignment modes can still
produce different line geometry.

In quirks mode, PressJet drops adjoining browser-default top margins at the start of
the body, as Chromium does, also through list items and when the body has an `overflow`. In a
flex or grid body the margin is an item's, and stays. Author-supplied top margins and padding
still apply. A grid body without a `height` is at least as tall as the page area, less its own
and the root's margins, padding and borders, so its `auto` rows stretch to fill the first page,
as in Chromium; the compiled document sets `splitMinHeight`, so a grid that runs onto more
pages keeps that height to the first.

An empty block, and an empty `::before` or `::after` box (`content: ""` with no size, padding,
border or margin of its own), lets margins collapse through it. A margin or padding on `html`
is kept around the body. Without an `@page` margin, a page has Chromium's default margins of
28 pt (1 cm, which Chromium keeps in whole points) on each side.

## The reference engine

A deployment can also run the optional WeasyPrint service ([self-hosting](self-hosting.md)) and
ask for it with `"engine": "reference"`. It accepts a separate, stricter print profile;
its refusals list every element, property and font it refused. The `x-pressjet-engine` response
header says which engine printed a PDF.

## Factur-X and ZUGFeRD invoices

Send `facturX` as the UTF-8 CrossIndustryInvoice XML string with `pdf-a-3b` and a
creation date. PressJet embeds the XML as `factur-x.xml`, sets its relationship and writes
the XMP schema from the guideline ID. The supported profiles are MINIMUM, BASIC WL, BASIC,
EN 16931 and EXTENDED. Add `pdf-ua-1` to generate an accessible carrier document.
Validate invoice business rules and agreement between the XML and the visible PDF in your
billing workflow. The engine checks XML structure and the guideline ID.

```js
import { readFile } from "node:fs/promises";
import { Pressjet } from "pressjet";

const client = new Pressjet({ apiKey: process.env.PRESSJET_API_KEY });
const pdf = await client.html(await readFile("invoice.html", "utf8"), {
  conformance: ["pdf-a-3b", "pdf-ua-1"],
  created: "2026-11-30T15:30:00Z",
  facturX: await readFile("invoice.xml", "utf8"),
});
```

## Charts

`<pressjet-chart>` draws a native [`chart`](document-format.md) node: a bar, line, area, pie,
donut or scatter chart set as vector shapes with real text labels.

```html
<pressjet-chart kind="bar" alt="Revenue rose each quarter, from 3 to 5 million"
  data='{"categories":["Q1","Q2"],"series":[{"name":"Revenue","values":[3,5]}]}'
  style="width:360px;height:200px"></pressjet-chart>
```

The `data` attribute holds a JSON object with the chart's data members only: `categories`,
`series` and `points`, as the chart node takes them, in at most 256 KiB. The other properties are
attributes:

| Attribute | Chart property |
| --- | --- |
| `kind` (required) | `kind`: `bar`, `line`, `area`, `pie`, `donut` or `scatter` |
| `alt` | `alt` |
| `stacked`, `horizontal`, `value-labels`, `grid`, `data-table` | `stacked`, `horizontal`, `valueLabels`, `grid`, `dataTable`: empty or `true` is on, `false` is off |
| `legend` | `legend`: `none`, `top`, `bottom` or `right` |
| `axis-min`, `axis-max`, `axis-title` | `axis.minimum`, `axis.maximum`, `axis.title` |

The CSS `width` and `height` are the chart's size, a length from 48px to 1920px (36 pt to
1440 pt); without them the chart is 360 by 200 points. Its other box properties (margins, padding,
borders, background, `break-*`, `position`) apply to a block around the chart, as they would to a
`div` holding it, and the labels take the inherited font family. The element is always a block.
Its content is not read, so it can hold a fallback for browsers.

A chart the native node would refuse never stops the document: malformed JSON, an unknown
attribute or `data` member, a value outside the chart's rules (a negative slice of a pie, an axis
whose minimum is not below its maximum, more than 2,000 values) or a size out of range is reported
as `ignored_html`, naming the reason, and the chart is not drawn. A chart too small for its
labels is left out the same way: the finding says "make it at least W × H pt", the size at which
its plot, ticks, categories, legend and axis title fit. The size is a generous estimate, not a
measurement, so a chart a little above it may still have room to spare. A chart with
`visibility: hidden` is not drawn and not reported, as a form control is not.

Under `pdf-ua-1` and `pdf-ua-2` a chart without `alt` is refused and fails the document, exactly
as an image without `alt` does. This is the one deliberate exception to "a chart never stops the
document": the profile requires alternative text, and a chart cannot supply it for the author.

## Keeping titles with their descriptions

In `smart` mode, PressJet keeps headings (`h1` through `h6`) and standalone
`label` elements with the start of the following block. If only the title
fits at the bottom of a page, it moves to the next page with the first
part of the description. This also works inside a table row, below any
repeated table header. Long descriptions can still span pages.

Use `break-after: avoid-page` on other elements that introduce a section.
Set `break-after: auto` to remove the default preference on a heading or
label. Forced page breaks take priority. Page boundaries and the number
of repeated table headers can differ from Chromium.

## Short paragraphs and page breaks

In `smart` mode, PressJet prefers to move a paragraph of up to four lines to the next
page when it would otherwise split. This applies to ordinary `<p>` text
and short text in a chain of blocks kept together. Longer paragraphs can
split. By default the engine tries to leave at least two lines on each
side of the break. Keeping four lines together is an additional preference
that may change a page boundary compared with Chromium.

Use CSS [orphans and widows](https://www.w3.org/TR/css-break-3/#widows-orphans)
to set different minimum line counts before and after a page break.
For example, `p { orphans: 1; widows: 1 }` allows single lines.
The short-paragraph preference does not apply to columns, text with a
set height or minimum height, or a paragraph already split across pages.
If the text cannot fit on a fresh page, it can still split.

## Keeping approvals together

Use a real `<thead>` for headings that must repeat when the table continues.
Put the approval statement, signature lines and dates in one block directly
after the table or paragraph. For example, add this to the print stylesheet.

```css
@media print {
  tr { break-inside: avoid; }
  .approval {
    break-before: avoid-page;
    break-inside: avoid-page;
  }
}
```

```html
<section class="approval">
  <p>I approve the items listed above.</p>
  <div>Signature ___________________ Date __________</div>
</section>
```

The first rule asks to keep the approval with the preceding content.
The second keeps the approval itself together. If the pair cannot move
together, `smart` mode leaves a completed table intact and starts the approval
on the next page. A table that actually runs out of space can still split
and repeat its headings. After a long paragraph, the last lines can move
with the approval. Include a short approval statement in the block so
it makes sense on a page of its own. A forced break takes priority.

### Chromium list markers and counters

With `"pagination": "chromium"`, a left-side label completely outside the
print area is omitted. An indented list can still show its label. Inside
bullets print as shapes. In body pseudo-elements, `counter(page)` and
`counter(pages)` resolve to zero before pagination. Use an `@page` margin
box for physical page numbers. Smart pagination keeps its body page numbers
and reserves room for wide labels.

## Printing form controls

Native `POST /v1/html` and `POST /v1/check` default to `"forms": "static"`.
Text values and placeholders print as page text. Use
`::placeholder { visibility: hidden }` to leave empty controls blank.
An empty block editing host reserves one line of text. A selected dropdown prints
its label. Checkboxes and radio buttons print as vector shapes. No PDF widget
is created and duplicate HTML names are valid.

Both static and fillable controls keep the space allocated by CSS. Within
that space the engine centers a circle for a radio button or a square for
a checkbox, using the shorter side after layout. For example, an 18 pt by
32 pt control has an 18 pt by 18 pt mark. In fillable mode the clickable
widget and both of its appearance states use the same square bounds.

Send `"forms": "fillable"` to create interactive PDF fields. Independent
controls sharing a name get distinct PDF names such as `address` and
`address-2`. Check `/v1/check` for a `duplicate_field_name` warning. Radio
buttons still share their group name. The CLI retains its interactive
default for raw HTML files.

Single-line text controls remove carriage returns and line feeds. Email and URL fields
trim surrounding ASCII whitespace. Time and local date-time fields display seconds
and milliseconds when the value or `step` requires them.

With `"pagination": "chromium"`, reset, submit, button, color, file and range inputs
print as static controls. File pickers show the English empty-state caption and
never print a supplied path. Buttons also print generated text. A list box omits
hidden options from its appearance and PDF choices. A list with no visible choices
can still show its group headings. A collapsed dropdown can still show a selected hidden option.
List boxes show group labels as headings in the initial appearance. An empty
option label falls back to its text. A spaces-only label stays blank. A selected disabled option keeps its
value. PDF choice fields have no per-option disabled flag, so a list containing
disabled rows or a dropdown showing a disabled selection becomes read-only.
A disabled fieldset makes its controls read-only except in its first legend.
A fully transparent control reserves its space without creating a widget.
Remove sensitive values from the input before printing.

In Chromium pagination, uppercase and lowercase text transformations apply to the printed
appearance. The editable value retains its original case. A transparent foreground can
still be selected or read from a PDF field. Remove sensitive data before printing.

Password inputs print a static mask in either form mode.
The mask reveals the character count (up to 1,024), never the original value.
Remove the value before rendering if its length is sensitive. Smart pagination
omits password, reset, submit, button, color and range inputs.

### Fillable controls

Use `input`, `textarea` and `select` controls in the native HTML renderer. Name them:
a control without a `name` is named by its `id`, or else by its place in the document.
Text inputs, checkboxes, radio groups, textareas, dropdowns and list boxes become
AcroForm widgets. Number, date, time, month and week inputs become text fields that hold
their `value`, with dates and times shown as Chromium shows them in English (`12/08/2026`,
`02:30 PM`, `December 2026`); a value the control does not take is left out. An empty date or
time control prints Chromium's mask (`mm/dd/yyyy`), and an empty control with a `placeholder`
prints it in grey; neither becomes the field's value. Unsupported input types are reported as ignored.
Use `<pressjet-signature name="approval" aria-label="Approval"></pressjet-signature>`
for a blank signature field. Write a `label` with a matching `for` and `id`, or use
`aria-label` to name a control. Radio widgets use their shared `name` as the group label
unless they share an explicit `aria-label`. Set `required`, `readonly`, `checked`,
`selected`, `multiple` and positive `tabindex` as needed. CSS can set widget dimensions
in points, or as a percentage of the containing block. A control with `position: absolute` is left
out when `opacity: 0`, an offset off the page or a size of a pixel hides it. A checkbox or radio button
hidden so for a mark that an empty `::before` or `::after` of the next element draws is printed in the
mark's place, as generated content is set as text. One that passes an edge of the page is cut there, except a
signature field, which refuses the document. Without dimensions a control has Chromium's
default size: a text input as wide as its `size` (20 by default) at 8 px a character plus 24 px,
a textarea as its `cols` and `rows` with room for a scroll bar, a dropdown as its widest
option, a list box as its widest option and four options (or `size`) of 17 px, a checkbox or
radio button 13 px, and a date input 124 px. An inline control sits on the baseline of its line
of text as in Chromium, and keeps its width; its text is drawn in Chromium's place, a textarea's
in Courier. In Chromium pagination, textareas respect `rows`, `cols`, `wrap="off"`,
line height, font size, padding and multiline placeholders. Soft wrapping preserves the
logical value. A select can contain repeated export values. Its selected index identifies
the displayed label. List boxes scroll to the initial selection and retain empty group headings.
A checkbox has Chromium's rounded corners and a radio button is round; checked, they
are drawn in Chromium's blue, or in the `accent-color` CSS sets. In a radio group the last
checked button is the checked one, and buttons without a `value`, or with the same one, each
get an option of their own. A `fieldset` draws its `legend` on its top border, as Chromium does. The PDF carries form values and
appearances. Form actions and JavaScript are
ignored by the renderer. For `pdf-ua-1` and `pdf-ua-2`, keyboard traversal follows the
logical order of the form in the document. If you supply `tabindex`, use values that
follow that order.

Render the [intake example](../examples/forms/intake.html) with the native CLI.

```sh
pressjet render examples/forms/intake.html -o intake.pdf
```

See [fillable fields](document-format.md#fillable-fields) for the supported geometry and encoding.

### Browser print options

Send a Browserless-style body to `/v1/html` or `/v1/check`. The same keys can
also go alongside `html` in a version 1 request. Omit all print keys to keep
the native page defaults.

```json
{
  "html": "<title>Invoices</title><p>Invoice 27</p>",
  "options": {
    "format": "A4",
    "margin": {"top": "15mm", "bottom": "20mm", "left": 48, "right": 48},
    "printBackground": true,
    "displayHeaderFooter": true,
    "footerTemplate": "<div style='display:flex;font-size:10px'><span class='title'></span><span>Accounts</span><span>Page <b class='pageNumber'></b> of <b class='totalPages'></b></span></div>"
  }
}
```

* Options default to Letter, zero margins, portrait, scale 1 and suppressed
  element backgrounds. Numeric lengths are CSS pixels. Use units such as
  `mm`, `cm`, `in` and `px` in strings. `format` (Letter, Legal, Tabloid,
  Ledger or A0 through A6) takes precedence over `width` and `height`.
  `landscape` exchanges the dimensions. Set `preferCSSPageSize` to use
  author `@page size` declarations. CSS page margins can override the defaults.
* `scale` ranges from 0.1 to 2. A `pageRanges` value like `1,3-5,8-` selects
  sheets in document order after numbering and pagination.
* Give `headerTemplate` and `footerTemplate` space in the margins.
  Templates translate to text margin boxes. Use three children in a flex
  container for left, center and right, or one block with `text-align`.
  Inline font settings, color and horizontal padding on the container
  carry over to the margin boxes. Positive inline left margins are
  approximated with spaces. The classes `date`, `title`, `url`,
  `pageNumber` and `totalPages` insert the UTC date at render time, document
  title, `about:blank` for supplied markup, page number and full page count.
  Arbitrary template CSS, images, browser-generated default headers and
  script execution are unsupported. Each template is limited to 64 KiB.

### Reusing resources with the native HTTP engine

With a secret key that permits HTML, POST `{"name":"paper","data":"QHBhZ2Uge3NpemU6QTU7fQ=="}`
to `/v1/assets`. The response gives the SHA-256 hex digest. Reuse either
the name or the digest in the `assets` map on `/v1/html` and `/v1/check`.

```json
{
  "version": 1,
  "html": "<link rel='stylesheet' href='paper.css'><p>Hello</p>",
  "assets": {"paper.css": "paper"}
}
```

The same mapping accepts images and font files. Names are optional, up to
128 bytes, with length 64 reserved for hashes. Re-uploading a name changes
its target. A hash remains pinned to its bytes. Each server process holds
up to 1,024 distinct registrations and 64 MiB in memory across all keys.
Registrations disappear on restart. Use the same key and instance for
upload and render. Tickets, anonymous requests and publishable keys cannot
use this feature.

Fetching is off by default. To enable it, set `PRESSJET_FETCH_ALLOW` to
comma-separated exact hostnames and send `"fetch":true` with the request.
The HTTP front end resolves HTTPS URLs on port 443 before dispatch.
It checks the host at each redirect and rejects private and special-use
destinations at the connector. Proxies and automatic redirects are disabled.
Use a dedicated public asset host. Anyone with an authorized key can request
paths on that host. See [OWASP's SSRF guidance](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html).

The resolver reads stylesheet links, print imports, font and image URLs
and inline styles. Relative addresses use the document base or the final
stylesheet URL. A single block background image stretches to its box.
Tiling and multiple layers are unsupported. Limits include 2 MiB and three
seconds per download, four redirects, eight nested imports, 64 loads and
eight seconds per document. Downloaded resources have a separate 8 MiB raw
resource budget (including rewritten stylesheet URLs), not the incoming
JSON body's limit. The native worker receives images and fonts as binary
attachments and references them by content digest. The separate remote cache
keeps content by digest and reuses URL
entries for 60 seconds within the same key scope. HTTP 403, 404 and 410
failures are cached for up to 60 seconds. Age and Cache-Control can shorten
this interval. Private, no-cache and no-store responses are excluded.
Individual download timeouts are cached for 30 seconds. Independent images
and fonts load in groups of up to three after resolving stylesheets.
Connections are reused within a document. Linked
stylesheets can skip background images that require absent classes and
font families absent from the style declarations. The resolver examines
up to 256 URL references across expanded linked stylesheets.

### Web fonts and image formats

Attach WOFF or WOFF2 data under the name used by `@font-face`, or pass it
in the font's `src`. The engine decodes the SFNT before checking embedding
rights and charging the 8 MiB per face and 24 MiB per request limits.
Only CSS faces selected by family, style and weight enter the decoder.
For example, a stylesheet may declare weights 400, 500 and 700 while
only 400 and 700 are used. Selecting 500 still requires permission to
embed and subset that face. Explicit entries in `fonts` are always checked.

The native engine accepts PNG, JPEG, GIF and WebP images within the pixel
budget. Animated images print as a still. An image without a width or a height
takes its natural size, a CSS pixel for each of its pixels. One wider than the
page shrinks the page as other wide content does; one taller than the page is
shrunk to fit on it, where Chromium cuts it across pages. For an SVG in `<img>`, attach
UTF-8 source or use a base64 data URL. The inline SVG profile applies,
including its 128 KiB limit and self-contained references.

### Missing resources

Set `onMissingResource` to `"browser"` for an image placeholder. A nonempty
`alt` supplies the text. If `alt` is absent the renderer can use `title`,
while `alt=""` suppresses the fallback. A single declared height may still
apply to an image with no `src` and no label. An empty `src` with only a
height collapses to its fallback content. The 16 px icon is a vector
approximation. Use `"omit"` to remove the missing image and its box.
Both modes skip unavailable downloads and registry misses. They also treat
an image that cannot be read as missing, such as a truncated or corrupt file or
a format other than PNG, JPEG, GIF, WebP or SVG, and report it as a
`missing_resource` warning. To find one, they decode each image once more.
They preserve size limits and font embedding checks.

`"browser"` also lets a font family pass that is not available and has no
generic family after it: the text is set in `serif`, a browser's standard font,
and the family is reported as a `font_substituted` warning. The other modes
refuse the document.

Use `"error"` to refuse missing
resources. Without this option missing images fail and unattached
stylesheet links produce warnings as in earlier releases.

### Pages that depend on JavaScript

PressJet never runs page scripts. In the browser your app already controls,
select print media, wait for your own ready signal and take one DOM snapshot.
The [snapshot helper](../examples/migration/snapshot.mjs) works with Puppeteer
and Playwright. It copies live input values, selections and check states
into an inert clone and removes script nodes. It skips password and file values.

```js
import { snapshot } from "./snapshot.mjs";

await page.emulateMediaType("print"); // Playwright uses page.emulateMedia({media: "print"})
await page.waitForSelector("[data-invoice-ready]");
const html = await snapshot(page);
const response = await fetch(new URL("/v1/html", process.env.PRESSJET_URL), {
  method: "POST",
  headers: {
    Authorization: "Bearer " + process.env.PRESSJET_API_KEY,
    "Content-Type": "application/json",
    "X-PressJet-Strict": "true"
  },
  body: JSON.stringify({ html, options: { format: "A4", printBackground: true } })
});
if (!response.ok) throw new Error(await response.text());
const pdf = Buffer.from(await response.arrayBuffer());
```

Send styles and images separately if the markup links to them. Canvas pixels,
shadow roots, iframe documents and styles inserted only through CSSOM are
outside this snapshot. Export drawings as images and supply the relevant
styles or markup explicitly. Treat the snapshot as sensitive application data.

### Measured browser compatibility

On 2026-12-21 the [raw HTML gate](../bench/fidelity/README.md#raw-html-browser-gate)
compared 0.2.1 and the updated native engine against Chromium 156.0.8078.108
in Gotenberg 9.10.3, with Poppler 26.05.0. The same 11 HTML files went
through both HTTP endpoints. The gate passed **6 of 11** on 0.2.1 and
**11 of 11** after the changes. Each updated document passed the layout
check and matched the page count and word multiset exactly.

| Input | Pages on 0.2.1 | Updated and Chromium pages | Lowest updated page SSIM |
| --- | ---: | ---: | ---: |
| Bootstrap 4 invoice | 1 | 1 | 0.9889 |
| Bootstrap 5 intake form | HTTP 422 | 1 | 0.9897 |
| Tailwind report | 1 | 1 | 0.9743 |
| Oversized table row | 2 | 3 | 0.9937 |
| Percentage-height body | 1 | 3 | 0.9998 |
| WPT empty collapsed cells | 1 | 1 | 0.9866 |
| WPT continued collapsed borders | 2 | 2 | 0.9798 |
| WPT multicolumn avoidance | 2 | 2 | 0.9938 |
| WPT forced break before an empty block | 1 | 2 | 1.0000 |
| WPT page margins | 3 | 3 | 0.9995 |
| WPT page sizing | 3 | 3 | 1.0000 |

Both three-page overflow cases lost 62.5% of words on 0.2.1 and none
on the updated engine. The multicolumn case improved from 0.8849 to
0.9938 SSIM.

The expanded gate also covers a [fixed table following a kept
heading](../bench/fidelity/browser/print-grid.html). It tests a nested
keep chain, collapsed borders, a spanning cell and print selectors.
The updated engine passed **12 of 12**. This additional case produced
two pages in both engines, zero word differences and a minimum page
SSIM of 0.9543.

The corpus covers these cases only. Larger production
templates, remote resource latency and browser-specific control styling
need separate validation.

## Visible text in tables

PressJet paints table, row group, row and cell decorations before cell text.
A long word can therefore extend into the next cell. Use wrapping or wider
columns to avoid overlap with other text. The layout check reports
`covered_glyph` when a later opaque rectangular background fully covers a
glyph's ink bounds. This sets the layout error header. The check uses layout
geometry and cannot establish visibility under arbitrary paths, masks,
images, partial coverage or combinations of overlapping fills.

## Preserved tabs

In preformatted HTML (`pre`, `pre-wrap` and `break-spaces`), a tab advances
to the next stop measured from the line start. The default interval is eight
spaces. Use `tab-size: 4` for four spaces or `tab-size: 40px` for a fixed
interval. Normal whitespace still collapses. The native text style uses
`tabSize` with a number of spaces or a length such as `"30pt"`.

## Avoidance across nested sections

In `chromium` mode, when an earlier break inside a kept block would violate
`break-inside: avoid`, the engine prefers a later equally discouraged break.
This applies through wrappers and inside table cells. A block that fits a
fresh page can leave the preceding page partly empty. Forced breaks win.
See Chromium's [breakpoint comparison](https://chromium.googlesource.com/chromium/src/+/refs/tags/156.0.8078.108/third_party/blink/renderer/core/layout/fragmentation_utils.cc)
and [table row propagation](https://chromium.googlesource.com/chromium/src/+/refs/tags/156.0.8078.108/third_party/blink/renderer/core/layout/table/table_row_layout_algorithm.cc).

## Editable text and textareas

Valid editing hosts (empty, true or plaintext-only contenteditable values)
use the browser's inherited break-word hint unless author CSS overrides it.
Textareas use their own monospace and wrapping defaults, rather than inheriting
the surrounding document's font; an explicit author declaration still wins.
