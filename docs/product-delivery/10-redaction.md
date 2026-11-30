# 10 · Remove sensitive content from a PDF

The recipient of a redacted copy must be unable to recover the selected material. Begin with a bounded input class and publish its limits. The first release candidate may flatten supported pages to sanitized images. Make that choice explicit because it affects search, accessibility, signatures, file size and text quality.

1. Define an operation on supplied PDF bytes plus one or more rectangles. Use one-based page numbers and points from the displayed crop box's top left after rotation. Validate page, bounds, overlap, page size and total output pixels. Accept only inputs the reader can decode completely under the configured budget.
2. For the initial flattened mode, render each supported page in isolation, apply opaque redaction to the pixels before encoding and construct a fresh PDF from the sanitized page images. Round the redaction outward to pixel boundaries. Exclude source streams, thumbnails, metadata, tags, annotations, embedded files, optional layers and revision history. Explicitly refuse signed or encrypted inputs in this first slice. Return either a complete new output or a structured error.
3. Include synthetic secrets in selectable text, scanned pixels, rotated pages, linked annotations, attachments, metadata and old revisions. Test partially covered text and adjacent visible content. The caller controls the rectangle and must review its coverage. Supply a preview showing exactly the area that will be removed.
4. Bound peak memory, CPU and output size. Start with a local CLI prototype. Add a separate authenticated server operation only after independent review. Exclude source text and rectangles tied to real documents from logs.

**Release decision.** An independent reviewer inspects PDF objects and extracted streams, runs text extraction and OCR, and rasterizes the saved copy. No seeded secret within the selected area or discarded source-only data may survive. Check visible pixels outside each rectangle against the documented raster tolerance. Verify unsupported inputs and resource exhaustion produce no downloadable partial result. Any recoverable seeded content blocks release.

[Release baseline](01-release-baseline.md)
