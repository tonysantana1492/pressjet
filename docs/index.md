# PressJet documentation

Generate PDFs from the HTML you already have or from a structured document. Run PressJet inside your app, in the browser, or as an HTTP API you host.

[Generate your first PDF](quickstart.md){ .md-button .md-button--primary }
[Open the playground](https://pressjet.dev/#playground){ .md-button }

## Choose how to run PressJet

| If you want to | Start here |
| --- | --- |
| Export a PDF from a script or a Linux app | [Install the CLI or a local SDK](beta.md) |
| Give multiple apps a shared PDF service | [Run the Docker image](self-hosting.md) |
| Render without an API server in a browser or edge worker | [Use the WebAssembly SDK](sdks.md#browser-and-edge) |

## Build your document

- **Start from HTML.** [Print an existing invoice, report, or label](html.md) using print CSS. Check the [migration guide](migrate-to-pressjet.md) if you already use Puppeteer or react-pdf.
- **Start from data.** [Use a template](templates.md) if the same layout needs to serve many records, or build the [document tree](document-format.md) in your application.
- **Integrate with a service.** [Use the HTTP API](http-api.md) from any language, or choose an [SDK](sdks.md).
- **Diagnose the result.** Use [layout diagnostics](layout-report.md) for page breaks, missing glyphs, and other rendering findings. Use the [error reference](errors.md) for failed requests.
