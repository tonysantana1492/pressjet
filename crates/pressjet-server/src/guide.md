# Making PDFs with PressJet

Describe the document as a JSON tree, render it with one command, and read the report it prints.
No browser, no network, no PDF library.

```bash
pressjet render doc.json -o out.pdf        # writes the PDF, prints the layout report
pressjet render doc.json -o out.pdf --png page --scale 0.6 --pages 1,3   # also page-1.png, page-3.png
pressjet check doc.json                    # the report only; exit 1 when it has errors
pressjet render page.html -o out.pdf       # print HTML and CSS with the same engine
pressjet render build.py -o out.pdf        # run a script that prints the document, then render
pressjet render doc.json -o out.pdf --text # also print every page's text
```

After a clean render the report lists the first and last line of each page as the PDF's text
reads, cells of one row joined with ` | `, so a document can be checked without a PDF reader.

The report is one line when all is well (`out.pdf: 4 pages, no layout problems`). Otherwise each
problem names its place as a JSON Pointer into the document and states the fix:

```text
error missing_glyph at /children/0/children/2 (page 4): 1 character(s) have no glyph ...: U+4E2D
  fix: Replace them with characters the fonts cover ...
```

Fix every `error`; a `warning` means the content is complete but the page looks wrong. Render
again until the report is clean. Look at a PNG only for what a report cannot judge (balance,
spacing, emphasis); one page at `--scale 0.6` is enough.

## Documents from app data

If the Node SDK's `pressjet-template` is installed, use its `--help` for the short template
grammar. Read the field contract and design the layout once. The app binds its own records or
images and runs `pressjet-template render template.json data.json out.pdf`. Reuse the saved
layout on later exports. `pressjet-template check template.json data.json` returns a short
diagnostic summary.

## The document

Every node is `{ "type", "properties", "children" }`. All three keys are required, even when
empty. Unknown keys are refused, never ignored.

```json
{ "type": "document", "properties": { "title": "Report" }, "children": [
  { "type": "page", "properties": { "size": "A4", "style": { "padding": 40, "fontSize": 10 } }, "children": [
    { "type": "text", "properties": { "style": { "fontSize": 20, "fontWeight": "bold" } }, "children": ["Report"] },
    { "type": "view", "properties": { "style": { "flexDirection": "row", "gap": 12 } }, "children": [
      { "type": "text", "properties": { "style": { "flex": 1 } }, "children": ["Left column"] },
      { "type": "text", "properties": { "style": { "flex": 1 } }, "children": ["Right, with a ", { "type": "text", "properties": { "style": { "fontWeight": "bold" } }, "children": ["bold"] }, " word."] } ] } ] } ] }
```

| Node | Properties | Children |
| --- | --- | --- |
| `document` | `title`, `author`, `lang`, `hyphenationExceptions`, `created`, `conformance`, `verification` | `page` |
| `page` | `size` (`LETTER` default, `A4`, `LEGAL`, `A5`, `A4 landscape`, `"210mm 297mm"`), `style` | `view`, `text`, `image`, `svg`, `barcode`, `table`, `chart` |
| `view` | `style`, `columns`, `columnSpan`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepTogether`, `keepWithNext`, `role`, `id` | `view`, `text`, `image`, `svg`, `barcode`, `table`, `chart` |
| `text` | `style`, `columnSpan`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepTogether`, `keepWithNext`, `pageNumberText`, `role`, `level`, `id`, `href` | strings and nested `text` (spans) |
| `image` | `src` (a PNG or JPEG file path, or base64), `style`, `fixed`, `break`, `alt`, `id`, `href` | none |
| `svg` | `src` (required, SVG markup), `style`, `fixed`, `hideOnFirstPage`, `break`, `keepWithNext`, `role`, `alt`, `id`, `href` | none |
| `barcode` | `format` (`qr`, `pdf417`, `datamatrix`, `code128`), `value`, `errorCorrection`, `columns`, `style`, `alt`, `id` | none |
| `table` | `columns` (header strings or `{ header, width, align, style }`), `rows` (lists of cells: strings, numbers, `null` or nodes), `style`, `headerStyle`, `rowStyle`, `repeatHeader`, `keepWithNext`, `break`, `id` | none |
| `chart` | `kind` (`bar`, `line`, `area`, `pie`, `donut`, `scatter`), `categories`, `series` (`{ name, values, color }`; `points` for scatter), `stacked`, `horizontal`, `legend`, `valueLabels`, `grid`, `dataTable`, `axis`, `style` (`width`, `height`), `alt`, `id` | none |

A `page` is a template: content that does not fit flows onto more pages of the same size and
padding. Use the page's `padding` as the margins.

## Rules that prevent most mistakes

- **Set `fontSize` on the page** (10 or 11). The default is 18. Text inherits `fontSize`,
  `fontFamily`, `fontWeight`, `fontStyle`, `color`, `lineHeight`, `textAlign`, `orphans` and
  `widows` from its ancestors.
- For flowing documents (letters, contracts, reports) set `"display": "block"` on the page:
  children stack and fill the width and vertical margins collapse, as in HTML.
- `lineHeight` is a multiple of the font size (`1.4`) and is inherited as a multiple, so one
  value on the page suits headings and body text alike.
- A `view` is a flex container, **column by default**. Use `flexDirection: "row"` for columns
  side by side.
- In a row, give each child a `width` or `flex: 1`. Without them a short label beside a long
  text is squeezed until its words break between letters.
- Strings go only inside `text`. Use `"\n"` for a line break.
- Numbers are points (72 per inch). Strings may use `mm`, `cm`, `in`, `%`.
- Colors are CSS colors: `"#1a1a1a"`, `"rgb(0,0,0)"`, names.
- Fonts: `Helvetica` (default), `Times-Roman`, `Courier`, `Archivo`, or a list such as
  `"Brand, Archivo, sans-serif"`; regular, bold and `fontStyle: "italic"`, `textDecoration:
  "underline"`. Your own faces go in the request's `fonts` (`[{ "family", "src" }]`, `src` a
  .ttf path or base64). Links are `href` on `text`, `image` and `svg`. Latin, Greek, Cyrillic, arrows, math and
  technical symbols and check marks are covered, and Arabic and Hebrew through the bundled DejaVu Sans
  fallback; emoji and CJK are not.
- Justified or narrow text: `textWrap: "pretty"` plans the breaks of a whole paragraph so no line
  is left loose, and `"balance"` evens out a heading. `hyphens: "auto"` divides long words at
  syllables, but only with a `lang` on the text, a view or the document; a word to protect or
  place by hand goes in the document's `hyphenationExceptions` (`["Press-jet"]`). Both are
  inherited, so set them once on the page.
- Columns of amounts: `fontVariantNumeric: "tabular-nums"` gives every digit one width so the
  figures line up (also `oldstyle-nums`, `slashed-zero`); `fontFeatureSettings: { "liga": 0 }`
  sets other OpenType features. The face must have the feature; Archivo does.
- Cards of equal height: `maxLines: 2` with `textOverflow: "ellipsis"` cuts a text after two
  lines and ends it with an ellipsis. They are not inherited; set them on the text itself.
- Set text in newspaper columns with the view property `"columns": { "count": 2, "gap": 18 }`
  (or `"width"`, the narrowest a column may be; also `rule` and `fill`). A child with
  `"columnSpan": "all"` takes their whole width. Columns do not nest.
- Draw a rule as a view: `{ "height": 1, "backgroundColor": "#cccccc" }`.

## Pagination

- `"break": true` starts the node on a new page, or in the next column inside `columns`, where
  `"break": "page"` starts a new page.
- `"wrap": false` keeps a node whole: it moves to the next page instead of splitting.
- **`"keepWithNext": true` on every heading** keeps it with the first lines of what follows.
  Do not wrap a heading and its whole paragraph in a `wrap: false` view: that wastes pages.
- `orphans` and `widows` (styles, default 2) set the fewest lines of a paragraph on each side
  of a page break; 3 suits contracts.
- Set `"keepTogether": true` on a signature section to move it whole when it fits on a fresh
  page. Taller sections flow across pages. Use `"wrap": false` on each signer. An empty view
  with `height: 52` and `borderBottomWidth: 0.75` draws a signature line. Use `borderWidth`
  for a framed field, with equal width and height for a square.
- `"fixed": true` repeats a node on every page its parent spans. A fixed first row of a table is
  a header that repeats. A fixed node with `position: "absolute"` is a page header or footer;
  `"hideOnFirstPage": true` leaves it off the first page, for a header that starts on page 2.
- A `table` node repeats its header row on every page it reaches and never splits a row.
- A `chart` node draws one figure that never splits across pages: at most 12 series, 2,000
  values and 366 categories. Give it `alt`, and `"dataTable": true` so tagged output carries
  every number.
- `"pageNumberText": "Page {pageNumber} of {totalPages}"` on a `text` node prints page numbers.

Footer on every page (leave room for it with the page's `paddingBottom`):

```json
{ "type": "text", "properties": { "fixed": true, "pageNumberText": "Page {pageNumber} of {totalPages}",
  "style": { "position": "absolute", "bottom": 20, "left": 40, "right": 40, "textAlign": "center", "fontSize": 8, "color": "#777777" } }, "children": [] }
```

## Styles

```text
Layout   display (flex, block, grid, flow-root) flexDirection flexWrap justifyContent alignItems alignSelf flex gap
Box      width height minWidth minHeight maxWidth maxHeight
         padding paddingTop paddingRight paddingBottom paddingLeft paddingVertical paddingHorizontal
         margin marginTop marginRight marginBottom marginLeft marginVertical marginHorizontal
         boxSizing position (relative, absolute) top right bottom left transform transformOrigin
         float (none, left, right; in a display block or flow-root parent) clear (left, right, both)
Border   borderWidth ("1 solid #dddddd") borderColor borderStyle (solid, dashed, dotted, none)
         borderTop borderRight borderBottom borderLeft (same shorthand), their Width/Color/Style
         borderRadius
Paint    backgroundColor opacity
         backgroundImage ("linear-gradient(90deg, #0ea5e9, #6366f1)", radial-gradient(...))
         boxShadow ("0 4pt 12pt rgba(0, 0, 0, 0.25)", up to 4, blur 0 to 64, no inset)
Text     fontFamily fontSize fontWeight fontStyle textDecoration color letterSpacing lineHeight
         textAlign (left, right, center, justify) orphans widows
         textWrap (wrap, pretty, balance) hyphens (manual, auto)
         fontVariantNumeric (normal, tabular-nums, oldstyle-nums, slashed-zero)
         fontFeatureSettings ({ "tnum": 1 }, up to 16 four-letter tags, values 0 to 99)
         maxLines (1 to 1000) textOverflow (clip, ellipsis)
Image    objectFit (fill, contain, cover, none, scale-down) objectPosition
```

`justifyContent`: flex-start, flex-end, center, space-between, space-around, space-evenly.
`alignItems`: flex-start, flex-end, center, stretch, baseline. There is no `flexGrow`; the report names the replacement when you use one.

## Structure, standards, anchors

- `role: "heading"` with `level` on headings (they also become PDF bookmarks); `list`, `listItem`,
  `table`, `row`, `headerCell`, `cell` where they apply; `alt` on images.
- `"conformance": ["pdf-a-2b", "pdf-ua-1"]` on the document, with `title`, `lang` and `created`,
  writes an archival, tagged PDF; the report says what is missing.
- `"id": "sig:tenant"` on a signature line: the report's `anchors` give its page and box.
- A draft watermark: a `fixed` text with `position: "absolute"`, `opacity: 0.15` and
  `transform: "rotate(-35deg)"`, first among the page's children.
- `"verification": { "id": "OH-2026-0417", "url": "https://…" }` on the document prints a QR code
  in every page's margin with the id, a digest of the source and the page number, signed when the
  server has a verification key. `position` (`bottom-right`, `left-edge` …) and `format`
  (`qr`, `pdf417`, `datamatrix`) choose its place and kind. `/v1/verify` reads a scanned code.
- A `barcode` needs room: keep modules at 0.25 mm or more (about 72 pt for a short QR code).

## Documents built from data

Do not write hundreds of nodes by hand. Write a short script that builds the tree from the data
and prints JSON, in any language. A plain table is one `table` node with `columns` and `rows`;
for rows with their own layout, build views. In Python:

```python
import json

def node(type, style=None, *children, **properties):
    if style:
        properties["style"] = style
    return {"type": type, "properties": properties, "children": list(children)}

COLUMNS = [("Item", None, "left"), ("Qty", 40, "right"), ("Price", 70, "right")]  # None = flex: 1

def cell(value, width, align, **style):
    size = {"width": width} if width else {"flex": 1}
    return node("text", {"textAlign": align, **size, **style}, str(value))

def row(values, **properties):
    line = {"flexDirection": "row", "gap": 8, "paddingVertical": 4,
            "borderBottomWidth": 0.5, "borderBottomColor": "#dddddd"}
    cells = [cell(value, width, align) for value, (_, width, align) in zip(values, COLUMNS)]
    return node("view", line, *cells, **properties)

header = node("view", {"flexDirection": "row", "gap": 8, "paddingVertical": 5, "backgroundColor": "#f2f2f2"},
              *[cell(name, width, align, fontWeight="bold") for name, width, align in COLUMNS], fixed=True)
table = node("view", None, header, *[row(values, wrap=False) for values in rows])
page = node("page", {"padding": 40, "paddingBottom": 50, "fontSize": 10}, table, size="A4")

json.dump(node("document", None, page, title="Invoice"), open("doc.json", "w"))
```

Then `pressjet render doc.json -o out.pdf`, or print the document instead of writing doc.json and
run `pressjet render build.py -o out.pdf`. Rows with `wrap: False` are never split across pages,
and the `fixed` header repeats on each page the table reaches.

## What the report can say

| Code | Meaning |
| --- | --- |
| `invalid_document` | A key, type or value the format does not have. All are listed at once. |
| `missing_glyph` | Characters no embedded font can draw; they would print as boxes. |
| `unsupported_script` | Reserved for scripts whose layout the engine does not support. |
| `outside_page` | A node reaches past the page edge and is cut off. |
| `overflows_parent` | A node is larger than the view that holds it and may cover what follows. |
| `cramped_lines` | Lines are closer together than the text is tall and overlap. |
| `word_broken` | A column is so narrow that words are split between letters. |
| `loose_line` | Justified lines whose spaces stretch too far; use `textWrap: "pretty"` or `hyphens: "auto"`. |
| `hyphens_without_language` | `hyphens: "auto"` on text with no `lang`, so no word is hyphenated. |
| `sparse_last_page` | The last page is nearly empty. |
| `stranded_heading` | A heading sits at the bottom of a page, apart from its content. |
| `low_resolution_image` | An image is drawn larger than its pixels allow. |
| `shadow_budget` | Blurred shadows are left out: the document's shadow masks are past their budget even at a lower resolution; reported once, with their `count`; use fewer shadow sizes. |
| `unsettled_floats` | The lines beside floats still moved after the most layout passes a page takes; the last pass is kept. Reported once per page, naming every box whose lines had not settled. |
| `barcode_too_small` | A barcode's modules are too fine to scan; make it larger. |
| `barcode_covered` | Text or an image is drawn over a barcode. |
| `ignored_value` | A style value that is not one of the allowed keywords or a color, or a `float` whose parent is a flex or grid container or on an absolute box. |
| `font_substituted` | A weight or style the font family lacks; it is approximated. |
