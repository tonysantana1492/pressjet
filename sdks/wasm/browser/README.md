# PressJet for React and HTML

Install the local tarball with `npm install ./pressjet-wasm-browser-0.2.4.tgz`.
The package contains the print engine, 19 fonts, automatic hyphenation dictionaries
and their licenses. It needs no CDN, installation scripts or PDF service.

## React with Vite

```jsx
import { renderPdf } from "@pressjet/wasm-browser/react";

export function PrintButton() {
  async function download() {
    const { pdf } = await renderPdf(<section><h1>Invoice 42</h1><p>Paid</p></section>);
    const url = URL.createObjectURL(new Blob([pdf], { type: "application/pdf" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = "invoice.pdf";
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 60000);
  }
  return <button onClick={download}>Download PDF</button>;
}
```

React and react-dom are peer dependencies for the React entry. The adapter
renders static markup. Supply print CSS with the second argument, for example
`{ stylesheets: ["@page { size: A4 }"] }`.

## HTML and Node.js

```js
import { renderHtml } from "@pressjet/wasm-browser";
const { pdf, diagnostics } = await renderHtml("<p>Hello</p>");
```

The module also exports `renderDocument(layout)` and `getRenderer()`.
Node reads the files locally. Use Node 22+ or a modern browser in a secure
context (HTTPS or localhost) with Web Crypto and WebAssembly enabled.

## Deployment

Use a bundler that emits assets referenced by literal `new URL(path, import.meta.url)`
expressions. Tested with Vite 8 in development and production. Deploy its whole
output, including the emitted assets. Serve WASM as `application/wasm` and enable
Brotli or gzip for the engine on the static host. Serve the .pjz assets as
binary files (application/octet-stream). Each is a separate gzip stream
decoded by the SDK using DecompressionStream in the browser or zlib in Node.
Do not mark this internal compression as HTTP Content-Encoding. Avoid inlining binaries or precaching every
file if you want demand loading. The npm installation includes all assets.
The browser loads the engine on first use, then only the fonts needed by the
document. Automatic hyphenation loads a separate WASM dictionary module.
Subsequent calls share the renderer within the same page. Use a Web Worker
for large documents. The full SDK offers additional inspection and merge APIs.

## Optional editor

In the combined package, import `inspectPdf`, `editPdf`, `readForm` and
`extractAttachment` from `@pressjet/wasm-browser/edit`. The first call loads
the editor. For simple Helvetica stamps, use
`drawText: [{ page: 1, x: 36, y: 100, size: 12, text: "Reviewed" }]`.
Coordinates refer to the baseline in PDF user space. For rich `marks`,
the editor and the printer compile in parallel on first use. The printer
fetches the fonts needed by the layout.
Incremental revisions retain previous content. Never use edits for redaction.

```js
import { editPdf } from "@pressjet/wasm-browser/edit";
const bytes = await editPdf(original, { metadata: { title: "Reviewed" } });
```

During batch editing the browser can reuse the last small rendered mark
sheet with identical layout and built-in fonts. This uses a weak reference
and can be reclaimed at any time. The cache excludes source documents,
custom fonts, layouts over 8,192 UTF-16 code units and sheets over 64 KiB.

To overlap compilation with file selection, call `await prepareEditor()`
from the edit entry point. Pass `{marks:true}` to also compile the printer.
This moves work earlier and downloads the requested modules. Importing
the entry alone still fetches no binaries. After a batch, `releaseEditor()`
drops the cached editor reference. Existing calls can finish. Collection
timing belongs to the browser and the shared printer stays available.

The compressed installation profile serves engine.wasm.pjz as a binary
file without HTTP Content-Encoding. Hosting applications do not need to
unpack it. Use the normal WASM MIME type only for uncompressed .wasm files.

## Unified API in the combined print and edit package

Install the combined archive once. HTML and editing work without React.
React applications use their own React and React DOM peers. React rendering
uses static markup. It does not run effects or browser scripts.

```js
import { PressJet } from "@pressjet/wasm-browser";

const printed = await PressJet.html("<h1>Invoice</h1>");
const document = await PressJet.open(existingPdfBytes);
document.fillForm({ name: "Ada", approved: true }).optimize();
const updated = await document.save();
```

```jsx
const bytes = await PressJet.react(<Invoice />);
```

The html, document and react helpers return Uint8Array. For diagnostics
use renderHtml, renderDocument or renderPdf. Importing the package loads
neither binary. A module worker can import the same entry point. Use
`worker: { format: "es" }` for Vite workers with dynamic imports.

Open snapshots the input, including Node Buffers, at the cost of one
source-sized copy. Validation is deferred until inspect, readForm or save.
Inspect and readForm always query that original. FillForm merges fields
and the last call selects flattening. Optimize queues a full optimization.
Save applies the plan in one editor call. Additional save options override
matching keys for that call only. Repeated saves start from the original.
Open the output to continue from a saved revision. For large inputs the
direct editPdf API avoids the snapshot. The print-only variant retains
its existing render functions.

For one-shot edits, `await PressJet.edit(bytes, { values, optimize: true })`
uses the editor directly without allocating a snapshot. Keep the input
bytes and options unchanged until the promise settles. Use `open` for an
independent snapshot that can be inspected or saved more than once.

### Smaller first export on Brotli-enabled Vite sites

The gzip-packed SDK includes an optional build plugin. Use it only when your
production server or CDN compresses Wasm over HTTP. No additional npm package
or installation script is required. In vite.config.js add the plugin to your
existing plugins list.

```js
import { defineConfig } from "vite";
import { pressjetHttp } from "@pressjet/wasm-browser/vite";

export default defineConfig({ plugins: [pressjetHttp()] });
```

During a production build the plugin unpacks the printer into Vite's cache
and lets Vite emit one fingerprinted .wasm asset. Configure the host to
serve it as application/wasm with Content-Encoding br when the client accepts
Brotli, and Vary Accept-Encoding. Check the actual response in DevTools.
The plugin does not configure your server. Without HTTP compression the raw
printer costs about 10.46 MB for the unsplit build or 4.93 MB for the modular build. Keep the portable default on such hosts.
Development, Node, editor-only calls and .pjz fonts retain their original
loading behavior. For a separate Vite worker build add the plugin to
worker.plugins as well, using a factory that returns fresh plugin instances.

### Releasing memory between batches

The printer retains its working memory for quick repeated exports. After a
large batch, you can drop the current WebAssembly instance while keeping
the compiled modules, fonts and dictionaries available for the next call.

```js
import { getRenderer } from "@pressjet/wasm-browser";

const printer = await getRenderer();
const result = await printer.renderHtml("<h1>Report</h1>");
const capacity = await printer.releaseMemory();
```

The operation waits for earlier print jobs and returns the previous linear
memory capacity in bytes, or zero for an idle printer without an instance.
The browser controls when it reclaims memory. Capacity does not measure
RSS savings. The next export creates an instance and can incur a small
startup cost. Call this once between batches, not after every PDF. Returned
PDFs remain valid. Calling getRenderer() itself loads the printer.

The experimental modular build can request extension.wasm.pjz on first
use of less common functions, including image handling. The SDK verifies
the extension, retries that job and caches the compiled extension. Deploy
all emitted assets even if your initial templates use only the core.
