# PDF operations

PressJet works with PDFs you already have: it merges them, reorders, rotates, splits and extracts pages, changes text, paints stamps and watermarks, rasterizes pages to images, redacts content permanently, fills and flattens forms, and encrypts with AES-256.

Create or assemble a PDF, apply edits and review the output before certifying or signing it.
The [capability matrix](capabilities.md) identifies interfaces and release versions.

| Operation | Behavior and boundaries | Implementation and checks |
| --- | --- | --- |
| Merge and append | Combine unsigned, unencrypted PDFs in order. Merge preserves available structure trees, including a single document root for tagged inputs. Merging creates a new document. Profile claims and interactive forms need separate handling. | [Merge and tests](../crates/pressjet-engine/src/merge.rs) · [Tag merge](../crates/pressjet-engine/src/merge/tags.rs) · [HTTP use](api/operations.md#merge-pdfs) |
| Organize pages | The browser packet builder reorders, duplicates, rotates, inserts, extracts and splits selected pages locally. The new PDF retains page content, font and image resources, inherited page size and crop, and existing rotation plus any requested turns. Bookmarks, page labels and document metadata are omitted. Signed or encrypted files and inputs with tags, forms, optional content layers, embedded files or output intents are refused. Selected pages with annotations are also refused. | [Page assembly and checks](../crates/pressjet-engine/src/merge/pages.rs) · [Browser tool](https://pressjet.dev/packet-builder/) |
| Overlay and watermark | Place text, images, vector marks or barcodes on selected pages. Positions use displayed top-left coordinates. Marks are artifacts in tagged PDFs. The operation refuses signed, encrypted and permissions-restricted inputs. | [Overlay and tests](../crates/pressjet-engine/src/overlay.rs) · [HTTP use](api/operations.md#paint-marks-over-pdf-pages) |
| Edit text | Replace words in the font, size and color they had. The rest of the line and paragraph moves, and right-aligned and centered text stays aligned. A request that cannot be applied cleanly fails. The operation refuses signed and encrypted inputs and invisible text over scans, and it is not a redaction. | [Guide](edit-text.md) · [Text editing and tests](../crates/pressjet-engine/src/text_edit.rs) |
| Rasterize and preview | Rasterize existing PDFs with Hayro, or render JSON and preview its pages. Scale and page caps affect cost and output. This is page imaging. | [Raster and tests](../crates/pressjet-engine/src/raster.rs) · [Preview endpoint](api/render.md#get-a-png-preview) |
| Redact | Plan, preview and apply a document-bound redaction. A preview masks proposed areas for review. Applying reconstructs a flattened PDF from redacted page pixels, so interactive forms, tags and selectable text are lost. Run untrusted inputs in the bounded CLI child process. | [Redaction guide](guides/redaction.md) · [Implementation](../crates/pressjet-engine/src/redact.rs) · [Reader checks](../scripts/check-redaction.py) |
| Create and fill AcroForms | JSON and selected HTML controls produce fillable fields. In-process Rust exports and imports field values and flattens unsigned forms. The CLI exposes flattening. Field appearance, signature fields, scripts, and XFA are subject to the documented restrictions. | [Format](document-format.md#fillable-fields) · [Value operations](../crates/pressjet-engine/src/acroform.rs) · [Form pipeline](../crates/pressjet/tests/pipeline.rs) · [Reader checks](../scripts/check-pdf-readers.py) |
| Navigation and metadata | Create outlines from headings, named destinations and profile-compatible links. Set title, author, language, creation date and profile-specific associated files at generation. | [Format reference](document-format.md#structure-standards-and-anchors) · [Attachments](../crates/pressjet-engine/src/layout/attachments.rs) · [Profile checks](../bench/pdf-profiles/check-native.py) |
| Encrypt | Apply password-based AES-256 and PDF permission flags to supported unsigned PDFs. Reader enforcement of permissions varies. The native mutation paths reject encrypted input. | [Encryption and tests](../crates/pressjet-engine/src/encrypt.rs) · [Encryption API](pdf-signatures.md#encrypt) |
| Verify provenance | Signed page codes bind an identifier, source digest and page data. Use PAdES validation to check signed PDF byte ranges and use signing evidence to verify an electronic agreement. | [Page verification](verification.md) · [Code and tests](../crates/pressjet-engine/src/verification.rs) · [Agreement verification](signing-workflows.md) |

A visible signature, stamp or barcode can be copied as artwork. Treat the signed PDF bytes or
the separately verified evidence as authoritative for their respective claims.

The [local document workspace](../tools/document-workspace/processing.md) cover
reviewing scanned text before adding a search layer and comparing a lossless optimization
candidate against the source's text, links, structure and rendered pages.
