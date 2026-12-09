# Native document layout

Write a Python script that prints the document as JSON, then render it. One command runs the
script with `python3`, writes the PDF and checks it:

```bash
pressjet render build.py -o out.pdf
```

It prints a report, then the first and last line of each page as the PDF's text reads (cells of
one row joined with ` | `):

```text
out.pdf: 3 pages, no layout problems
page 1 (44 lines): Northwind Supply | INVOICE … Page 1 of 3
page 2 (47 lines): SKU | Description | Qty | Amount … Page 2 of 3
```

Add `--text` to print every line of every page. Check identifiers, row counts, totals
and page boundaries. Preview the pages when appearance matters. Fix each diagnostic
at its JSON Pointer and render again. A `sparse_last_page` warning means a
nearly empty last page: tighten spacing or font size a little so it ends a page earlier.

## The script

```python
import json

def n(type, style=None, *children, **props):
    if style:
        props["style"] = style
    return {"type": type, "properties": props, "children": list(children)}

items = json.load(open("items.json"))
page = n("page", {"padding": 40, "paddingTop": 56, "paddingBottom": 56, "fontSize": 10, "lineHeight": 1.3},
    n("text", {"position": "absolute", "top": 24, "left": 40, "fontSize": 8}, "Invoice INV-1",
      fixed=True, hideOnFirstPage=True),
    n("text", {"fontSize": 18, "fontWeight": "bold"}, "Invoice", keepWithNext=True, role="heading", level=1),
    n("table", None,
      columns=[{"header": "SKU", "width": 70}, "Description", {"header": "Amount", "width": 70, "align": "right"}],
      rows=[[i["sku"], i["name"], f"{i['amount']:.2f}"] for i in items]),
    n("text", {"position": "absolute", "bottom": 24, "left": 40, "right": 40, "textAlign": "center",
               "fontSize": 8}, fixed=True, pageNumberText="Page {pageNumber} of {totalPages}"),
    size="A4")

print(json.dumps(n("document", None, page, title="Invoice")))
```

Every node is `{"type", "properties", "children"}`; strings go only inside `text`. A `table`
repeats its header row on every page and never splits a row. A column is a header string or
`{"header", "width", "align", "style"}`; a cell is a string, a number, `None` or a node.
`headerStyle` and `rowStyle` restyle the rows.
A `chart` node (`kind`, `categories`, `series`, `alt`; `pressjet guide` lists the rest) draws a
bar, line, area, pie, donut or scatter chart and never splits across pages.

## Rules

- Set `fontSize` (10 or 11) on the page; the default is 18. Text inherits font, size, color,
  `lineHeight` and `textAlign`.
- A `view` is a flex column. Use `flexDirection: "row"` for cells side by side, and give each
  cell a `width` or `flex: 1`.
- Headings: `keepWithNext: True`. A block that must stay on one page (totals, a signature):
  `keepTogether: True` or `wrap: False`.
- `break: True` starts a new page. A `fixed` text with `position: "absolute"` is a header or
  footer on every page; leave room with the page's padding. `hideOnFirstPage: True` starts it on
  page 2.
- Letters, contracts and reports: `"display": "block"` on the page stacks children as in HTML;
  `textAlign: "justify"` justifies.
- Justified text: `textWrap: "pretty"`, and `hyphens: "auto"` with a `lang` for long words.
  Amount columns: `fontVariantNumeric: "tabular-nums"`. Equal-height cards: `maxLines` with
  `textOverflow: "ellipsis"`.
- Cards: `boxShadow: "0 4pt 12pt rgba(0, 0, 0, 0.2)"` with a `borderRadius`; a header band:
  `backgroundImage: "linear-gradient(90deg, #0ea5e9, #6366f1)"`.
- Numbers are points; strings may use `mm`, `cm`, `in`, `%`. Colors are CSS colors.
- Fonts: Helvetica (default), Times-Roman, Courier, Archivo, with bold and italic. Latin, Greek,
  Cyrillic, Arabic, Hebrew, arrows, math and technical symbols are covered (Arabic and Hebrew by
  the bundled DejaVu Sans fallback); emoji and CJK are not.


## Print HTML with paged media

For manuals and reports, use `string-set` on headings and `string()` in the page margin.
Use `float: footnote` on an inline note and `target-counter(attr(href), page)` on a link’s
`::after` content to print the destination page. Use unique IDs on the destination headings.
A named `@page` rule can change the printable width for an appendix.

Run `pressjet --version` and check that the installed release includes paged media in the
[changelog](https://pressjet.dev/docs/changelog/#010-beta12). Run `pressjet check guide.html` and
`pressjet render guide.html -o guide.pdf --text`. Check that the heading changes, the
note is on the citation page, and the printed reference points to its actual destination.
Edit a page break and render again when testing whether references follow pagination.
The [paged-media Playground](https://pressjet.dev/playground/?example=paged-media#paged-media)
has an editable example and opens a local HTML file in the browser.
