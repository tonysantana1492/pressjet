# Edit text in an existing PDF

`POST /v1/edit-text` changes words that a PDF already shows: a name in a contract, an amount in an invoice, a date in a letter. You send the PDF and the text to find; the new text takes the place, font, size and color of the old one.

A PDF stores drawn glyphs, not words or paragraphs. PressJet works out the lines and paragraphs from where the glyphs stand, replaces the ones you ask for and moves what follows them. The rest of the page keeps its content.

## Change a word

```json
{
  "version": 1,
  "pdf": "<base64>",
  "edits": [
    { "page": 1, "find": "Acme Corp", "replace": "Wonderful Widgets" },
    { "page": 1, "find": "$1,250.00", "replace": "$1,400.00" }
  ]
}
```

The answer is the new PDF. Edits apply in order, up to 256 in one request, and either all of them apply or the request fails.

| Field | Meaning |
| --- | --- |
| `page` | The page number, from 1. |
| `find` | The text to replace. Case matters. Any run of spaces, or a line end inside a paragraph, is one space. |
| `replace` | The new text, without line breaks. Empty removes the old text. |
| `occurrence` | Which match to replace when there are several, from 1 at the top of the page. |
| `all` | `true` replaces every match on the page. |
| `block` | Look only in this block, by the `index` that [`/v1/read-text`](#read-the-text-first) gives it. |
| `align` | Which side of the text stays in place: `left`, `right`, `center`, or `auto` (the default). |

`find` also matches inside words: `10` is in `100`. Send a longer text to be sure which one you change. When the text is on the page more than once and the edit does not choose, the request fails.

## How the page adapts

- **On a line**, the text after the change moves.
- **Aligned text** stays aligned. An amount under other right-aligned amounts grows to the left, and a centered title stays centered. `align` overrides what PressJet worked out.
- **In a paragraph**, words move to the next or the previous line, and justified lines fill their column again. A paragraph grows by a line only when the page is empty below it.
- **In a table cell** or next to other text, the new text must fit. If it does not, the request fails and says how much room there is.

Shapes do not move. An underline, a highlight or a link box keeps the size it had for the old text.

## Characters the font does not have

Most PDFs embed only the characters they use, so a font may have no `3` if the document never shows one. By default the request fails and names the character. Send `"onMissingGlyph": "substitute"` to set the whole word in another font instead. PressJet picks, in this order:

1. The same family, from the request's `fonts` or the fonts installed on the server.
2. A built-in font of the same kind: serif, sans serif or monospaced, with the same weight and slant.

To match the original exactly, send its font file in `fonts`, as in `/v1/generate`.

Scripts whose letters join or stack, such as Arabic, Hebrew, Devanagari and Thai, are refused in `replace`.

## Read the text first

`POST /v1/read-text` returns each page's text as `/v1/edit-text` sees it. Use it to build an editor or to find the right `block`.

```json
{ "version": 1, "pdf": "<base64>", "options": { "pages": [1] } }
```

```json
{
  "version": 1,
  "pages": [
    {
      "page": 1, "width": 612, "height": 792, "unreadableText": false,
      "blocks": [
        {
          "index": 0, "text": "Invoice for Acme Corp", "align": "left", "editable": true,
          "font": { "name": "Helvetica", "size": 12, "bold": false, "italic": false },
          "lines": [
            { "text": "Invoice for Acme Corp", "x": 72, "y": 82.4, "width": 118.7, "height": 12 }
          ],
          "x": 72, "y": 82.4, "width": 118.7, "height": 12
        }
      ]
    }
  ]
}
```

Boxes are in points from the top left corner of the page as a reader shows it, the same as the marks of [`/v1/overlay`](api/operations.md#paint-marks-over-pdf-pages). A block that cannot be edited has `"editable": false` and a `reason`:

| `reason` | Why |
| --- | --- |
| `hidden` | The text is invisible, like the search layer of a scanned page. Changing it would not change the picture. |
| `shared-actual-text` | Part of the block uses a shared ActualText dictionary. Editing that span could change the accessible text of other content. |
| `clipped` | The text is outside the visible part of the page. |
| `font` | Its place depends on text in a font that cannot be measured. |

`unreadableText` is `true` when the page has text whose font does not say which characters it draws.

## From the command line

Put the request in a JSON file, with the PDF as base64 in `pdf`:

```sh
pressjet render edits.json --operation edit-text -o edited.pdf
pressjet render request.json --operation read-text -o text.json
```

## From an SDK

| Language | Change | Read |
| --- | --- | --- |
| TypeScript | `editText(pdf, edits, { onMissingGlyph })` | `readText(pdf, { pages })` |
| Python | `edit_text(pdf, edits, on_missing_glyph=...)` | `read_text(pdf, pages=...)` |
| Go | `EditText(ctx, pdf, edits, options)` | `ReadText(ctx, pdf, pages...)` |
| PHP | `editText($pdf, $edits, $onMissingGlyph)` | `readText($pdf, $pages)` |
| Rust | `edit_text(pdf, &edits, substitute)` | `read_text(pdf, &pages)` |

## Limits

- Signed and encrypted PDFs are refused. A change would break the signature: edit first, then [sign](pdf-signatures.md).
- Text inside an image or drawn as shapes is not text, and is not found.
- Form field values and annotations are not page text. Use the [form operations](guides/forms.md) for fields.
- Lines and paragraphs are worked out from positions. Check the result when a layout is unusual, such as curved text or tightly packed labels.
- **This is not a redaction.** The old text leaves the page's content, but pictures, annotations, bookmarks, attachments and metadata that repeat it stay. To remove information for good, use [redaction](guides/redaction.md).

The browser build has an older, narrower `replaceText` in `editPdf`, described in the [WebAssembly guide](sdks/wasm.md). It changes text within one drawing instruction and does not move what follows.
