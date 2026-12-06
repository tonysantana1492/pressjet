# Merge, overlay, rasterize, and sign PDFs

These endpoints work with PDFs you already have: `POST /v1/merge` combines them, `POST /v1/overlay` paints stamps and watermarks, `POST /v1/rasterize` renders pages as images, and `POST /v1/sign` signs them.

These endpoints operate on existing files. The JSON contract uses base64 for binary inputs. HTTP responses that contain PDF bytes can be saved directly.

## Merge PDFs

Send unsigned PDFs in the order you want their pages to appear. Both `/v1/merge` and
`/v1/draw` with `appendPdfs` return HTTP 422 with code `invalid_document` if an input has
a digital signature or a PDF permissions dictionary. Flatten form fields before merging
if their appearance must be retained. Assemble the packet before signing.

The merge retains the source reading order and tag trees of tagged inputs. Any untagged
pages remain untagged. The result is a new document and carries no PDF/A or PDF/UA
conformance claim from its inputs. Validate the complete packet if you need a specific profile.

An encrypted input is refused with HTTP 422 `invalid_document` and the detail
`Encrypted PDFs are not supported; decrypt the file first`, even when its user password
is empty. Decrypt it first, for example with `qpdf --decrypt in.pdf out.pdf`.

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
it returns HTTP 422 with code `invalid_document` for a signed PDF, an encrypted one, or one with
a permissions dictionary. Overlay first, then sign. Scoped API keys need the `overlay` permission.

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

## Sign the final packet

Configure a [server-side signing certificate](../self-hosting.md#signing) before calling `POST /v1/sign`. Send the PDF and a `signature` object with `name`, `reason`, and optionally an RFC 3339 `signingTime`. The signature records the server's clock; a `signingTime` more than 300 seconds from it is refused. A key from a key file needs `sign` in its `operations`. Attach or merge any supporting pages before signing the final bytes. An encrypted PDF is refused with HTTP 422 `invalid_document` and the detail `Encrypted PDFs are not supported; decrypt the file first`, even when its user password is empty; decrypt it first, for example with `qpdf --decrypt in.pdf out.pdf`. For a multi-party approval flow, read [PressJet Sign](../signing.md), or
[sign with your own database](../signing-library.md) to keep every record in your own storage.

The [OpenAPI contract](../../spec/openapi.yaml) describes exact fields, options, and response types.
