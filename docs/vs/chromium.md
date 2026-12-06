# PressJet vs headless Chrome (Puppeteer, Playwright, Browserless)

Printing with headless Chrome means running a browser: your app loads a page, waits for it, and
calls `Page.pdf()`, or sends HTML to a browser service such as Browserless. PressJet compiles
print HTML or a JSON document with its own engine and never starts a browser.

## Choose PressJet when

- You print **documents from your data**: invoices, statements, contracts, labels. On a 500-item
  invoice PressJet took a median 52.73 ms over HTTP; the Browserless Chromium container took
  804.84 ms and used 817.73 MiB of memory against 25.65 MiB.
- You want predictable output with **no page JavaScript, no URL fetching** and no browser sandbox
  to operate.
- You need what a browser does not give you: **PDF/A, PDF/UA, Factur-X, PAdES signatures,
  encryption, templates, batches, a layout check** and e-signature workflows.
- You want to render in the **browser or at the edge** with WebAssembly instead of a server-side
  browser.

## Choose headless Chrome when

- You print **live web pages**, dashboards or apps that need JavaScript to render.
- Your layout depends on CSS that only a browser implements; PressJet supports a defined
  [print CSS subset](../html.md).
- You already run browser automation and PDF output is a small part of it.

## Key differences

| | PressJet | Headless Chrome |
| --- | --- | --- |
| Runtime | One small binary or container, or WebAssembly | A Chromium process per worker |
| Input | JSON or print HTML | Any page |
| JavaScript and URLs | Not executed or fetched | Executed and fetched |
| Accessible and archival PDFs | PDF/UA-1, UA-2, PDF/A | — |
| Templates, signing, encryption | Yes | — |

## Move from Puppeteer or Playwright

[Migration guide](../migrations/chromium.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
