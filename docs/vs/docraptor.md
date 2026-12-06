# PressJet vs DocRaptor

DocRaptor is a managed HTML-to-PDF API built on Prince, with PDF/A, PDF/UA and PDF/X profiles
and optional JavaScript. PressJet renders print HTML or JSON on your own servers.

## Choose PressJet when

- Documents must **stay on your infrastructure**, or you want no per-document fee: PressJet is
  free to self-host.
- You want **templates**, batches, **PAdES signatures**, **encryption**, merge and stamps,
  **Factur-X**, a [layout check](../layout-report.md) or e-signature workflows.
- You want to render in the **browser or at the edge** with WebAssembly, or in-process from Rust.

## Choose DocRaptor when

- You want a **managed service** and do not want to operate servers.
- You need **PDF/X** for professional print, which PressJet does not produce.
- Your HTML relies on CSS that Prince supports and PressJet's [print CSS subset](../html.md) does
  not, or needs JavaScript.

## Key differences

| | PressJet | DocRaptor |
| --- | --- | --- |
| Hosting | Self-hosted | Managed |
| Engine | PressJet's Rust engine | Prince |
| Profiles | PDF/A, PDF/UA, Factur-X | PDF/A, PDF/UA, PDF/X |
| Templates, signatures, PDF operations | Yes | — |

[Migration planning](../migrate-to-pressjet.md)

[All comparisons](../comparison.md) · [Everything PressJet does](../features.md) · [Performance](../performance.md)
