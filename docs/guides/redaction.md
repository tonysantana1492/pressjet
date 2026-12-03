# Permanently redact a PDF

Use the local PressJet CLI to remove sensitive content from an unsigned PDF. It renders every page at 144 dpi, replaces the selected pixels with black, and writes a new image-only PDF. The output contains no source text layer, tags, bookmarks, interactive fields, attachments, metadata, optional layers, thumbnails, or incremental revisions. Visible material outside the selected regions is preserved as pixels. Keep the original if you need its selectable text, form fields, or accessibility structure.

## Inspect a plan before applying it

Create `selectors.json` with the selections you need. This example searches for an exact phrase on every page, matches a case-sensitive regular expression on page 2, and masks an image and a rectangle on page 1.

```json
{
  "version": 1,
  "selectors": [
    {"type": "text", "text": "Confidential project"},
    {"type": "regex", "pattern": "ACCT-[0-9]{6}", "page": 2},
    {"type": "image", "page": 1, "occurrence": 2},
    {"type": "rectangle", "page": 1, "x": 32, "y": 48, "width": 150, "height": 22}
  ]
}
```

```sh
pressjet redact plan original.pdf selectors.json plan.json
pressjet redact preview original.pdf plan.json preview.pdf
pressjet redact apply original.pdf plan.json redacted.pdf
```

Before applying, inspect all the pages in the preview against the original. The preview has the same masked pixels as the final PDF, plus a banner. A preview may contain sensitive material you have yet to select. Keep the original, selectors, plan, and preview within the same trust boundary. The plan contains region coordinates and a digest of the original. PressJet checks the plan digest for changes and refuses it against any differing source bytes. This digest provides integrity checking and can be recomputed by anyone who can rewrite the plan.

- `rectangle` uses points (1/72 of an inch), with the origin at the top left of the displayed crop box after page rotation. Page numbers start at 1.
- `page` masks the entire displayed page. It retains the page in the output.
- `image` counts visible-page paint occurrences in interpretation order, starting at 1. Omit `occurrence` to select every occurrence on the page. A mask uses the occurrence's bounding rectangle, including overlapping material.
- `text` matches case-sensitive Unicode-normalized text and collapses whitespace. `regex` uses Rust regex syntax with the same normalized page text. Backreferences, look-around, and empty matches are refused. Text matches do not span pages. Omit `page` on either selector to search every page.
- Document metadata is discarded for every output. For a metadata-only rebuild, use `{"version":1,"selectors":[],"scrubMetadata":true}`. Metadata drawn visibly on a page requires a region mask.

Search works with supported, positioned PDF text. Scans, outlines drawn as paths, unusual encodings, or nontrivial reading order may require rectangles, image selections, or full-page masks. Use the original and preview to check all selected terms and supplemental regions. The plan's `review` entries identify pages with indicators such as raster content, missing text mappings, or ambiguous text order. To acknowledge a flagged page after inspecting and correcting its regions, add that page number to `reviewedPages` in the request and generate a new plan and preview. A selector that had no matches appears in `unmatchedSelectors` using its one-based request index. Replace that selector with a region verified against the original before applying.

## Apply several plans

Build and inspect each plan first. Each job runs independently and paths are relative to the manifest's folder unless absolute.

```json
{
  "version": 1,
  "jobs": [
    {"input": "original.pdf", "plan": "plan.json", "output": "batch-redacted.pdf"}
  ]
}
```

```sh
pressjet redact batch batch.json
```

The command prints one JSON summary with a result per job. Its exit status is nonzero if any job fails. Successful jobs remain available, and failed jobs publish no new output. All CLI modes create private files and refuse to overwrite any destination.

## Limits and compatibility

Redaction accepts up to 32 MiB of source bytes, 20 pages, 32 selectors, 256 regions, and eight prior incremental revisions. The default pixel budget is 24 million across all pages, configurable through `PRESSJET_MAX_PIXELS` up to a redaction ceiling of 35 million. Output is bounded by the engine response limit. Encrypted inputs (even with an empty user password), PDFs with signature evidence or unsupported revision history, and renderer-reported incomplete output are refused. Decrypt an encrypted input first, for example with `qpdf --decrypt in.pdf out.pdf`.

The original rectangle array command continues to work. It uses the same rasterization and masking path.

```sh
pressjet redact original.pdf rectangles.json redacted.pdf
```

Rust callers can use `plan_redaction`, `preview_redaction`, and `apply_redaction` from the engine with in-memory PDF bytes and explicit `Limits`. The same interfaces compile for `wasm32-wasip1`. The batch manifest and file handling belong to the native CLI.
