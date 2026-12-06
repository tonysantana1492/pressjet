# PressJet vs WeasyPrint

WeasyPrint is a browserless HTML and CSS print engine with a Python API and CLI, with print CSS,
links, bookmarks, forms, PDF/A and PDF/UA. PressJet is also browserless and adds a JSON document
format, templates, PDF operations, signatures and an HTTP server.

## Choose PressJet when

- Speed and memory matter: on a 500-item invoice PressJet took a median 52.73 ms over HTTP;
  WeasyPrint 70.0 took 2,419.25 ms.
- You want an **HTTP API**, SDKs for TypeScript, Python, Go, PHP and Rust, or **WebAssembly** in
  the browser.
- You need **templates** stored on a server, **batches**, **PAdES signatures**, **encryption**,
  **merge and stamps**, **Factur-X**, a [layout check](../layout-report.md) or e-signature
  workflows.
- You want PDF/A and PDF/UA output **checked with veraPDF in CI** for the profiles PressJet
  generates.

## Choose WeasyPrint when

- You want an **in-process Python** library with no separate server or binary.
- Your HTML relies on CSS features WeasyPrint supports and PressJet's
  [print CSS subset](../html.md) does not.
- You need to load resources from **URLs** during rendering.

## Key differences

| | PressJet | WeasyPrint |
| --- | --- | --- |
| Interface | CLI, HTTP server, Rust, WebAssembly, SDKs | Python API and CLI |
| Input | JSON or print HTML | HTML and CSS |
| PDF/A and PDF/UA | Generated and validated in CI | Generated; validation is up to you |
| Templates, signing, PDF operations | Yes | — |

## Move from WeasyPrint

[Migration guide](../migrations/weasyprint.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
