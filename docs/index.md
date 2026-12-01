# PressJet documentation

Generate PDFs from print-ready HTML or a structured document. Run PressJet from the command line, in a browser, or as an HTTP API you host.

[Generate your first PDF](quickstart.md){ .md-button .md-button--primary }
[Open the playground](https://pressjet.dev/#playground){ .md-button }

| I want to… | Start here |
| --- | --- |
| Print HTML from an existing application | [HTML and print CSS](html.md) |
| Replace my current PDF renderer | [Choose a migration guide](migrate-to-pressjet.md) |
| Start from a real document | [Browse the template gallery](examples/index.md) |
| Add PDF exports to a backend | [HTTP API](http-api.md) · [SDKs](sdks.md) |
| Run PressJet in my own infrastructure | [Self-host PressJet](self-hosting.md) |
| Fix missing text, fonts, or page breaks | [Troubleshoot a render](guides/troubleshooting.md) |

## Where to run it

Use the [CLI](beta.md#print-your-first-pdf) for scripts and local files. Use an [HTTP server](self-hosting.md#run-it) when multiple applications need the same rendering service. Use the [WebAssembly SDK](guides/browser.md) when your application needs to render in a browser or edge worker. The [deployment comparison](run-modes.md) explains the trade-offs.
