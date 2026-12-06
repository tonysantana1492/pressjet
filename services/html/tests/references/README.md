# Public invoice fidelity corpus

The originals below are public MIT-licensed templates. Their inputs, repository-owned images and license notices are pinned here so the test can run offline. The reference renderer is WeasyPrint 70.0. These are locally generated references, independent of the Pressjet importer.

| Upstream revision | Features exercised | Result with the original input |
| --- | --- | --- |
| [Sparksuite](https://github.com/sparksuite/simple-html-invoice-template/tree/7d74fe34c862b7712f1a23a3f12147a4a8bd53e1) | Nested layout tables, colspan, responsive rules, a logo, right-aligned prices and total | Sparksuite profile: three items, $385.00 total, logo and both address columns. |
| [Anvil](https://github.com/anvilco/html-pdf-invoice-template/tree/1d6c94d28994fe434b0098219ce284b17662490a) | HTML fragment plus two stylesheets, rowspan, quantity and price columns, running footer and page counters | Anvil profile: three items, $105.00 total, payment terms and numbered footer. |

For Anvil, the reference uses the author's two published stylesheets and horizontal page margins. Its remotely hosted company logo is omitted; the repository includes the footer heart. For Sparksuite the reference renderer resolves the upstream logo URL to the bundled PNG. No network connection is needed at render time.

## Cause and measured correction

The early importer only admitted plain text blocks. The original Sparksuite document stopped at its metadata, and the original Anvil fragment stopped at HTML parsing. Converting the Anvil items to paragraphs in a separate excerpt removed the two-dimensional grid, invoice metadata and payment sections. That excerpt placed the total 318 pt above its reference.

The local migration profiles take the original HTML and translate its reviewed sections into native Pressjet views, text and bundled images. The Anvil profile accounts for the publisher shipping a fragment and two external stylesheets. Each profile encodes the column and print layout once. Each invoice supplies its own text, amounts and number of item rows. New layouts, changed attributes and changed embedded CSS require a review. These profiles support the two pinned designs; they are not a general CSS implementation.

| Original invoice | Native PDF pages | Difference in total right edge | Difference in total top |
| --- | ---: | ---: | ---: |
| Sparksuite | 1 | −0.2 pt | −3.5 pt |
| Anvil | 1 | <0.1 pt | +0.7 pt |

![Original template rendered by WeasyPrint and local migration rendered by Pressjet, for both invoice families](migrated.png)

The end-to-end check compares **every extracted word and its count**, verifies item order and amounts by row, and checks the printed position of each monetary value against the independently rendered HTML. The tolerance is 3 pt horizontally and 12 pt vertically. This is a content and column-placement test. The native profiles approximate typography, borders and spacing. For example, the Sparksuite reference has a box shadow. The Anvil company logo is omitted in both outputs because it was unavailable in the licensed bundle.

The continuation case uses ten uniquely identified line items with longer descriptions. It checks that every item and amount survives, each page containing rows has a single item header and page number, and the total occurs exactly once on the final page. Source structure, unsupported cells and changed invoice values also have unit tests.

## Reproduce

Build the benchmark image and Pressjet binary using the [setup](../../README.md). From the repository root with Linux Docker, Python 3, Poppler and GNU timeout:

```sh
out=$(mktemp -d)
services/html/tests/references/verify.sh "$out"
```

The directory contains the reference PDFs, native PDFs and the multi-page variant. Set `PILOT_IMAGE` or `PRESSJET_BINARY` to use existing builds. The test renders both upstream references offline with WeasyPrint. All native PDFs are written by the Pressjet binary from the migration's JSON. The earlier [paragraph excerpt](anvil/items-pilot.html) is retained as a diagnostic baseline.
