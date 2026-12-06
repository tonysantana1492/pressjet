# Templates

A PressJet template is a layout you write once and render with data many times: an invoice, a
statement, a shipping label, a certificate or a report. You keep the template in a JSON file,
store it on your server or in your repository, and send only the data for each document. Text,
images, barcodes and charts take their values from the data, and parts of the layout repeat for
each item in a list, across as many pages as the data needs.

## What you can do with templates

| Task | How |
| --- | --- |
| Write a template | JSON with two directives, `field` and `each`. [Syntax reference](template-syntax.md) |
| Design one visually | Drag pages and blocks in the [visual template builder](guides/visual-templates.md) at [pressjet.dev/template-builder](https://pressjet.dev/template-builder/). |
| Start from a ready-made template | About 30 templates for invoices, receipts, quotes, statements, contracts, letters, reports, dashboards, labels, certificates, tickets and badges. [Template catalog](catalog/index.md) |
| Check and render locally | `pressjet template check` and `pressjet template render` |
| Render from your app | Every SDK renders a stored template by ID. The TypeScript SDK and the browser renderer can also expand a template in your process. |
| Store and version templates on your server | A template directory, or per-project revisions that you activate and roll back. [Template registry](guides/template-registry.md) |
| Render by ID over HTTP | `POST /v1/templates/{id}/render` with `{"version": 1, "data": {...}}` |
| Render thousands of records | `POST /v1/templates/{id}/batch` renders up to 10,000 records in the background, as separate PDFs or one merged PDF. [Batches](durable-jobs.md#batches) |
| Let a browser render it | A [render ticket](guides/render-tickets.md) lets a web page render one template without an API key. |
| Let an AI agent design or fill it | The MCP tools check and render a template with data, and the [agent guide](agents/templates.md) gives a short prompt for new layouts. |

## Try it in one minute

Install the [PressJet CLI](beta.md), then save [invoice.template.json](agents/examples/invoice.template.json)
and [invoice.data.json](agents/examples/invoice.data.json) to the same directory.

```bash
pressjet template check invoice.template.json invoice.data.json
pressjet template render invoice.template.json invoice.data.json invoice.pdf
```

The invoice flows 24 line items across two A5 pages and repeats the invoice number on each page.
Change a value in `invoice.data.json` and render again. To edit with a live preview, run
`pressjet dev invoice.template.json --data invoice.data.json`.

A template looks like this:

```json
{
  "v": 1,
  "root": ["document",
    ["page", { "size": "A5", "style": { "padding": 32 } },
      ["text", { "style": { "fontSize": 20, "fontWeight": 700 } }, "Invoice ", ["field", "number"]],
      ["each", "items",
        ["view", { "style": { "flexDirection": "row", "justifyContent": "space-between" } },
          ["text", ["field", "name"]],
          ["text", ["field", "amount"]]]]]]
}
```

With `{"number": "INV-1042", "items": [{"name": "Inspection", "amount": "$25.00"}]}` it renders
one heading and one line per item.

## Render a template from your application

Store the template on your server (see the [template registry](guides/template-registry.md)),
then send the data:

=== "curl"

    ```bash
    curl --fail-with-body http://127.0.0.1:8080/v1/templates/invoice/render \
      -H "Authorization: Bearer $PRESSJET_API_KEY" \
      -H "Content-Type: application/json" \
      -d '{"version": 1, "data": {"number": "INV-1042", "items": [{"name": "Inspection", "amount": "$25.00"}]}}' \
      -o invoice.pdf
    ```

=== "Node.js"

    ```js
    import { Pressjet } from "pressjet";

    const pressjet = new Pressjet({ apiKey: process.env.PRESSJET_API_KEY });
    const pdf = await pressjet.renderTemplate("invoice", { number: "INV-1042", items });
    ```

=== "Python"

    ```python
    import os
    import pressjet

    with pressjet.Client(api_key=os.environ["PRESSJET_API_KEY"]) as client:
        pdf = client.render_template("invoice", {"number": "INV-1042", "items": items})
    ```

| SDK | Render one PDF | Keep the PDF on the server | Render many records |
| --- | --- | --- | --- |
| TypeScript | `pressjet.renderTemplate(id, data)` | `pressjet.documents.renderTemplate(id, data)` | `pressjet.batches.render(id, records)` |
| Python | `client.render_template(id, data)` | `client.documents.render_template(id, data)` | `client.batches.render(id, records)` |
| Go | `client.RenderTemplate(ctx, id, data)` | `client.Documents().RenderTemplate(ctx, id, data, nil)` | `client.Batches().Render(ctx, id, records, nil)` |
| PHP | `$pressjet->renderTemplate($id, $data)` | `$pressjet->documents()->renderTemplate($id, $data)` | `$pressjet->batches()->render($id, $records)` |

Without a server, the TypeScript SDK expands a template in your process with `expandTemplate`
from `pressjet/template` and renders it with the local renderer or `@pressjet/wasm`.

## Templates and the visual builder

The [visual template builder](guides/visual-templates.md) edits the same tuples and adds blocks
the JSON grammar does not have yet: tables, SVG, form fields and blocks shown only when a data
key is true. The builder renders all of them in the browser. The CLI, the SDKs and the server
render the grammar in the [syntax reference](template-syntax.md); a builder template that uses
only that grammar can be saved as `{"v": 1, "root": ...}` and rendered anywhere.

## Related

- [Template syntax reference](template-syntax.md)
- [Template registry: store, version and roll back](guides/template-registry.md)
- [Template gallery](examples/index.md)
- [Design templates with an AI agent](agents/templates.md)
- Signing has its own templates: [PressJet Sign](signing.md) prepares agreements from a template,
  and [PressJet Cloud envelope templates](cloud/templates-and-bulk-send.md) reuse
  documents, recipients and fields.
