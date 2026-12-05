# Review OCR and optimize PDFs locally

These pilots run from the repository checkout. Set up the pinned Python dependencies
and install the Tesseract language data and qpdf for the operations you use.

```sh
python3 -m venv .venv-document-workspace
.venv-document-workspace/bin/pip install -r tools/document-workspace/requirements-processing.txt
```

## Add a reviewed text layer

```sh
.venv-document-workspace/bin/python tools/document-workspace/processing_pdf.py ocr-prepare \
  scan.pdf review.html --pages 1,3-5 --language spa
.venv-document-workspace/bin/python tools/document-workspace/processing_pdf.py ocr-apply \
  scan.pdf pressjet-ocr-review.json searchable.pdf
```

Open the local HTML after preparation. Choose a page, focus any word to highlight its
location and edit its text if needed. The displayed confidence comes from Tesseract.
Mark each page checked to export its review. Press Ctrl+C during preparation to cancel.
The report contains private document material and stays in the local working directory.
Use `--language eng` for English and `--tessdata` for a different local model directory.

The export is bound to the source digest. It accepts scanned pages without existing
selectable text and places an invisible text layer at the recognized lines, including on
rotated pages. The provided font must cover the reviewed text. Before saving a separate
PDF, the pilot checks rendered pixels at 144 dpi and recovers the complete text in line
order. It accepts up to 40 PDF pages, 32 MiB source bytes and 48 million pixels per pass.
PDFs with signature evidence, encryption, forms, tags or output intents are outside the OCR pilot.

Two synthetic two-page scans used English and Spanish text, with a rotated second page
and accents in the Spanish sample. Tesseract 5.5.0 recognized all 22 English words and all
24 Spanish words. Preparation took 0.31–0.76 seconds per page and the process peak was
about 81 MiB on a Core i7-1265U Linux host. Poppler extracted both texts in reading order
after application. Pixels matched at 144 dpi. These are samples of clean, typed material.

## Inspect and optimize

```sh
.venv-document-workspace/bin/python tools/document-workspace/processing_pdf.py inspect original.pdf
.venv-document-workspace/bin/python tools/document-workspace/processing_pdf.py optimize original.pdf smaller.pdf
```

Inspect reports page geometry, fonts, images, links, metadata, attachments, form values and
the tag tree fingerprint. Optimize uses qpdf to recompress streams losslessly and compress
the object table. It checks both files with qpdf and compares the inspection properties,
including decoded text hashes and rendered pixels at 144 dpi. It writes a copy only when
those properties agree and the new file is smaller. The JSON report includes candidate and
original sizes and digests. Signed, encrypted or incrementally updated PDFs and files with
declared output intents are outside the optimization pilot. The sampled pixel and tag checks
cover the reported properties.

| Fixture | Original | Optimized | Saved |
| --- | ---: | ---: | ---: |
| Local invoice | 31,438 bytes | 29,153 bytes | 2,285 bytes |
| Tagged inventory with a link | 17,913 bytes | 15,432 bytes | 2,481 bytes |

Both candidates reopened with the same text and page pixels. The tagged sample also kept its
link and structure fingerprint. The pilot used qpdf 12.3.2.

[Tesseract word data](https://tesseract-ocr.github.io/tessdoc/Command-Line-Usage.html)
· [qpdf lossless compression options](https://qpdf.readthedocs.io/en/stable/cli.html#optimizing-file-size)
