# Accessible and archival PDFs

Request a profile and PressJet writes a conforming file: PDF/UA-1 or PDF/UA-2 for accessibility, PDF/A-2b, PDF/A-3b, PDF/A-4 or PDF/A-4f for archiving, a PDF/A and PDF/UA combination, or a Factur-X and ZUGFeRD e-invoice. This guide shows how to request each one and validate the result.

Choose the profile your recipient or workflow requires. PDF/UA targets document accessibility. PDF/A targets long-term preservation. A combination requires validation for each requested profile.

## Build a tagged document

For HTML, set a meaningful `title` and document language, use real headings and lists, and add alternative text to meaningful images. Mark table headers with `th` and the correct scope. In native documents, supply [structure roles and metadata](../document-format.md#structure-standards-and-anchors).

Send a profile alongside the document. This request asks for PDF/UA-1.

```json
{
  "version": 1,
  "profile": "pdf-ua-1",
  "html": "<!doctype html><html lang='en'><head><title>Statement</title></head><body><h1>Statement</h1><p>Your balance is $0.</p></body></html>"
}
```

## Tag forms, tables and language changes

For PDF/UA forms, use a visible label associated with each control. Set the order in the HTML
or native tree so keyboard focus follows the surrounding labels and content. PressJet adds the
widget references to that same structure. Test keyboard navigation, labels, values and choices
with a PDF reader and assistive technology.

For radio groups in HTML, place the inputs in a `fieldset` with a `legend` and give each input
its own associated label. PressJet carries the group name and option names into the PDF. In
native layouts, use `label` for the group and `optionLabel` for each option. Some reader and
screen reader combinations announce a control's role and state without its label, so include
these controls in keyboard checks.

Specify row and column header scopes with HTML `th scope="row"` or `th scope="col"`. PressJet
uses `rowspan` and `colspan` for both layout and table tags. A zero row span extends through
the remaining rows of its group. Rows joined by a span stay on one page, so keep each joined
group short enough to fit in the printable area. For complex associations,
give each `th` an `id` and list the associated IDs in the cell's `headers` attribute. Use
`lang` on a block or an inline element for a passage in another language. In native documents,
use the corresponding [structure properties](../document-format.md#structure-standards-and-anchors).

To distribute a static copy of an unsigned form, use `pressjet form flatten input.pdf output.pdf`
or the Rust `flatten_form` API. The static field keeps its position in the structure tree and
retains a description and its selected state where applicable. PDF/UA validation applies to the
output again after any subsequent edit.

## Archive and validate the output

See [HTML profile values and combined conformance](../html.md). Supply a creation date when requesting archival output, for example `"created": "2026-11-30T15:30:00Z"`. Run veraPDF with the applicable profile and review reading order and alternative text in a PDF reader with assistive technology. Validate sample outputs that cover tables, inline images, and all template variants.

## Electronic invoices

[Embed Factur-X or ZUGFeRD invoice XML](../html.md#factur-x-and-zugferd-invoices) in a PDF/A-3b carrier. Validate invoice business rules and check that the XML totals match the visible PDF as part of your billing workflow.
