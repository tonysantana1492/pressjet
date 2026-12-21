# Migrate from Puppeteer or Playwright

PressJet prints the same HTML without running a browser: it compiles your print CSS into its own layout engine, so renders are faster and use far less memory, and you gain PDF/A, PDF/UA, templates and PAdES signatures. The change is in the call that prints, not in your data code. [PressJet vs headless Chrome](../vs/chromium.md)

Move the final HTML your application prints. Keep your current code that loads records and prepares the document data. If Chrome currently builds part of the document using JavaScript, produce that markup before handing it to PressJet.

## Capture the printable input

Save a representative invoice with its final rows, fonts, images, and print CSS. Check that the HTML contains the rows even if you open the source without running JavaScript. Browser state such as canvas content must become an image or static markup first.

| Browser PDF setting | PressJet equivalent |
| --- | --- |
| Paper size, orientation and margins | Send `format`, `width`, `height`, `landscape` and `margin` in `options` |
| Header or footer template | Use `displayHeaderFooter`, `headerTemplate` and `footerTemplate` in [browser print options](../html.md#browser-print-options) |
| Wait for a selector or for network idle | Complete data preparation first and supply [assets explicitly](../guides/resources.md) |

## Render and compare

```bash
pressjet check invoice.html --pagination chromium
pressjet render invoice.html --pagination chromium -o pressjet.pdf
pressjet render invoice.html -o smart.pdf
```

Start with `chromium` for a browser comparison. PressJet still renders
natively, so font metrics and CSS support can affect the result. Compare
the default `smart` output before fixing page ranges. It can move a short
paragraph to the next page or keep a title with its description.
[Compare the two modes on a four-line paragraph](../guides/pagination.md#compare-html-page-breaks).

Read the diagnostics for unsupported CSS, substituted fonts, and missing resources. Compare totals and page starts on a one-page invoice and a long invoice with repeated headers. Pay particular attention to automatic table widths, float layouts, and mixed-font baselines. [HTML behavior and known differences](../html.md#how-close-it-is-to-chrome)

For a browser-versus-PressJet comparison using the same dataset, follow [the runnable migration sample](../migrate-to-pressjet.md#run-both-comparisons).
