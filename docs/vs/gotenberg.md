# PressJet vs Gotenberg

Gotenberg is a Docker API that prints HTML, URLs and Markdown with Chromium, converts Office
files with LibreOffice, and manipulates PDFs. PressJet renders JSON and print HTML with its own
engine, without a browser, and adds templates, standards and signing workflows.

## Choose PressJet when

- You render **your own data** into invoices, statements, labels or contracts and want it fast and
  small: on a 500-item invoice, PressJet took a median 25.90 ms over HTTP against 306.34 ms, with
  17.26 MiB of memory against 271.40 MiB. One-page throughput was 516.04 PDFs/s against 3.57.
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
| PressJet JSON | 25.90 ms | 26.24 ms | 17.26 MiB |
| PressJet HTML | 49.31 ms | 50.69 ms | 17.12 MiB |
| Gotenberg 9.10.3 | 306.34 ms | 313.53 ms | 271.40 MiB |

A 20-page invoice batch took 17.7 ms against 333.3 ms, and 200 pages 192.8 ms against
1,198.8 ms. [Method and data](../performance.md)

## Move from Gotenberg

[Migration guide](../migrations/gotenberg.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
