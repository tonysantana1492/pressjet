# Template syntax reference

A template is a JSON object with two members: `"v": 1` and a `root` that holds one document.
Each node is a tuple `[kind, properties?, ...children]`, and two directives, `field` and
`each`, connect the layout to the data. Expanding a template with data produces an ordinary
[native document](document-format.md), so every style, page and pagination property of the
document format works in a template. The [template schema](/docs/spec/template.schema.json)
describes the same structure for editors and validators.

```json
{
  "v": 1,
  "root": ["document", { "title": "Invoice" },
    ["page", { "size": "A4", "style": { "padding": 40 } },
      ["text", "Invoice ", ["field", "number"]],
      ["each", "items", ["text", ["field", "name"], " · ", ["field", "amount"]]]]]
}
```

## Nodes

| Node | Tuple | Children |
| --- | --- | --- |
| Document | `["document", properties?, ...pages]` | Pages, or `each` that repeats a page |
| Page | `["page", properties?, ...blocks]` | Blocks |
| View | `["view", properties?, ...blocks]` | Blocks: a Flexbox container |
| Text | `["text", properties?, ...spans]` | Strings, `field`, nested `text` spans, inline `image`, `each` |
| Image | `["image", {"src": ...}]` | None. `src` is embedded PNG or JPEG base64, or a `field` |
| Barcode | `["barcode", {"format": ..., "value": ...}]` | None. `value` can be a `field` |
| Chart | `["chart", {"kind": ..., "categories": ..., "series": [...]}]` | None. `categories` and series `values` or `points` can be a `field` |

A block is a `view`, `text`, `image`, `barcode`, `chart` or an `each` that repeats one of them.
The properties object is optional; when it is left out, the node has no properties. Its members
are the [native properties](document-format.md#nodes) of that node, written literally: style,
page size, `fixed` headers and footers, `break`, `keepTogether`, `role`, `alt` and the rest.

## Directives

| Directive | Where | What it does |
| --- | --- | --- |
| `["field", "key"]` | A text span, an image `src`, a barcode `value`, a chart's `categories` or a series' `values` or `points` | Replaced by the value of `key` in the current record |
| `["each", "key", child]` | Wherever `child` is allowed: a page, a block or a span | Repeats `child` once per element of the array at `key`, in order; each element becomes the current record |

**Scope.** The data you pass is the first record. Inside `each`, the current element is the
record, including inside nested `each`. Keys are the record's own keys, matched literally; there
are no paths such as `customer.name`. Give the record the keys it needs, for example by
flattening `customer.name` into `customerName` in your application.

**Values.**

| Binding | Accepts |
| --- | --- |
| Text span | A string or a finite number |
| Image `src` | A base64 PNG or JPEG, with or without a `data:image/png;base64,` prefix |
| Barcode `value` | A string or a finite number |
| Chart `categories` | An array of strings |
| Chart series `values` | An array of numbers |
| Chart series `points` | An array of `[x, y]` number pairs |
| `each` | An array of objects |

Literal text is never interpolated: `"Total: {total}"` prints those characters. Format dates,
amounts and identifiers in your application and pass them as strings when their exact form
matters.

## Errors

Expansion stops at the first problem and names its place in the template as a JSON Pointer:

```text
Pressjet template at /root/2/2/2: missing JSON field "number"
Pressjet template at /root/1/3: each field must be an array
Pressjet template at /root/1/2/3: field must be a string or finite number
Pressjet template at /root/1/2/1/src: expected embedded PNG or JPEG base64
Pressjet template at /root: document needs at least one page
```

A missing key, a value of the wrong type and an unknown directive are errors. An `each` over an
empty array produces nothing; the expanded document must still contain a page. After expansion,
the [layout check](layout-report.md) reports overflowing text, missing glyphs, small barcodes and
the other layout findings, located in the expanded document.

## Limits

| Limit | Value |
| --- | --- |
| Template depth | 32 levels |
| Expansion work | 500,000 steps for the template and 500,000 for the expansion |
| Text and property size | 16 Mi UTF-16 units in total for each budget |
| One text child | 100,000 UTF-16 units |
| Template ID on a server | Lowercase letters, digits and hyphens, up to 64 characters |

The page, node and image limits of rendering apply to the expanded document.

## What the grammar does not have

The v1 grammar has no conditionals, expressions, arithmetic, formatting functions, includes or
table node. Prepare the values in your application instead: compute totals, format amounts,
and drop records you do not want to show before you render. A row of a table is a `view` with
`flexDirection: "row"` repeated with `each`; repeat a header with `fixed: true` on each page.

The [visual template builder](guides/visual-templates.md) adds tables, SVG, form fields and a
`["when", "key", child]` directive that shows a block when the key is true. Those blocks render
in the builder; the CLI, the SDKs and the server render the grammar on this page.

## Check and render

| Where | Check | Render |
| --- | --- | --- |
| CLI | `pressjet template check template.json data.json` | `pressjet template render template.json data.json out.pdf` |
| Live preview | `pressjet dev template.json --data data.json` | |
| Node | `pressjet-template check template.json data.json` | `pressjet-template render template.json data.json out.pdf` |
| TypeScript | `expandTemplate(template, data)` then `checkLocal` | `renderLocal(expandTemplate(template, data))` |
| HTTP | | `POST /v1/templates/{id}/render` for a [stored template](guides/template-registry.md) |
| MCP | `check_document` with `template` and `data` | `render_document` with `template` and `data` |

`check` prints `ok`, the page count and up to three diagnostics, errors first, and exits with
status 1 for a layout error. Use `-` for a JSON input read from standard input, or for PDF
output on standard output.
