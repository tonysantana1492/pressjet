# Accessible and archival PDFs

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

## Archive and validate the output

See [HTML profile values and combined conformance](../html.md). Supply a creation date when requesting archival output, for example `"created": "2026-11-30T15:30:00Z"`. Run veraPDF with the applicable profile and review reading order and alternative text in a PDF reader with assistive technology. Validate sample outputs that cover tables, inline images, and all template variants.

## Electronic invoices

[Embed Factur-X or ZUGFeRD invoice XML](../html.md#factur-x-and-zugferd-invoices) in a PDF/A-3b carrier. Validate invoice business rules and check that the XML totals match the visible PDF as part of your billing workflow.
