# Verify PDFs before switching

Before switching renderers, render the same records with both engines and compare text, pages, layout and standards, so you know exactly what changes.

Choose a normal record, the largest expected input, a sparse record, and one with long names or multilingual text. Use the same data, fonts, images, time zone, and date formatting in both engines.

## Compare content and pagination

Install Poppler, then capture the page counts and extracted text from both PDFs.

```bash
pdfinfo baseline.pdf | grep '^Pages:'
pdfinfo candidate.pdf | grep '^Pages:'
pdftotext -layout baseline.pdf baseline.txt
pdftotext -layout candidate.pdf candidate.txt
diff -u baseline.txt candidate.txt
```

Spacing differences can be expected. Review missing or reordered text, totals, page starts, repeated table headings, page numbers, and clipped footers. Open a short and a long candidate PDF to inspect the first, middle, and last pages.

## Establish release criteria

1. Run [layout diagnostics](../layout-report.md) for each fixture and resolve errors.
2. Agree on which differences in whitespace and pagination are acceptable and keep one baseline per document family.
3. Validate [PDF profiles](../guides/pdf-profiles.md) or signatures when your workflow requires them.
4. Compare latency, CPU, and memory using the same input and deployment conditions.
5. Keep the old renderer available while reviewing the first production outputs.

Keep the fixtures and checks in your application's tests so font or CSS changes have a baseline.
