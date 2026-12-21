# PressJet for browsers and edge workers

Generate PDFs from HTML with print CSS or a JSON document in the browser, Node.js and edge workers, with no server and no headless browser. This ESM package runs the [PressJet](https://pressjet.dev/) Rust renderer inside the application, with adapters for React, Preact, Vue, Svelte and react-pdf components, PDF merging and page assembly, and PDF/A, PDF/UA and Factur-X output. [Documentation](https://pressjet.dev/docs/sdks/wasm/)

It accepts a native document tree or HTML with print CSS. Compile the module once and reuse the renderer. Each renderer reuses its WASI instance and font catalog, with separate in-memory input, output and diagnostics for each call. Failed renders and guests exceeding 32 MiB of linear memory are retired. Create separate renderers for separate trust boundaries. Use a Web Worker for interactive pages. Inputs are limited to 4 MiB. Supply remote images and styles as attachments or inline data.

Install it from npm with `npm install @pressjet/wasm@0.2.2`. Each [GitHub release](https://github.com/tonysantana1492/pressjet/releases) also attaches the `pressjet-wasm-*.tgz` package and its checksum.

From the repository root, build the engine, prepare its runtime and create a local tarball:

```sh
cargo build --locked --release --target wasm32-wasip1 -p pressjet-wasm --lib
npm ci --prefix sdks/wasm
(cd sdks/wasm && npm pack)
```

Install the tarball into the consuming app. Copy the package's exported `engine.wasm` to a static URL served as `application/wasm`, or use a bundler that imports a compiled WebAssembly module.

```js
import { createRenderer } from "@pressjet/wasm";

const module = await WebAssembly.compileStreaming(fetch("/assets/pressjet.wasm"));
const renderer = createRenderer(module);
const { pdf, diagnostics } = await renderer.renderHtml("<h1>Invoice 42</h1>");
```

On Workers that accept compiled Wasm imports:

```js
import engine from "@pressjet/wasm/engine.wasm";
import { createRenderer } from "@pressjet/wasm";

const renderer = createRenderer(engine);
export default {
  async fetch() {
    const { pdf } = await renderer.renderHtml("<h1>Hello from the edge</h1>");
    return new Response(pdf, { headers: { "Content-Type": "application/pdf" } });
  },
};
```

## Inspect a render

Pass `inspect: true` to `renderHtml` or `renderDocument` to learn how the render was laid out. The
result then has an `inspection` key beside `pdf` and `diagnostics`: the box tree by page, the
reason for each page break, phase timings, the fonts used and the layout checker's findings. The
format is [spec/inspection.schema.json](../../spec/inspection.schema.json), typed as `Inspection`.

```js
import { inspectionPointer } from "@pressjet/wasm";

const { pdf, diagnostics, inspection } = await renderer.renderHtml(html, {
  inspect: true,
  pages: { from: 2, to: 3 }, // list the boxes of these pages only (optional, from 1)
});
for (const entry of inspection.breaks) {
  console.log(entry.page, entry.reason, inspectionPointer(inspection, entry.id), inspection.nodes[entry.id].line);
}
```

Without `inspect` the result has no `inspection` key and the render costs what it did before.
`pages` limits the listed boxes and breaks; timings, fonts and diagnostics cover the whole render.
`options`, `inspect` and `pages` may each be omitted or `null`; `pages` without `inspect: true` throws a `TypeError`,
and a `pages` that is not `{ from, to }` with whole numbers `1 <= from <= to` throws a `RangeError`.
An engine module built before this option refuses `inspect` instead of ignoring it; rebuild it from the same release as the package.

- Timings are wall clock and vary between runs.
- The `images` phase covers reading and admitting images. Pixel decoding done while the PDF is
  written counts under `paint`.
- `inspection.diagnostics` combines the HTML compiler's diagnostics and the layout checker's
  findings, errors first. The checker keeps all errors and fills any remaining slots up to 50
  with warnings. `omittedDiagnostics` counts omitted layout warnings.
- The layout checker's pass is the `check` phase, between `pagination` and `paint`.
- A break entry's `remaining` is the room at the node's own nesting level.
- Boxes, breaks and `repeated` name nodes by id: `inspection.nodes[id]` has the node's `parent` id
  and its `index` in the parent's `children` (the document has neither) and, for HTML, the `line`
  and `tag` of the element. `inspectionPointer(inspection, id)` follows the parents to the JSON
  Pointer, such as `/children/0/children/3`; `nodes` lists every ancestor of a node it names, so
  the chain always reaches the document. A box's `style` is an index into
  `inspection.styles`. Empty `margin`, `border`, `padding`, `style` and `children` are left out.
- HTML lines are the line where the parser finished reading the start tag, so a tag split over
  several lines maps to its last line.

## Combine existing PDFs

With the WASM module from this package, `inspectMergeInput(pdfBytes)` reports a
document's page count and whether it has an AcroForm. Pass the original
`Uint8Array` inputs to `mergePdfs([first, second])` to combine them in order.
The result is a `Uint8Array` containing a new PDF. Merge and preflight use the
same engine as the native operation and require unsigned, unencrypted inputs.
The browser budget is 16 MiB of source PDF bytes and 200 pages per packet.
Bookmark and interactive form preservation follow the
[merge operation's documented limits](../../docs/pdf-operations.md).

For page-level changes, `assemblePages(pdfs, [{ document: 1, page: 2, turns: 1 }])`
accepts one-based document and page positions. `turns` adds clockwise quarter
turns to the page's existing rotation. Repeat an entry to duplicate a page.
The resulting file preserves page content and inherited resources, media box,
crop box and rotation. Bookmarks, printed page labels and document metadata are
omitted. Use unannotated pages from documents without interactive forms,
accessibility tags, layers, attachments or declared output intents.

## Framework entry points

Install the corresponding framework in the consuming application. The adapters use its server renderer to convert components to static HTML, then pass that HTML to the in-process PressJet compiler. For scoped or external CSS, pass the compiled print stylesheet using `{ stylesheets: [css] }`. JavaScript event handlers and browser lifecycle hooks do not run during printing.

| Import renderPdf from | Arguments following renderer | Framework dependencies |
| --- | --- | --- |
| @pressjet/wasm/react | React element, options? | react and react-dom |
| @pressjet/wasm/preact | Preact VNode, options? | preact and preact-render-to-string |
| @pressjet/wasm/vue | Vue SSR app or VNode, options? | vue |
| @pressjet/wasm/svelte | Server-compiled Svelte component, props, options? | svelte 5 |

```jsx
import { renderPdf } from "@pressjet/wasm/react";

const { pdf, diagnostics } = await renderPdf(renderer, <Invoice number="42" />, {
  stylesheets: ["@page { size: A4 }"],
});
```

The package contains the FSL-licensed engine and includes its third-party notices. SDK wrapper code is Apache-2.0.

[Runnable examples](examples/README.md) · [Release spec](../../docs/product-delivery/02-browser-sdk.md)

### Render existing react-pdf components

Install `@react-pdf/renderer` 4.9.2 or newer in the 4.x series and import `renderPdf` from
`@pressjet/wasm/react-pdf`. Pass it the existing `<Document>` element and the initialized
PressJet renderer. React reconciles your components, and PressJet lays out and writes the PDF.

```js
import { renderPdf } from "@pressjet/wasm/react-pdf";

const { pdf, diagnostics } = await renderPdf(renderer, <ExistingInvoice data={invoice} />);
```

The adapter supports `Document`, `Page`, `View`, `Text`, `Link` and PNG or JPEG data-URL
`Image` elements. Use A4, A5, Letter, Legal or custom dimensions in points and styles
supported by the native document format. Dynamic `render` callbacks and other primitives require react-pdf's
own renderer. Check typography and page breaks with your fixtures before migrating.

## Publish a tagged package

The release workflow builds, tests and attaches the SDK tarball to GitHub Releases, then queues npm
publication on `main`. The [trusted publisher](https://docs.npmjs.com/trusted-publishers/) for
`@pressjet/wasm` uses repository `tonysantana1492/pressjet`, workflow `release.yml` and environment
`npm` with direct publishing enabled. The job checks the release checksum, publishes on the `latest` dist-tag
and renders a PDF after installing the published package.

To retry for an existing GitHub release, run the Release workflow on `main` with the release tag and
`publish_wasm` enabled. A rerun checks the registry checksum and OIDC connection if the version
is already available.

### Optional visual redaction reactor

Build the crate with `--no-default-features --features visual-redaction` to create the
redaction-only module. Pass it to `createRenderer` and call `visualRedaction(source)` for the
unmasked reference. Then call `visualRedaction(source, rectangles)` for the masked copy.
The input PDF is kept by the caller and each rectangle uses the displayed page number and
fractions of the displayed crop. A masked copy is image-only. See
[the visual redaction guide](https://pressjet.dev/docs/guides/redaction/) for the review flow.
