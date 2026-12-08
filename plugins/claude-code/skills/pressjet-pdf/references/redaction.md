# Permanently redact an unsigned PDF

Use distinct new output paths. The result contains masked page images and loses
selectable text, metadata, fields and tags. Keep the source and intermediate files private.

Write version 1 selectors to `selectors.json`. For example, to match an exact phrase
on every page, use `{"version":1,"selectors":[{"type":"text","text":"Confidential project"}]}`.
For scans or outlines, use a rectangle with a one-based page, x, y, width and height
in points from the displayed top left.

```sh
pressjet redact plan original.pdf selectors.json plan.json
pressjet redact preview original.pdf plan.json preview.pdf
```

Compare every preview page with the original. Resolve `unmatchedSelectors` with verified
regions and inspect pages marked for review. Add only inspected page numbers to
`reviewedPages` in the selectors file. After any change, create a new plan and preview
with fresh filenames. Keep the same source bytes and plan key throughout.

Once coverage is verified, run `pressjet redact apply original.pdf plan.json redacted.pdf`
with the reviewed plan. If you cannot inspect coverage, return the preview for review.
