# Fillable PDF forms

PressJet creates fillable PDF forms (AcroForm) from JSON documents and HTML, and in Rust and the full WebAssembly SDK it reads,
fills and flattens existing forms. Forms work in default PDF output and in accessible PDF/UA-1
and PDF/UA-2 documents, where each field takes its place in the reading order.

| Task | How | Where |
| --- | --- | --- |
| Add text, multiline, checkbox, radio, dropdown, list box and signature fields | A `field` node in a JSON document | [Fillable fields](../document-format.md#fillable-fields) |
| Add fields from HTML | `<input>`, `<textarea>` and `<select>` controls | [Fillable controls](../html.md#fillable-controls) |
| Set required, read-only, default values, tab order and appearance | Field properties | [Fillable fields](../document-format.md#fillable-fields) |
| Read the values someone entered | `export_form_values` in Rust | [Rust SDK](rust.md) |
| Fill a form | `import_form_values` in Rust | [Rust SDK](rust.md) |
| Flatten a form into static content | `pressjet form flatten in.pdf out.pdf`, or `flatten_form` in Rust | [CLI reference](../cli.md) |
| Add an empty signature field people sign in a PDF reader | `kind: "signature"` | [Signature fields](../document-format.md#signature-fields-and-draft-copies) |

## Create a form

```json
{
  "type": "field",
  "properties": {
    "name": "applicant",
    "label": "Applicant name",
    "kind": "text",
    "required": true,
    "style": { "width": 180, "height": 22 }
  },
  "children": []
}
```

Render it like any other document with `pressjet render`, `POST /v1/generate` or an SDK. Every
HTTP SDK can build fields with its `field` helper (`Field` in Go), or send the JSON above.

## Fill and flatten an existing form

In Rust, `export_form_values` returns the values as `{"version": 1, "values": {...}}`,
`import_form_values` takes a partial map of the same shape and returns a new PDF, and
`flatten_form` paints the filled widgets into the page. The
[native example](../../crates/pressjet-engine/examples/acroform.rs) renders, fills and flattens a
form. In the [full WebAssembly SDK](../../sdks/wasm/README.md#edit-existing-pdfs-locally),
`renderer.readForm(pdf)` returns the field map directly. Use
`renderer.editPdf(pdf, { values, flatten: true })` to update and flatten in a
single call. Omit `flatten` to keep the form editable. These methods require
a matching build of the full engine. The compact print package omits them.

## Limits

Text values and option labels use WinAnsi characters in editable appearances. XFA forms,
encrypted PDFs and signed PDFs are refused when filling or flattening. Readers differ in how
they edit, navigate and sign fields, so test the readers your users have.
