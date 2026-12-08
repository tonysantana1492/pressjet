# Reusable templates and invoices

Start with the user's template when available. For a two-page example, copy
[the template](../assets/invoice.template.json) and [its data](../assets/invoice.data.json)
into the workspace. The example has 24 line items and a total of $600.00.

```sh
pressjet template check invoice.template.json invoice.data.json
pressjet template render invoice.template.json invoice.data.json invoice.pdf
```

A v1 template has a `root` tree. Each node is an array of a type, properties and children.
`["field", "customer"]` reads a value. Inside `["each", "items", …]`, fields resolve
against the current item. Keep a line item together with `wrap: false`. Use fixed text
for recurring headers and a page number footer.

Supply formatted amounts and the computed total as data. Check currency, rounding and
totals against the source. The renderer binds fields verbatim. For batch work, check
each populated template and give each output a distinct path. Report failed records.
