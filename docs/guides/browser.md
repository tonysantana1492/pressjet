# Render in the browser or on the edge

`@pressjet/wasm` renders PDFs from HTML or a JSON document in the browser, Node.js and edge workers with WebAssembly, with no server and no headless browser. It renders React, Preact, Vue, Svelte and react-pdf components, merges and reorders PDFs, and produces PDF/A, PDF/UA and Factur-X.

Use `@pressjet/wasm` when the caller already has the document HTML or native tree and needs to produce PDF bytes in-process. [Install the WebAssembly package](../beta.md#render-in-the-browser-or-on-an-edge-worker).

## One install for React and Vite

The [local browser package](../../sdks/wasm/browser/README.md) includes the
engine, fonts and dictionaries in one npm tarball. Vite emits the assets
when building the app. The browser fetches the engine on first export and
loads fonts and automatic hyphenation data as needed. No separate ZIP or
PDF service is required. Enable Brotli or gzip for the engine on your static
host. Serve the individually compressed font and dictionary files (.pjz)
as binary assets. See the [optimized build and install tests](../../sdks/wasm/COMPACT.md#optimized-browser-package).

## Smaller client-side print build

The [local compact build](../../sdks/wasm/COMPACT.md) generates a separate
npm archive for HTML, React and native document printing. Host its fonts and
hyphenation dictionaries alongside the application. The 3 MB archive budget
covers the compressed engine, adapters and host. Each first export also
downloads the fonts it uses. Use the full SDK below for a single-file
engine, inspections and PDF assembly.

## Load the module and render HTML

Serve the package's exported `engine.wasm` at `/assets/pressjet.wasm` with the media type `application/wasm`. Compile it once and reuse the renderer for repeated exports.

```js
import { createRenderer } from "@pressjet/wasm";

const module = await WebAssembly.compileStreaming(fetch("/assets/pressjet.wasm"));
const renderer = createRenderer(module);
const { pdf, diagnostics } = await renderer.renderHtml("<h1>Invoice 42</h1>");
console.log(diagnostics);

const url = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
const link = document.createElement("a");
link.href = url;
link.download = "invoice.pdf";
link.textContent = "Download invoice";
document.body.append(link);
window.addEventListener("pagehide", () => URL.revokeObjectURL(url), { once: true });
```

Use a Web Worker for interactive exports so rendering does not block the page. For edge deployments, use your bundler's WASM module import and return the PDF with `Content-Type: application/pdf`. [Worker and framework examples](../../sdks/wasm/README.md)

## Render framework components

React, Preact, Vue, and Svelte adapters turn existing components into static HTML and render that HTML with the engine. Pass compiled print styles separately if your component uses scoped or external CSS.

```jsx
import { renderPdf } from "@pressjet/wasm/react";

const { pdf, diagnostics } = await renderPdf(renderer, <Invoice number="42" />, {
  stylesheets: ["@page { size: A4 }"],
});
```

`@pressjet/wasm/react-pdf` separately maps a supported subset of
`@react-pdf/renderer` components. This is component compatibility for migration, with a
different line breaker and documented differences in nodes and styles.
[Adapter and limitations](../../sdks/wasm/README.md#render-existing-react-pdf-components)

The PDF renderer builds for `wasm32-wasip1` and uses a JavaScript WASI host, including
in-memory input and output. Use a bundler or host that exposes the compiled module. Reuse it
between documents. Signing and PDF mutation belong to the server or native surfaces.
The standalone PAdES core has separate WebAssembly target checks.
[Engine wrapper](../../crates/pressjet-wasm/src/render.rs) · [Edge example](../../sdks/wasm/examples/edge.mjs)

Use the [HTML and print CSS reference](../html.md) when choosing layout rules. Check client-side [resource limits and isolation](../../sdks/wasm/README.md) before shipping templates that use large images.
