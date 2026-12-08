# Forms, assembly and signatures

## Forms

For an editable form, render HTML controls or create native `field` nodes with unique
names, labels and a field kind. For example, place this node on a page.

```json
{"type":"field","properties":{"kind":"text","name":"applicant","label":"Applicant name","style":{"width":180,"height":22}},"children":[]}
```

To fill an existing AcroForm in Rust, read the names with `export_form_values` and pass
a partial values map to `import_form_values`. For a static copy of an unsigned form,
run `pressjet form flatten in.pdf out.pdf`. Check that values still appear in the copy.
Keep the editable original. Signed, encrypted and XFA forms cannot be flattened.

## Assembly and signing

Use MCP `merge_pdfs` with an ordered `pdfs` list of 1–32 workspace files.
Check boundaries with `preview_pages` using `pdf`, one-based `firstPage` and `count`
(up to 8). Finish all edits before signing.

Use `sign_pdf` only for a requested signature with a configured signer. Pass the final
`pdf` and a `signature` object containing the authorized name, reason and signingTime
(RFC 3339 for stdio). For verification with the user's trust anchor, run
`pressjet signatures validate signed.pdf --trust ca.pem`. Report the validation result
and any trust failures separately from rendering success.
