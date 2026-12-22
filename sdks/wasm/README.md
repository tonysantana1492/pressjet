# PressJet for browsers and edge workers

Generate PDFs from HTML with print CSS or a JSON document in the browser, Node.js and edge workers, with no server and no headless browser. This ESM package runs the [PressJet](https://pressjet.dev/) Rust renderer inside the application, with adapters for React, Preact, Vue, Svelte and react-pdf components, PDF merging and page assembly, and PDF/A, PDF/UA and Factur-X output. [Documentation](https://pressjet.dev/docs/sdks/wasm/)

It accepts a native document tree or HTML with print CSS. Compile the module once and reuse the renderer. Each renderer reuses its WASI instance and font catalog, with separate in-memory input, output and diagnostics for each call. Failed renders and guests exceeding 32 MiB of linear memory are retired. Create separate renderers for separate trust boundaries. Use a Web Worker for interactive pages. Inputs are limited to 4 MiB. Supply remote images and styles as attachments or inline data.

Install it from npm with `npm install @pressjet/wasm@0.2.5`. Each [GitHub release](https://github.com/tonysantana1492/pressjet/releases) also attaches the `pressjet-wasm-*.tgz` package and its checksum.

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

## Edit existing PDFs locally

Use the full SDK with its matching engine. Both calls take a `Uint8Array`
containing the existing PDF. A successful edit returns new bytes and leaves
the input unchanged.

```js
const original = new Uint8Array(await file.arrayBuffer());
const fields = await renderer.readForm(original);
const edited = await renderer.editPdf(original, {
  values: { person: "José García", consent: true },
  flatten: true,
  marks: [{
    pages: [1], x: 36, y: 120, width: 120, height: 28,
    content: { type: "text", properties: {}, children: ["Reviewed"] }
  }]
});
```

You can combine these form and mark operations. They always run in the following order.

1. `values` updates named AcroForm fields. Use actual keys from `readForm`.
   Omitted fields keep their values. Checkboxes use booleans, text and
   single-choice fields use strings, and multiple selections use arrays.
   Signatures and push buttons are omitted. An unknown or changed read-only
   field makes the edit fail.
2. `flatten: true` draws saved widget appearances into the pages and removes
   the interactive form. Leave it out to keep fields editable.
3. `marks` paints layout nodes on one-based page numbers or `"all"`.
   Use points from the top left of the displayed page, or omit both x and y
   to center. Text, images, SVG, barcodes and tables use the native layout
   format. A mark leaves underlying content readable. Never use it to
   conceal sensitive data or replace a digital signature.

The input PDF limit is 16 MiB. The JSON option limit is 4 MiB or a smaller
configured maxInputBytes. The engine refuses signed or encrypted inputs for
edits. XFA and unsupported field appearances cannot be filled. Variable
text appearances require supported WinAnsi fonts. Review edited files before
distribution. The print-only browser package omits these operations.

### Compact text stamps

For simple single-line labels use the editor directly. Only the editor is
loaded in the combined browser package.

```js
const stamped = await renderer.editPdf(original, {
  drawText: [{ page: 2, x: 36, y: 647, size: 12, text: "Reviewed" }]
});
```

The origin is the text baseline in raw PDF user space (normally measured
from the bottom left, before page rotation). Pages start at 1. The editor
uses standard Helvetica with WinAnsi encoding, without embedding a font.
Readers supply the font, so appearance may vary by viewer. There is no
wrapping. Unsupported characters and PDF/A inputs are rejected. A full
rewrite with drawText uses PDF 1.5 or later. Use `marks` for embedded fonts,
PDF/A, multiline text, styling or position relative to the visible page.
Existing marks keep their typography. For a small page with a single-use
text stamp, the writer can combine the original drawing commands and
clipped stamp into one stream. If font resource names collide, the stamp
stays in a separate form. Reused stamps share one form. The writer also
compresses small embedded font programs losslessly and removes outer
comments from generated character maps. Font outlines, hints and licensing
data are preserved. Neither operation removes text underneath the stamp.

## Editing objects in an existing PDF

The browser build with the editor includes this entry point in the same npm
install. The full SDK exposes the same methods on the renderer instance.

```js
import { inspectPdf, editPdf, extractAttachment } from "@pressjet/wasm-browser/edit";

const pdf = new Uint8Array(await file.arrayBuffer());
const info = await inspectPdf(pdf);
const updated = await editPdf(pdf, {
  replaceText: [{ page: 1, find: "1001", replace: "1002" }],
  metadata: { title: "Invoice 1002", author: null },
  annotations: [
    { type: "link", page: 1, rect: [48, 705, 180, 730], url: "https://example.org/" },
    { type: "note", page: 1, rect: [25, 705, 45, 725], text: "Checked" }
  ],
  attachments: [{ name: "data.txt", data: new TextEncoder().encode("1002") }],
  incremental: true
});
const bytes = await extractAttachment(updated, "data.txt");
```

- Pages start at 1. Text replacement edits supported page text operators
  using the original font and starting position. Supply existing glyphs.
  Matches split across positioned strings require equal character counts.
  Review spacing after length changes. For wrapping or new glyphs,
  supply a replacement box as shown below. Text search excludes nested forms.
- For an image, pass `replaceImages: [{ page: 1, name: info.pages[0].images[0].name, data: pngBytes }]`
  on a page with an image. This updates every use of that image resource
  on the selected page, preserving placement. For nested images also pass the
  forms array returned by inspectPdf. Inline images are excluded.
- Metadata updates the PDF Info fields title, author, subject, keywords and
  creator. Use null to remove a field. Use the separate xmp option for XMP.
- Annotation rectangles use raw PDF coordinates [left, bottom, right, top],
  normally measured from the lower left. Add HTTP(S) links or text notes,
  supply a zero-based annotation index to update, or pass
  `{ type: "remove", page: 1, index: 0 }`. Indices reflect earlier edits.
  Use the form API for widgets.
- Attachments use the EmbeddedFiles name tree. Use null data to remove
  an entry. Treat extracted bytes as untrusted. Associated files are protected.
- The default writes a new PDF. Incremental mode appends changed objects
  and returns the entire PDF. Old revisions remain readable and repeated
  edits can enlarge the file. **Neither mode provides secure redaction.**
  Up to 256 object edits run after form and mark operations. Binary values
  count against the JSON limit after base64 encoding.

### Reflow, outlines and optimization

```js
const revised = await editPdf(original, {
  replaceText: [{
    page: 1, find: "Old heading", replace: "Revisión de la propuesta",
    box: { x: 36, y: 80, width: 220, height: 60 },
    style: { fontSize: 13 }
  }],
  bookmarks: [{ title: "Proposal", page: 1 }],
  annotations: [{ type: "highlight", page: 1, rect: [36, 600, 180, 620] }],
  optimize: true
});
```

A replacement box uses the same top-left coordinates as a mark. The
editor removes one unique match on that page and lays out a new text
block inside the supplied area, with wrapping and the renderer's fonts.
Choose a box large enough for the replacement and any adjacent text.
Surrounding content stays in place. This requires a full rewrite. Supply
the replacement font through the existing fonts option if necessary.
Review the output for missing glyphs and fit. This does not provide OCR,
automatic paragraph detection or redaction.

- Bookmarks replace the whole outline. Each entry has a title, a one-based
  destination page and optional children. An empty array clears the outline.
  Inspection reports null for unresolved destinations. Writing supports
  page-fit destinations, up to 1,024 entries and 16 levels.
- The xmp option replaces the whole catalog XMP packet with UTF-8 XML
  containing RDF, up to 1 MiB. An empty string removes it. PDF Info is
  independent. PDF/A updates are refused. No semantic schema validation
  or synchronization with Info is performed.
- Markup supports highlight, underline, strikeout and square annotations
  in PDF coordinates. The viewer supplies their appearances.
- Setting optimize to true compresses eligible streams, shares identical
  image and font program streams, prunes unreachable objects and writes
  modern object streams. The editor compares the bytes and dictionaries
  before sharing resources. With optimization alone the original wins
  if it is smaller. Incremental updates and PDF/A are excluded.
- Existing PDF edits allow up to 1,000 pages. The 16 MiB source limit,
  output limit and operation budgets still apply. This does not change
  HTML pagination, merge or server limits.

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
