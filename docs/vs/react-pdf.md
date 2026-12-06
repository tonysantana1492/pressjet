# PressJet vs react-pdf

`@react-pdf/renderer` builds PDFs from React components in the browser or Node.js, with
pagination, forms, hyphenation and Knuth–Plass line breaking. PressJet renders the same kinds of
documents from JSON, JSX, print HTML or react-pdf components, natively or in WebAssembly.

## Choose PressJet when

- You want to keep your react-pdf components: the [`@pressjet/wasm/react-pdf`](../migrations/react-pdf.md)
  adapter renders them. On a 500-item invoice over HTTP, PressJet took a median 52.73 ms;
  react-pdf 4.9.2 took 2,524.93 ms.
- You also render from **Python, Go, PHP or Rust**, from an **HTTP server**, or from print HTML.
- You need **PDF/UA**, **PDF/A**, **Factur-X**, **PAdES signatures**, **encryption**, merge and
  stamps, templates on a server, batches or e-signature workflows.

## Choose react-pdf when

- Your team only writes React and wants the **component API** and its ecosystem, with custom
  hyphenation callbacks.
- You need a react-pdf component the PressJet adapter does not support yet; check the
  [supported subset](../migrations/react-pdf.md).

## Key differences

| | PressJet | react-pdf |
| --- | --- | --- |
| Authoring | JSON, JSX, HTML, react-pdf components through an adapter | React components |
| Runtimes | Native CLI and server, Rust, WebAssembly | Browser and Node.js |
| Standards | PDF/A, PDF/UA, Factur-X | — |
| Signatures and PDF operations | Yes | — |

## Move from react-pdf

[Migration guide](../migrations/react-pdf.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
