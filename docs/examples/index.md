# Template gallery

For ready-to-use templates with previews, fields and render commands, see the
[template catalog](../catalog/index.md). This page keeps the original examples.

Start from a template close to the document you need. Each one comes with its source and sample
data and renders with the CLI, the SDKs or a server. The previews are the first page, rendered
by PressJet Beta 9 with its built-in fonts from the synthetic sample data.

<div class="pj-cards" markdown>
<a class="pj-card" href="../templates/"><img src="previews/invoice.png" alt="First page of the invoice template: a heading and a list of line items with amounts"><small>Template · A5 · 2 pages</small><b>Invoice</b><span>24 line items flowing across pages, the invoice number repeated on each page and the total after the last item.</span></a>
<a class="pj-card" href="statement/"><img src="previews/statement.png" alt="First page of the account statement: account header and a table of transactions"><small>HTML and print CSS · A5 · 2 pages</small><b>Account statement</b><span>A repeating account header, a table header repeated on every page and page numbers in the footer.</span></a>
<a class="pj-card" href="shipping-labels/"><img src="previews/shipping-labels.png" alt="A shipping label with a box number and a delivery address"><small>Template · 105 × 148 mm</small><b>Shipping labels</b><span>One label per record with explicit page breaks, ready for a label printer.</span></a>
<a class="pj-card" href="../agents/templates/#long-original-documents"><img src="previews/section-report.png" alt="A report with a title, section headings and paragraphs"><small>Starter in the npm package</small><b>Section report</b><span>Title, sections and paragraphs from nested lists, for reports of any length.</span></a>
</div>

| Template | Source | Sample data |
| --- | --- | --- |
| Invoice | [invoice.template.json](../agents/examples/invoice.template.json) | [invoice.data.json](../agents/examples/invoice.data.json) |
| Account statement | [statement.html](files/statement.html) | Built into the HTML |
| Shipping labels | [shipping-labels.template.json](files/shipping-labels.template.json) | [shipping-labels.data.json](files/shipping-labels.data.json) |
| Section report | `section-report` in the npm package | [section-report.data.json](files/section-report.data.json) |
| Dispatch slips | `dispatch-slips` in the npm package: one label per page | [dispatch.data.json](../agents/examples/dispatch.data.json) |
| Dispatch list | `dispatch-list` in the npm package: one flowing list | [dispatch.data.json](../agents/examples/dispatch.data.json) |

Render any of them:

```bash
pressjet template check invoice.template.json invoice.data.json
pressjet template render invoice.template.json invoice.data.json invoice.pdf
pressjet dev invoice.template.json --data invoice.data.json   # live preview while you edit
```

The three starters ship with the TypeScript SDK; with `pressjet` installed in a Node project, run
`npx pressjet-template render section-report section-report.data.json report.pdf`. Open any
template in the [visual template builder](https://pressjet.dev/template-builder/) to edit it in
the browser, or store it on your server with the [template registry](../guides/template-registry.md).

Before you integrate a template, render your largest record and run the
[layout check](../api/check.md) to catch text that overflows or a barcode too small to scan.
