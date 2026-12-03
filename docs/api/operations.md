# Merge, overlay, rasterize, stamp, and sign PDFs

These endpoints operate on existing files. The JSON contract uses base64 for binary inputs. HTTP responses that contain PDF bytes can be saved directly.

## Merge PDFs

Send unsigned PDFs in the order you want their pages to appear. Both `/v1/merge` and
`/v1/draw` with `appendPdfs` return HTTP 422 with code `invalid_document` if an input has
a digital signature or a PDF permissions dictionary. Flatten form fields before merging
if their appearance must be retained. Assemble the packet before signing.

The merge retains the source reading order and tag trees of tagged inputs. Any untagged
pages remain untagged. The result is a new document and carries no PDF/A or PDF/UA
conformance claim from its inputs. Validate the complete packet if you need a specific profile.

```bash
first="$(base64 < invoice.pdf | tr -d '\n')"
second="$(base64 < terms.pdf | tr -d '\n')"
jq -n --arg first "$first" --arg second "$second" \
  '{version: 1, pdfs: [$first, $second]}' |
  curl --fail-with-body http://127.0.0.1:8080/v1/merge \
    -H "Authorization: Bearer $PRESSJET_API_KEY" \
    -H 'Content-Type: application/json' \
    --data-binary @- -o packet.pdf
```

This example is for small files. Use an SDK for production uploads and check the [server's upload and response limits](../self-hosting.md#configuration).

## Paint marks over PDF pages

`POST /v1/overlay` draws marks over the pages of an existing unsigned PDF, such as a signature
image in its box, a stamp, or a "VOIDED" or "DRAFT" watermark. The pages keep their own content;
each mark is drawn over it as an artifact, so a tagged PDF keeps its structure. Like `/v1/merge`,
it returns HTTP 422 with code `invalid_document` for a signed PDF or one with a permissions
dictionary. Overlay first, then sign.

Each mark has:

- `pages`: page numbers from 1, or `"all"`.
- `width` and `height`: the box, in points.
- `x` and `y`: points from the left and top edges of the page as a reader shows it, taking the
  crop box and the page rotation into account. Leave both out to center the box on each page.
- `content`: one [layout node](../document-format.md) (`view`, `text`, `image`, `svg`, `barcode`
  or `table`), centered in the box and clipped to it. Fields, links, anchors, page numbers, page
  breaks and fixed content are refused.

Marks are painted in order, so a later mark covers an earlier one. A box placed with the
coordinates of a layout report's [`anchors`](../layout-report.md) lands on that node. Request
`fonts` work as in `/v1/generate`. Every page a mark is painted on counts toward the server's
node limit.

A file that claims PDF/A keeps its claim: its marks are rendered as PDF/A-2b. Because they are
drawn in RGB and may be transparent, a PDF/A-1 file, or one without an RGB output intent, is
refused with HTTP 422.

```json
{
  "version": 1,
  "pdf": "<base64>",
  "marks": [
    { "pages": [3], "x": 72, "y": 610, "width": 200, "height": 48,
      "content": { "type": "image", "properties": { "src": "data:image/png;base64,...",
        "style": { "width": 200, "height": 48 } }, "children": [] } },
    { "pages": "all", "width": 420, "height": 420,
      "content": { "type": "text", "properties": { "style": { "fontSize": 72, "color": "#b42318",
        "opacity": 0.25, "transform": "rotate(-45deg)" } }, "children": ["VOIDED"] } }
  ]
}
```

## Rasterize an existing PDF

Send `{"version":1,"bytes":"<base64>","options":{"scale":1,"maximumPages":1}}` to `POST /v1/rasterize` to request page one. The JSON response contains one PNG per requested page. To preview a document that the API has yet to render, use [the preview endpoint](render.md#get-a-png-preview).

## Stamp marks on a PDF

`POST /v1/stamp` draws signature images, short text or a diagonal watermark on the pages of an unsigned PDF and returns the new PDF. Use it to put a handwritten-signature picture on a contract, a name beside a line, or `VOIDED` across a copy.

This puts one signature PNG on page 1:

```bash
pdf="$(base64 < contract.pdf | tr -d '\n')"
png="$(base64 < signature.png | tr -d '\n')"
jq -n --arg pdf "$pdf" --arg png "$png" \
  '{version: 1, pdf: $pdf, images: [$png],
    marks: [{page: 1, x: 40, y: 30, width: 60, height: 20, image: 0}]}' |
  curl --fail-with-body http://127.0.0.1:8080/v1/stamp \
    -H "Authorization: Bearer $PRESSJET_API_KEY" \
    -H 'Content-Type: application/json' \
    --data-binary @- -o stamped.pdf
```

This marks a copy `VOIDED`:

```bash
jq -n --arg pdf "$pdf" '{version: 1, pdf: $pdf, watermark: {label: "VOIDED"}}' |
  curl --fail-with-body http://127.0.0.1:8080/v1/stamp \
    -H "Authorization: Bearer $PRESSJET_API_KEY" \
    -H 'Content-Type: application/json' \
    --data-binary @- -o voided.pdf
```

A mark has a `page`, a box (`x`, `y`, `width`, `height`) and exactly one of `image` (an index into `images`) or `text`. Send at least one mark or a watermark. Unknown keys in a mark or the watermark are refused with `invalid_request`.

Coordinates are points from the top-left of the page as `/v1/rasterize` draws it: a mark at `x, y` appears at pixel `x × scale, y × scale`; a page's size in these units is its pixel size divided by `scale`. Rasterize the page first to find where a mark belongs.

Limits:

- The PDF is at most 16 MiB and within the server's page limit.
- At most 32 images, each a PNG of at most 128 KiB and 1,000,000 pixels. All images together must fit the server's pixel limit.
- At most 256 marks, and every mark's box must lie inside its page.
- Text is Latin-1, trimmed, and at most 64 characters. A text mark's box is at least 44 × 20 points, and the text must fit: the box width minus 12 must be at least 6.6 × the number of characters. A text that does not fit is refused, not shrunk.
- A watermark label uses the same characters and is at most 24 characters.

A request is refused with HTTP 422 when:

- The PDF carries a signature, a timestamp, a filled signature field or a permissions dictionary (`pdf_already_signed`). Drawing on it would invalidate it, so stamp before signing.
- The PDF has form fields (`pdf_has_form_fields`). Flatten the form first, then stamp.
- The PDF is encrypted (even with an empty user password), damaged, needs repair, or has page content that cannot be stamped consistently (`invalid_document`).
- A limit is exceeded (`limit_exceeded`).
- A mark falls outside its page, a text does not fit its box, an image is not a PNG within the limits, an image index is out of range, or the watermark label is invalid (`invalid_document`).

A request with no mark and no watermark, or with a malformed mark or watermark (both `image` and `text`, neither, or unknown keys), is refused with HTTP 400 `invalid_request`.

The key must have the `stamp` permission. Secret keys have it by default, and `GET /v1/info` lists it among the operations. A key without it receives `forbidden`.

The result is not signed. Marks are drawn as tagged-PDF artifacts, so they do not alter the document's reading order. Call `POST /v1/sign` on the result to certify it.

Text marks and the watermark use the standard Helvetica font, which is not embedded, and the watermark is translucent, so a PDF/A or PDF/UA file is no longer conformant after a text or watermark stamp. Image-only stamps keep PDF/A-2 and later. See [PDF profiles](../guides/pdf-profiles.md) for re-validating a file after later edits.

The default request limit of 20 MiB fits a PDF of about 14 MiB once it is base64-encoded in JSON. Using the full caps (a 16 MiB PDF plus 32 images of 128 KiB) needs `PRESSJET_MAX_REQUEST_BYTES` of about 28 MiB, because base64 adds a third.

## Sign the final packet

Configure a [server-side signing certificate](../self-hosting.md#signing) before calling `POST /v1/sign`. Send the PDF and a `signature` object with `name`, `reason`, and an RFC 3339 `signingTime`. Attach or merge any supporting pages before signing the final bytes. For a multi-party approval flow, read the [native signing pilot](../signing.md), or
[sign with your own database](../signing-library.md) to keep every record in your own storage.

The [OpenAPI contract](../../spec/openapi.yaml) describes exact fields, options, and response types.
