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
head -c 32 /dev/urandom > plan.key && chmod 600 plan.key
pressjet redact plan original.pdf selectors.json plan.json --plan-key-file plan.key
pressjet redact preview original.pdf plan.json preview.pdf --plan-key-file plan.key
pressjet redact apply original.pdf plan.json redacted.pdf --plan-key-file plan.key
```

Before applying, inspect all the pages in the preview against the original. The preview has the same masked pixels as the final PDF, plus a banner. A preview may contain sensitive material you have yet to select. Keep the original, selectors, plan, and preview within the same trust boundary. The plan contains region coordinates and a digest of the original, and PressJet refuses it against any differing source bytes.

The plan ID is an HMAC-SHA256 of the plan under the plan key. `preview`, `apply` and `batch` accept a plan only with the key that issued it, so an edited plan, for example one with pages added to `reviewedPages`, is refused even if its ID is recomputed. Every command that issues or reads a plan requires `--plan-key-file`: a file of 32 to 1024 secret bytes, used as is. Make one key per workflow or per person and keep it private (mode 600), away from the plans; anyone who can read it can issue plans. A plan issued under another key is refused with "a plan issued under another plan key; build a new plan".

- `rectangle` uses points (1/72 of an inch), with the origin at the top left of the displayed crop box after page rotation. Page numbers start at 1.
- `page` masks the entire displayed page. It retains the page in the output.
- `image` counts visible-page paint occurrences in interpretation order, starting at 1. Omit `occurrence` to select every occurrence on the page. A mask uses the occurrence's bounding rectangle, including overlapping material.
- `text` matches case-sensitive Unicode-normalized text and collapses whitespace. `regex` uses Rust regex syntax with the same normalized page text. Backreferences, look-around, and empty matches are refused. Text matches do not span pages. Omit `page` on either selector to search every page.
- Document metadata is discarded for every output. For a metadata-only rebuild, use `{"version":1,"selectors":[],"scrubMetadata":true}`. Metadata drawn visibly on a page requires a region mask.

Search works with supported, positioned PDF text. Scans, outlines drawn as paths, unusual encodings, or nontrivial reading order may require rectangles, image selections, or full-page masks. Use the original and preview to check all selected terms and supplemental regions. The plan's `review` entries identify pages with indicators such as raster content, missing text mappings, or ambiguous text order. `vectorTextPossible` marks a page that may show text drawn as vector shapes, which search cannot see: a page with more than 100 glyph-shaped filled paths in text rows and no searchable text under them, as text converted to outlines produces, and, for a `text` or `regex` selector without a `page`, every page where that selector found nothing but which holds a glyph-sized vector shape (a curved or slanted outline up to an inch tall) without searchable text under it. Rules, borders, table cells, bars, barcodes and 2D codes have straight, axis-aligned edges and are not counted. To acknowledge a flagged page after inspecting and correcting its regions, add that page number to `reviewedPages` in the request and generate a new plan and preview. A selector that had no matches appears in `unmatchedSelectors` using its one-based request index. Replace that selector with a region verified against the original before applying.

## Apply several plans

Build and inspect each plan first, with the same key file. Each job runs independently. Paths are relative to the manifest's folder and must stay inside it: a job whose path is absolute, contains `..`, or leads outside the folder through a symbolic link fails with `invalid_path` and writes nothing.

```json
{
  "version": 1,
  "jobs": [
    {"input": "original.pdf", "plan": "plan.json", "output": "batch-redacted.pdf"}
  ]
}
```

```sh
pressjet redact batch batch.json --plan-key-file plan.key
```

The command prints one JSON summary with a result per job. A failed job reports `invalid_path`, `invalid_input` (the PDF cannot be read), `invalid_plan` (the plan cannot be read), `redaction_refused` (the plan does not apply: another source, another key, unmatched selectors, pages awaiting review, or a limit) or `output_error`. Its exit status is nonzero if any job fails. Successful jobs remain available, and failed jobs publish no new output. All CLI modes create private files and refuse to overwrite any destination.

## Limits and compatibility

Redaction accepts up to 32 MiB of source bytes, 20 pages, 32 selectors, 256 regions, and eight prior incremental revisions. The default pixel budget is 24 million across all pages, configurable through `PRESSJET_MAX_PIXELS` up to a redaction ceiling of 35 million. Output is bounded by the engine response limit. Planning, previewing and applying each stop after 30 seconds ("Redaction time budget exceeded"), checked between pages and while a page is read; the CLI reads `PRESSJET_REDACTION_TIMEOUT_MS` (100 to 600 000). Before any page is rasterized, the drawing work of all pages is measured, and a document over a fixed budget of 20 million units (path elements, 16 per glyph, and image pixels / 64; the largest 20-page document in PressJet's test corpus measures about 1.1 million) is refused as "Redaction budget exceeded". Neither refusal leaves output. Encrypted inputs, PDFs with signature evidence or unsupported revision history, and renderer-reported incomplete output are refused.

The original rectangle array command continues to work. It uses the same rasterization and masking path.

```sh
pressjet redact original.pdf rectangles.json redacted.pdf
```

Rust callers can use `plan_redaction`, `preview_redaction`, and `apply_redaction` from the engine with in-memory PDF bytes and explicit `Limits` (`maximum_redaction_millis` sets the time budget). These issue and accept plans under a random key generated once per process, so a plan is valid only in the process that issued it, and a restart invalidates outstanding plans. To keep plans across processes or restarts, pass `RedactionOptions::default().with_plan_key(RedactionPlanKey::new(&secret)?)` to `plan_redaction_with`, `preview_redaction_with` and `apply_redaction_with`, or to `pressjet::Renderer::with_redaction_options`, and keep the secret out of the plan's storage. The same interfaces compile for `wasm32-wasip1`. The batch manifest and file handling belong to the native CLI.
