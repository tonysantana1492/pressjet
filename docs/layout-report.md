# Layout report

`POST /v1/check` and `pressjet check` answer what is wrong with a document, as data a program or
an AI agent can act on without looking at the page. The format is
[spec/check.schema.json](../spec/check.schema.json); a document with one of each measurable defect
and the report it must produce are in
[spec/fixtures](../spec/fixtures/defects.document.json).

```json
{
  "ok": false,
  "pageCount": 4,
  "pages": [{ "number": 1, "width": 595.3, "height": 841.9, "filled": 1.0 }],
  "diagnostics": [
    {
      "code": "missing_glyph",
      "severity": "error",
      "pointer": "/children/0/children/2",
      "page": 4,
      "message": "1 character(s) have no glyph in the embedded fonts and print as empty boxes: U+4E2D",
      "fix": "Replace them with characters the fonts cover (Latin, Greek, Cyrillic, punctuation, currency, arrows, mathematical and technical symbols), or draw them as an image.",
      "characters": ["U+4E2D"],
      "count": 1
    }
  ]
}
```

The command line prints the same report as text, two lines per finding:

```text
out.pdf: 4 pages, 1 error
error missing_glyph at /children/0/children/2 (page 4): 1 character(s) have no glyph in the embedded fonts and print as empty boxes: U+4E2D
  fix: Replace them with characters the fonts cover (Latin, Greek, Cyrillic, punctuation, currency, arrows, mathematical and technical symbols), or draw them as an image.
```

## Rules

- **`ok`** is true when no diagnostic is an `error`. An `error` means content is missing or
  unreadable, or the document cannot be rendered. A `warning` means the content is complete but
  the page looks wrong.
- **`pointer`** is a [JSON Pointer](https://www.rfc-editor.org/rfc/rfc6901) into the `layout`.
- **A document that cannot be rendered is a report**, not an HTTP error: `pageCount` is 0 and the
  diagnostics list what was refused. Only a malformed request (not JSON, a wrong `version`, an
  unknown request field) answers with a problem document.
- **Treat reports as request data.** Findings can include abbreviated names and code points,
  measurements and anchors that the caller supplied. Apply your application's logging policy.
- **A finding is reported once** per code and node, with the first page it appears on, even when
  the node repeats on every page.
- Errors come first and have no count limit. Layout warnings use the remaining
  slots up to 50 entries. `dropped` counts omitted layout warnings.
- **`anchors`**, when nodes have an `id`, lists where each was placed: `{ "id", "page", "x", "y",
  "width", "height" }`, the page it first appears on and its box there in points from the page's
  top left corner. The PDF carries the same places as named destinations.
- HTML findings can include `source`, `line` and `element` (an id or CSS path).
  The compiler groups inactive print selectors and animations as `info` with
  a `count`. Locations can be absent for document-wide findings or approximate
  for rewritten stylesheets, repeated declarations and imported rules.
- Every definition below is geometry or font coverage. Nothing is a judgement of taste; look at a
  preview for balance, spacing and emphasis.

## Diagnostics

Lengths are points. "Past" an edge means by more than 0.5 pt.

| Code | Severity | Defined as | Extra fields |
| --- | --- | --- | --- |
| `invalid_document` | error | A node type, node key, property or style key the format does not have, a missing `properties` or `children`, loose text outside a `text` node, what a requested `conformance` needs and is missing (a PDF/UA title, language or image `alt`), or any other refusal of the validator. Unknown keys are all listed in one answer; other refusals stop at the first. | |
| `limit_exceeded` | error | The document passes a budget: pages, nodes or image pixels. | |
| `ignored_value` | warning | A keyword style (`flexDirection`, `flexWrap`, `justifyContent`, `alignItems`, `alignSelf`, `textAlign`, `textWrap`, `hyphens`, `textOverflow`, `fontVariantNumeric`, `position`, `float`, `clear`, `borderStyle`, `objectFit`) or a color whose value the format does not have, or a `float` on a child of a flex or grid container, which floats only in block flow, or on an absolutely positioned box. Rendering ignores it. | |
| `covered_glyph` | error | A later opaque rectangular background hides the full ink bounds of one or more glyphs. | `glyphs` |
| `table_column_shift` | error | A fragmented table row changes its set of cells or their horizontal geometry between pages. | |
| `full_font_embedding` | info | A static TrueType face permits embedding and requires the full program. | `face`, `bytes` (compressed program) |
| `missing_glyph` | error | A text node holds characters that neither its face nor the fallback faces (Liberation Sans, DejaVu Sans, then the bundled transport emoji subset for U+1F680–U+1F6FF) have a glyph for. | `characters` (up to 8 code points), `count` |
| `unsupported_script` | error | Reserved for scripts whose layout the engine does not support. | `count` |
| `outside_page` | error | A node's box, or the lines of a text node, pass an edge of the page. Reported for the outermost node that passes each edge, not for its children. | `overflow` |
| `overflows_parent` | warning | A node in the flow passes an edge of the `view` that holds it. Absolutely positioned nodes are exempt. | `overflow` |
| `cramped_lines` | error | A text node of more than one line whose line height is less than 85% of its font size, so lines print over one another. It happens when a `lineHeight` in points is inherited by larger text. | `lineHeight`, `fontSize` |
| `word_broken` | warning | A line of a text node ends inside a word because the word alone is wider than the line. | `lines`, `width` |
| `loose_line` | warning | A justified line that does not end its paragraph widens each space by more than twice the space's own advance, so each space is over three times its natural width. Fix it with `textWrap: "pretty"` or `hyphens: "auto"`. | `lines` |
| `hyphens_without_language` | warning | A text asks for `hyphens: "auto"` but neither it, a view that holds it nor the document sets `lang`, so no word is hyphenated. | |
| `sparse_last_page` | warning | The last page a `page` node flows onto, when there is more than one, has less than 15% of its content height filled. | `filled` |
| `stranded_heading` | warning | The flow of a page ends with a text node of at most two lines, and the next page of the same `page` node begins with text that is smaller by 1 pt or more, or the same size and not bold while the first is bold. Only columns are followed to find the last node. Fix it with `keepWithNext` on the heading. | |
| `low_resolution_image` | warning | An image is drawn at fewer than 100 pixels per inch. | `dpi` |
| `unsettled_floats` | warning | Text wraps around floats by laying a page out again, each text beside the floats the pass before placed, until no text's lines move; a page takes at most 8 passes. When the lines beside floats in a box that starts a block formatting context (the page, a `flow-root`, a flex or grid item, a float) still moved at the eighth, the last pass is kept and rendered. Reported once per page, at the first such box; the message names every one, by its JSON Pointer. | |
| `shadow_budget` | warning | Blurred `boxShadow`s are left out of the PDF: the masks of a document's blurred shadows share 4,000,000 pixels, each distinct shape and blur counted once in the order the pages are painted, and these shadows' new masks would pass them even at their lowest resolution (a new mask that would pass them is first made at half, then a quarter, of its resolution, never coarser than 4 points a pixel). Shadows of a shape and blur already drawn, sharp shadows and smaller new masks that still fit are painted; the document renders. Reported once per document, at the first shadow left out's `boxShadow` and page. | `count` (shadows left out) |
| `barcode_too_small` | warning | A barcode's modules are narrower than 0.25 mm as drawn, too fine for most scanners and phone cameras. | `module` (millimetres) |
| `barcode_covered` | warning | Text or an image is drawn over a barcode, including a verification code. Boxes are compared where they are painted, after `transform`. | |
| `font_substituted` | warning | A text asks for a weight the family lacks by 100 or more, or for italic in a family without one (it is slanted). From HTML, also a family that is not available; it is an error when the list has no fallback, unless `onMissingResource` is `browser`. | `requestedWeight`, `weight`, `slanted` |
| `invalid_request` | error | HTML only: an unknown or malformed request field. | |
| `ignored_css` | warning | HTML only: a property, at-rule, selector or page size the print profile cannot honour; it is left out. | |
| `ignored_html` | warning | HTML only: content that is not rendered, such as scripts. | |
| `missing_resource` | error or warning | HTML only: an image that is not attached (error), or a style sheet or font file that is not (warning). With `onMissingResource` `browser` or `omit`, a missing or unreadable image is a warning. | |
| `html_too_deep` | error | HTML only: elements nest more than 512 levels deep (`<html>` counts as the first). | |
| `html_too_many_elements` | error | HTML only: the parser would create far more elements than the size of the HTML explains. | |
| `html_too_large` | error | HTML only: more elements and comments, styles or layout nodes than a document within the server's node limit can hold. See [HTML](html.md). | |
| `unsupported_svg` | error | HTML only: an inline SVG the renderer cannot draw. See [HTML](html.md). | |
| `unsupported_generated_content` | warning | HTML only: generated content (`content`, `string-set`, a margin box, a footnote call or marker) with a function or argument the print profile does not have; the whole value is left out, or the default marker used. See [HTML](html.md). | |
| `duplicate_field_name` | warning | A fillable HTML control shares a PDF name with another field and received a suffix. | Give independent controls distinct names. |
| `invalid_field_name` | warning | A fillable HTML control needed a PDF-safe name. | Use 1–64 ASCII letters, digits, underscores or hyphens. |
| `duplicate_generated_destination` | warning | HTML only: a generated reference, such as `target-counter()`, points to an `id` that several elements have; the first is used. | |
| `hidden_generated_destination` | warning | HTML only: a generated reference, such as `target-counter()`, points to an element with `visibility: hidden`. | |
| `unsupported_footnote` | error or warning | HTML only: a footnote or endnote is inside another (error), or holds a form control, which is not drawn (warning). | |
| `html-table-grid` | error | HTML only: the `rowspan` and `colspan` of a table cannot be placed: cells overlap, a cell spans more than 64 rows, or a table with row spans has more than 256 columns. | |
| `html-grid-fallback` | warning | HTML only: a CSS grid the native grid cannot hold; it is laid out as rows of its column tracks. See [HTML](html.md). | |
| `html-multicol-nested` | warning | HTML only: columns inside other columns; the inner ones are laid out as one column. | |
| `html-multicol-span-nested` | warning | HTML only: `column-span: all` inside another box of the columns; only a direct child spans them, and the box stays in its column. | |
| `html-multicol-page-break` | warning | HTML only: a page break inside columns, which is ignored, except `break-before` on a block that spans them. | |
| `html-multicol-position` | warning | HTML only: a box with `position: absolute` or `fixed` in columns has no offsets that tell its place, and is placed in its column, or a fixed one at the left edge of the columns. | |

## What it does not see

- Overlap between two absolutely positioned nodes.
- Contrast, alignment between unrelated nodes, and whether a table's column widths suit its data.
- Refusals after the first, when the first is not an unknown key: a bad font family hides a bad
  page size further down.

## For other renderers

The report format is specified apart from the engine so that another renderer of the same
document format can produce it. The definitions above are the contract; the fixture is the test.

## Inspection report

`pressjet check` says what is wrong. `pressjet inspect` explains how the document was laid out: the
pages, why a block broke or moved to the next page, how long each phase took and which fonts were
used. The JSON report (`--json-report`) also lists every box on its page. It renders the document, so it can also write the PDF.

```sh
pressjet inspect invoice.html                    # sections of short lines
pressjet inspect invoice.html --pages 2-3        # only pages 2 and 3 and their breaks
pressjet inspect invoice.html --json-report      # the whole report as JSON
pressjet inspect invoice.html -o invoice.pdf     # also write the PDF
pressjet inspect template.json --data data.json  # a template expanded with data
```

| Flag | Meaning |
| --- | --- |
| `--html [--css <file>]` | Read the file as HTML (the default for `.html` and `.htm`), with an optional stylesheet. |
| `--json` | Read the file as a JSON document (the default for any other extension). |
| `--data <file>` | Read the file as a template and expand it with this JSON data. It takes no `--html`, `--json` or `--css`. |
| `--pages <from>-<to>` | Limit the report to these pages, such as `2-4` or `3`: the pages, their boxes and their breaks, both in the text (the Pages and Breaks sections) and in the JSON report (`pages` and `breaks`). Timings, fonts and diagnostics always cover the whole render. |
| `--json-report` | Print the report as JSON, in the format of [spec/inspection.schema.json](../spec/inspection.schema.json), instead of text. |
| `-o`, `--output <file>` | Also write the PDF. |

The readable output has five sections:

- **Pages:** each page's size, the room left at the bottom and how many repeated boxes it carries.
- **Breaks:** each page break decision with its reason, the box it concerns, the room it needed and
  the room it had. For HTML the line of the element is added.
- **Timings:** the phases of the render in milliseconds, then the total.
- **Fonts:** each face used, once, and where it came from.
- **Diagnostics** combine HTML compiler and layout findings, errors first. The layout
  checker keeps every error and fills any remaining slots up to 50 with warnings.
  Compiler diagnostics are counted separately.

The command exits `0`, or `1` when the diagnostics contain an error, or `2` when the file cannot be
read or rendered. The report is printed with exit `0` or `1`.

Notes on reading the numbers:

- Timings are wall clock and vary between runs. Compare several runs, not one.
- The `images` phase covers reading and admitting images. Pixel decoding done while the PDF is
  written counts under `paint`.
- The layout checker's pass is the `check` phase, between `pagination` and `paint`.
- A break entry's `remaining` is the room at the node's own nesting level, not on the page.
- For HTML, the `line` of a node is the line where the parser finished reading the start tag, so a
  tag split over several lines maps to its last line.

In the JSON report, a box names its node by `id` and its style by an index: `nodes[id]` links the
node to its parent (`parent`, the parent's id, and `index`, the node's place in the parent's
`children`; the document has neither), and for HTML holds the `line` and `tag` of its element;
`styles[style]` holds the style. The node's JSON Pointer is the chain of `/children/{index}` from
the document down its parents, which is why `nodes` lists every ancestor of a node it names; the
readable output prints it, and `inspectionPointer(inspection, id)` in the TypeScript packages
spells it. Breaks and each page's `repeated` name nodes by id too. A box leaves out what is empty:
`margin`, `border` and `padding` when all four sides are 0, `style` when nothing differs from the
defaults and `children` when it has none. Whole numbers are written without a fraction.

`pressjet dev` serves the same report as JSON at `/<token>/inspection/<revision>` for the revision
it is previewing. In the browser SDK, `renderHtml` and `renderDocument` return it as `inspection`
when called with `{ inspect: true }`; see the [WASM package](../sdks/wasm/README.md).

### Chromium compatibility

POST `{"version":1,"html":"<script>loadInvoice()</script>","compat":true}`
to `/v1/check`. Each item in `compatibility.differences` gives a `reason`,
a `fix` and a zero-based `diagnostic` index into the report. The check
predicts differences from the supplied markup and layout findings. It does
not launch Chromium. An empty list cannot guarantee a pixel match.
