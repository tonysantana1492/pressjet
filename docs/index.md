# PressJet documentation

Generate PDFs from print-ready HTML or a structured document. Run PressJet from the command line, in a browser, or as an HTTP API you host.

<div class="pj-cards" markdown>
<a class="pj-card pj-card--dark" href="quickstart/"><small>Docker · curl</small><b>Make your first PDF</b><span>Run the API and render one invoice.</span></a>
<a class="pj-card" href="sdks/"><small>SDKs · HTTP</small><b>Use it from your app</b><span>Call the HTTP API from your backend, or use an SDK.</span></a>
<a class="pj-card" href="signing/"><small>Signing</small><b>Collect signatures</b><span>Send agreements from your own servers.</span></a>
<a class="pj-card" href="self-hosting/"><small>Docker</small><b>Run it in production</b><span>Self-host, scale and monitor the service.</span></a>
</div>

## Coming from another tool?

Each guide maps your current requests and CSS to PressJet, then shows how to compare the output before you switch.

<div class="pj-tiles" markdown>
<a class="pj-tile" href="migrations/chromium/">Puppeteer / Playwright</a>
<a class="pj-tile" href="migrations/gotenberg/">Gotenberg</a>
<a class="pj-tile" href="migrations/weasyprint/">WeasyPrint</a>
<a class="pj-tile" href="migrations/wkhtmltopdf/">wkhtmltopdf</a>
<a class="pj-tile" href="migrations/dompdf/">Dompdf</a>
<a class="pj-tile" href="migrations/react-pdf/">react-pdf</a>
<a class="pj-tile" href="migrations/forme/">Forme</a>
</div>

## Find a guide

| I want to… | Start here |
| --- | --- |
| Print HTML from an existing application | [HTML and print CSS](html.md) |
| Replace my current PDF renderer | [Choose a migration guide](migrate-to-pressjet.md) |
| Start from a real document | [Browse the template gallery](examples/index.md) |
| Add PDF exports to a backend | [HTTP API](http-api.md) · [SDKs](sdks.md) |
| Run PressJet in my own infrastructure | [Self-host PressJet](self-hosting.md) |
| Fix missing text, fonts, or page breaks | [Troubleshoot a render](guides/troubleshooting.md) |

## Where to run it

Use the [CLI](beta.md#print-your-first-pdf) for scripts and local files. Use an [HTTP server](self-hosting.md#run-it) when multiple applications need the same rendering service. Use the [WebAssembly SDK](guides/browser.md) when your application needs to render in a browser or edge worker. The [deployment comparison](run-modes.md) explains the trade-offs. To try it without installing anything, open the [playground](https://pressjet.dev/#playground).
