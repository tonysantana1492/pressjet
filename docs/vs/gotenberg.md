# PressJet vs Gotenberg

Gotenberg is a Docker API that prints HTML, URLs and Markdown with Chromium, converts Office
files with LibreOffice, and manipulates PDFs. PressJet renders JSON and print HTML with its own
engine, without a browser, and adds templates, standards and signing workflows.

## Choose PressJet when

- You render **your own data** into invoices, statements, labels or contracts and want it fast and
  small: on a 500-item invoice, PressJet took a median 52.73 ms over HTTP against 536.87 ms, with
  25.65 MiB of memory against 573.20 MiB. One-page throughput was 592.8 PDFs/s against 3.52.
- You want **reusable templates** stored on the server, batches, and SDKs in five languages.
- You need **Factur-X**, **PAdES B-T to B-LTA**, a [layout check](../layout-report.md), barcodes,
  charts, or **electronic signature workflows**.
- You do not want a browser in your rendering path: PressJet runs no page JavaScript and fetches no
  URLs.

## Choose Gotenberg when

- You convert **Office documents** (Word, Excel, PowerPoint) or **Markdown**.
- You print **live web pages by URL** or pages that need JavaScript to render.
- You need to **convert or remediate existing PDFs** to PDF/A or PDF/UA, or validate them.
- Your HTML depends on browser-specific CSS that PressJet's [print CSS](../html.md) does not cover.

## Key differences

| | PressJet | Gotenberg |
| --- | --- | --- |
| Engine | Native Rust layout, no browser | Chromium and LibreOffice |
| Inputs | JSON, HTML with print CSS, templates | URLs, HTML, Markdown, Office files |
| PDF operations | Merge, overlay, redact, encrypt, sign, rasterize, forms | Merge, redact, encrypt, sign |
| PDF/A and PDF/UA | Generates them | Converts, remediates and validates |
| Templates | Yes, with a versioned registry | — |
| Signing workflows | Yes | — |

## Measured

| 500-item invoice, warm HTTP | Median | p95 | Peak RAM |
| --- | ---: | ---: | ---: |
| PressJet JSON | 52.73 ms | 92.91 ms | 25.65 MiB |
| PressJet HTML | 108.21 ms | 192.86 ms | 25.65 MiB |
| Gotenberg 9.10.3 | 536.87 ms | 666.30 ms | 573.20 MiB |

A 20-page invoice batch took 36.6 ms against 425.2 ms, and 200 pages 276.1 ms against
1,453.5 ms. [Method and data](../performance.md)

## Move from Gotenberg

[Migration guide](../migrations/gotenberg.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
