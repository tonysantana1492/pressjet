# Render in the browser or on the edge

`@pressjet/wasm` renders PDFs from HTML or a JSON document in the browser, Node.js and edge workers with WebAssembly, with no server and no headless browser. It renders React, Preact, Vue, Svelte and react-pdf components, merges and reorders PDFs, and produces PDF/A, PDF/UA and Factur-X.

Use `@pressjet/wasm` when the caller already has the document HTML or native tree and needs to produce PDF bytes in-process. [Install the WebAssembly package](../beta.md#render-in-the-browser-or-on-an-edge-worker).

## One install for React and Vite

Install the modular SDK directly from GitHub Releases. This command
installs `@pressjet/wasm-browser` with its editor, 19 fonts and hyphenation
dictionaries. You can use it independently of the full SDK.

```sh
npm install https://github.com/tonysantana1492/pressjet/releases/download/v0.2.4/pressjet-wasm-browser-0.2.4.tgz
```

Print an invoice from HTML and download it in the browser.

```js
import { PressJet } from "@pressjet/wasm-browser";

const pdf = await PressJet.html("<h1>Invoice 42</h1><p>Paid</p>");
const link = document.createElement("a");
link.href = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
link.download = "invoice.pdf";
link.click();
setTimeout(() => URL.revokeObjectURL(link.href), 60000);
```

In a React app with React and React DOM installed, pass a JSX element to
`await PressJet.react(<Invoice />)`. Both methods return a `Uint8Array`.
Use `renderHtml` from the same package for PDF bytes and diagnostics.

### Fill an existing PDF

Use the form's actual field names. In this example, `file` comes from a
file input and the PDF has a text field named `person`.

```js
import { PressJet } from "@pressjet/wasm-browser";

async function fill(file, name) {
  const input = new Uint8Array(await file.arrayBuffer());
  const document = await PressJet.open(input);
  const fields = await document.readForm();
  if (!Object.hasOwn(fields, "person")) throw new Error("Missing person field");
  return document.fillForm({ person: name }).optimize().save();
}
```

The editor returns new bytes. Keep the original if you need to preserve
an existing digital signature. See the [editing API](../../sdks/wasm/README.md)
for stamps, attachments, page operations and other supported edits.

### Deploy the browser assets

Vite emits the files when it builds your app. Deploy the entire output
directory and serve `.pjz` files as binary data without a preset
`Content-Encoding` header. The SDK decompresses these assets. The first
export loads the printer and the fonts it uses. Some layouts also load
the extension. Editing loads its own module on first use. Cache the
complete build for offline use and run large batches in a Web Worker.

The [browser package guide](../../sdks/wasm/browser/README.md) covers the
optional Vite plugin for hosts that compress WebAssembly over HTTP.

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
