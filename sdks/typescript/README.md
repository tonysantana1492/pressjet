# pressjet

**0.2.5** · [Documentation](https://pressjet.dev/docs/sdks/typescript/) · [What PressJet does](https://pressjet.dev/docs/features/)

The official TypeScript and JavaScript SDK for [PressJet](https://pressjet.dev/), self-hosted PDF
infrastructure. Build documents with plain functions, JSX or HTML and render them locally in Node.js
or on a PressJet server. Render stored templates one at a time or in batches; preview, merge,
overlay, rasterize, encrypt and sign PDFs (PAdES); and run e-signature agreements stored in your
own database. The package also installs the `pressjet` CLI and its MCP server.

- The HTTP client uses the runtime’s built-in fetch.
- Runs on Node 22+, Deno, Bun, browsers and edge runtimes: it only needs `fetch`.
- ESM and CommonJS, with types.

## Install

```sh
npm install pressjet@0.2.5
```

## Agent Skill

If the installed package contains `dist/skills/pressjet-pdf`, link its guide and invoice
example into your project with `npx skills sync --include 'pressjet#pressjet-pdf'`.
If your package lacks the skill files, use `npx skills add tonysantana1492/pressjet --skill pressjet-pdf`.
The CLI runs from the project root as `./node_modules/.bin/pressjet`.
[Agent setup](https://pressjet.dev/docs/agents/)

## Export a PDF locally in Node.js

Use `pressjet/local` in the Node.js process of your application. Pass a document from the builders or
a PressJet JSX element. Each call runs the native renderer once and returns the PDF bytes in memory.

```ts
import { writeFile } from "node:fs/promises";
import { document, page, text } from "pressjet";
import { renderLocal } from "pressjet/local";

const invoice = document({ title: "Invoice 42" }, page({}, text({}, "Invoice 42")));
await writeFile("invoice-42.pdf", await renderLocal(invoice));
```

To install the native Linux package from GitHub Releases manually, use the archive for your architecture.

```sh
arch=$(node -p 'process.arch')
release=https://github.com/tonysantana1492/pressjet/releases/download/v0.2.5
npm install "$release/pressjet-linux-$arch-0.2.5.tgz"
```

`pressjet-linux-<arch>` holds the glibc build (glibc 2.28 or later) and
`pressjet-linux-<arch>-musl` the static build. `pressjet` lists both as optional dependencies, the
package manager installs the one for your C library, and the SDK uses the static build on musl and
on glibc older than 2.28. npm does not compare glibc versions, so on an older glibc (Amazon Linux 2,
CentOS 7, Ubuntu 18.04) set `PRESSJET_BINARY` to the binary of the `…-unknown-linux-musl` release
archive, or add the static package at the SDK's version with
`npm install --force pressjet-linux-<arch>-musl@<version>`. npm refuses that package on glibc, so
later installs that add or update it need `--force` again.

`pressjet-darwin-arm64` and `pressjet-darwin-x64` carry the
macOS build (macOS 12 or later), and `pressjet` lists them as optional dependencies too.

Keep optional dependencies enabled when installing. When bundling a Node app, keep the SDK and its native
package external and ship both with the app. The main SDK import also works in browsers.

To supply your own matching executable, pass `{ binaryPath }` or set `PRESSJET_BINARY`. The SDK
tries the explicit path, then the environment setting, then the installed platform package, then
`pressjet` on `PATH`. In a source checkout, `scripts/build-binary.sh` builds a Linux binary at
`target/static/release/pressjet` from the repository root.

Use embedded image bytes, base64 or data URLs. Each render has a 60-second timeout, configurable
with `timeoutMs`, and accepts an `AbortSignal` as `signal`. Renderer errors reject the promise
with the CLI diagnostic. For HTML/CSS input, use the HTTP client’s `html` method.

## Author a PDF with application data

Give the model the field names and their types. Keep the actual records in your application.
A version 1 template describes the layout once, and `expandTemplate` returns a native document
that you can pass to `renderLocal`, `generate`, `preview` or `check`.

```ts
import { renderLocal } from "pressjet/local";
import { expandTemplate } from "pressjet/template";

const template = {
  v: 1,
  root: [
    "document",
    ["page", ["each", "items", ["text", ["field", "description"], " — ", ["field", "price"]]]],
  ],
};
const items = [{ description: "Design", price: "$120.00" }];
const pdf = await renderLocal(expandTemplate(template, { items }));
```

A node is an array containing its native name, an optional literal properties object and its children.
For a runtime image, use `["image", {"src": ["field", "logo"]}]` and provide the current record’s
`logo` as an embedded PNG or JPEG base64 string or image data URL. The application supplies the image bytes.
A barcode's value may also come from the record: `["barcode", {"format": "qr", "value": ["field", "code"]}]`.
Inside text, strings are literal. `["field", "name"]` inserts the current record’s own string or
finite number. Supply formatted dates, currencies and identifiers as strings. `["each", "items", child]`
emits the child once for each record, in order. Nested loops read the current row.
A missing field, invalid directive or expansion over budget throws a `TypeError` with its template
location. Pass parsed JSON objects as template and data. Native style and image decoding checks
still run when the document reaches the renderer.

## Quick start with the HTTP client

Run a PressJet server and configure the client with its URL and API key.

```ts
import { writeFile } from "node:fs/promises";
import { Pressjet, document, page, pageNumber, text, view } from "pressjet";

const pressjet = new Pressjet({
  baseUrl: "http://localhost:8080", // or PRESSJET_URL
  apiKey: process.env.PRESSJET_API_KEY, // a pj_sk_ secret key, on servers only
});

const invoice = document(
  { title: "Invoice INV-001" },
  page(
    { size: "A4", style: { padding: 40, fontFamily: "Helvetica", fontSize: 10 } },
    view(
      { style: { flexDirection: "row", justifyContent: "space-between" } },
      text({ style: { fontSize: 20, fontWeight: "bold" } }, "Invoice"),
      text({}, "Total: ", 1200),
    ),
    text({}, "Billed to ", text({ style: { fontWeight: "bold" } }, "Acme Corp.")),
    pageNumber("Page {pageNumber} of {totalPages}", {
      style: { position: "absolute", bottom: 20, right: 40, fontSize: 8 },
    }),
  ),
);

await writeFile("invoice.pdf", await pressjet.generate(invoice));
```

Builders return plain `{ type, properties, children }` values that match the
[document schema](https://github.com/tonysantana1492/pressjet/blob/main/spec/document.schema.json).
Children that are `null`, `undefined` or booleans are dropped and nested arrays are flattened, so
`cond && text({}, "…")` and `items.map(…)` work as children. Numbers inside text become strings.
`image({ src })` accepts bytes (`Uint8Array` or `ArrayBuffer`), base64 or a `data:` URL.

`barcode({ format, value })` draws a QR code, PDF417, Data Matrix or Code 128 symbol as vectors,
wherever an image may sit in a page or a view. `{pageNumber}` and `{totalPages}` in `value` are
filled in on each page. `errorCorrection` takes `L`, `M`, `Q` or `H` for QR and 0 to 8 for PDF417,
and `columns` (1 to 30) sets the PDF417 data columns. Without a width or height a barcode takes one
point per module; the style's `color` sets the dark modules.

```ts
barcode({
  format: "qr",
  value: "https://example.com/lease/OH-1",
  errorCorrection: "Q",
  style: { width: 90 },
});
barcode({ format: "code128", value: "OH-1", style: { width: 180, height: 40 } });
```

The `Style` type lists every style property and its allowed values, so your editor completes and
checks them. `fontFamily` takes a family or a CSS-style list such as `"Brand, Archivo, sans-serif"`,
where the first available wins. A page `size` is `LETTER`, `A4`, `LEGAL` or `A5`, optionally
followed by `landscape` or `portrait`, or a width and a height such as `"210mm 297mm"`.

Besides `style`, `fixed`, `wrap` and `break`, views, text, images and barcodes take:

| Property          | On          | Meaning                                                                                            |
| ----------------- | ----------- | -------------------------------------------------------------------------------------------------- |
| `hideOnFirstPage` | all         | With `fixed: true`, leave the node off the first page it would repeat on (a header from page 2).   |
| `keepTogether`    | views, text | Keep the node on one page when it fits; taller nodes still break.                                  |
| `keepWithNext`    | all         | No page break between this node and the next one.                                                  |
| `role`            | all         | The node's place in a tagged (PDF/UA) document, such as `heading`; `artifact` leaves it out.       |
| `level`           | views, text | A heading's level, 1 to 6.                                                                         |
| `alt`             | all         | Alternative text of an image, figure or barcode.                                                   |
| `id`              | all         | A unique name. The PDF carries it as a named destination, and `check` reports where it was placed. |

`table({ columns, rows })` builds a table: `columns` are header strings or `{ header, width, align,
style }`, and each row holds one cell per column (a string, a number, `null` or a node). The header
row repeats on every page and rows never split; `headerStyle`, `rowStyle`, `repeatHeader`,
`keepWithNext`, `break` and `id` are optional. Tables are not part of the JSON template grammar.

`chart({ kind, ... })` (or `<Chart kind="bar" ... />`) draws a bar, line, area, pie, donut or
scatter chart: `categories` and `series` (`{ name, values, color }`, or `points` for scatter),
`stacked`, `horizontal`, `legend`, `valueLabels`, `grid`, `dataTable`, `axis` and `alt`, sized by
`style.width` and `style.height`. In a JSON template, `chart` is a node whose `categories` and
each series' `values` may be `["field", name]`. See `docs/guides/charts.md`.

`document()` also takes `lang` (such as `"en"`, needed for PDF/UA-1), `created` (a `Date`, sent as
RFC 3339 in UTC, or an ISO 8601 string; needed for PDF/A-2b), `conformance` (`"pdf-a-2b"`,
`"pdf-a-3b"`, `"pdf-a-4"`, `"pdf-a-4f"`, `"pdf-ua-1"`, `"pdf-ua-2"` or an array of them) and `verification`, a code on every page that
[`verify`](#verification-codes) reads back.

```ts
const lease = document(
  { title: "Pet Addendum", lang: "en", created: new Date(), conformance: ["pdf-a-2b", "pdf-ua-1"] },
  page(
    { size: "LETTER", style: { display: "block", orphans: 3, widows: 3 } },
    text({ role: "heading", level: 1, keepWithNext: true }, "Pet Addendum"),
    view({ id: "signatures", keepTogether: true }, text({}, "Tenant signature")),
  ),
);
```

### Fonts

`generate`, `preview` and `check` take `fonts` in their last argument: TrueType or OpenType files the
document may name in `fontFamily`, besides the built-in and installed ones (up to 32).

```ts
const brand = await readFile("Brand-Bold.ttf");
const pdf = await pressjet.generate(lease, {
  fonts: [{ family: "Brand", weight: 700, src: brand }], // src: bytes, base64 or a data: URL
});
```

`family` defaults to the family the file names; `weight` (1 to 1000) and `style` (`normal`, `italic`
or `oblique`) say which face the file is.

## Operations

| Method                                              | Returns                                                                                                                                   |
| --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `generate(document, { fonts }?)`                    | PDF bytes (`Uint8Array`)                                                                                                                  |
| `html(html, settings?)`                             | PDF bytes of populated HTML and its print CSS                                                                                             |
| `preview(document, rasterOptions?, { fonts }?)`     | `{ pdf, totalPages, pages: [{ pageNumber, width, height, png }] }`                                                                        |
| `check(document, { fonts }?)`                       | The layout report: `{ ok, pageCount, pages, diagnostics: [{ code, severity, pointer, page?, message, fix, … }], dropped, anchors? }`      |
| `checkHtml(html, settings?)`                        | The layout report of HTML printed as by `html`                                                                                            |
| `verify(code, { publicKey, layout }?)`              | What a scanned verification code says: `{ valid, reason?, id?, digest?, page?, totalPages?, signature?, documentMatches? }`               |
| `draw(flow, appendPdfs?)`                           | PDF bytes of a [flow](https://github.com/tonysantana1492/pressjet/blob/main/spec/flow.schema.json), followed by the pages of `appendPdfs` |
| `merge(pdfs)`                                       | One PDF with the pages of every input, in order                                                                                           |
| `overlay(pdf, marks, { fonts }?)`                   | The PDF with each mark painted over its pages, upright as a reader shows them                                                             |
| `editText(pdf, edits, { onMissingGlyph?, fonts }?)` | The PDF with text it shows changed, in the font and color it had. See [Edit text](https://pressjet.dev/docs/edit-text/)                   |
| `readText(pdf, { pages }?)`                         | Each page's text blocks, with their place and font                                                                                        |
| `rasterize(bytes, rasterOptions?)`                  | `{ totalPages, pages }` as in `preview`                                                                                                   |
| `sign(pdf, { name, reason, signingTime? })`         | The signed PDF (PAdES B-B by default; B-T, B-LT and B-LTA with `level`). `signingTime` is an optional `Date` or RFC 3339 string           |
| `info()`                                            | The server's operations, fonts, page sizes, limits and `verificationKey`                                                                  |
| `health()`                                          | `{ status, version }`                                                                                                                     |

`signingTime` may be left out: the server records its own clock and refuses a time more than 300 s from it.

Binary inputs accept `Uint8Array`, `ArrayBuffer`, or a string that is already base64 or a `data:`
URL. Every method takes a last, optional argument `{ timeoutMs, headers, signal }` for that call;
for `generate`, `preview` and `check` it also takes `fonts`, and for `verify`, `publicKey` and `layout`.

## JSX

JSX works without React. Point TypeScript (or your bundler) at the PressJet runtime:

```jsonc
// tsconfig.json
{
  "compilerOptions": {
    "jsx": "react-jsx",
    "jsxImportSource": "pressjet",
  },
}
```

```tsx
import { Document, Page, PageNumber, Pressjet, Text, View, type PressjetElement } from "pressjet";

function Row({ label, amount }: { label: string; amount: number }): PressjetElement {
  return (
    <View style={{ flexDirection: "row" }}>
      <Text style={{ flex: 1 }}>{label}</Text>
      <Text style={{ width: 80, textAlign: "right" }}>${amount.toFixed(2)}</Text>
    </View>
  );
}

const name = "Ada";
const pdf = await new Pressjet().generate(
  <Document title="Invoice">
    <Page size="A4" style={{ padding: 40 }}>
      <Text style={{ fontSize: 12 }}>Hi {name}</Text>
      {[{ label: "Design", amount: 1200 }].map((item) => (
        <Row key={item.label} {...item} />
      ))}
      <PageNumber style={{ position: "absolute", bottom: 20, right: 40 }} />
    </Page>
  </Document>,
);
```

The components are `Document`, `Page`, `View`, `Text`, `Image`, `Barcode`, `Svg` and `PageNumber`. Your own function
components, fragments (`<>…</>`), arrays and conditional children work as in React. Props are
type-checked; a JSX element is the same plain node the builders make. A component throws a
`TypeError` when a child cannot sit where it is placed, such as text directly inside a `<Page>`.

`<Svg src={markup} />` (or `svg({ src })`) keeps inline SVG artwork as vectors. The engine draws a
closed profile: shapes, paths and groups, `use` and `symbol`, clip paths, linear and radial
gradients with `spreadMethod="pad"`, style sheets of simple selectors, and `text` and `tspan` set
as selectable text. It refuses what lies outside it (raster images, masks, patterns, filters,
markers, scripts, reflected or repeated gradients, text on a path, a `use` that contains itself)
and SVGs past its element, style and text budgets; nothing outside the SVG is read. The
[document format](https://github.com/tonysantana1492/pressjet/blob/main/docs/document-format.md) lists the profile. Styles take
`backgroundImage` (a CSS linear or radial gradient) and `boxShadow` (up to 4 outer shadows in
points); a blurred shadow past the document's mask budget is left out and reported as
`shadow_budget`.

## In the browser

The client runs in browsers, but **never ship a secret `pj_sk_` key to a browser**. Anything sent
to a browser can be read by its user, and a secret key lets anyone render on your server as you.

Use a publishable `pj_pk_` key instead. The server accepts a publishable key only from the origins
the key lists, so other websites cannot use it from their visitors' browsers. It is still not a
secret: a script outside a browser can send any `Origin` header, so treat whatever a publishable key
allows as public.

```ts
import { Pressjet } from "pressjet";

const pressjet = new Pressjet({
  baseUrl: "https://pdf.example.com",
  apiKey: "pj_pk_…", // publishable, limited to https://app.example.com
});
const { pages } = await pressjet.preview(documentNode, { scale: 1 });
const urls = pages.map((page) => URL.createObjectURL(new Blob([page.png], { type: "image/png" })));
```

A request from an origin the key does not list is refused with `origin_not_allowed`.
Browsers do not let scripts set `User-Agent`, so the SDK only sends it outside browsers.

## Checking a layout

`check` reports what is wrong with a document without rendering it: characters no font can draw,
content past the page edge, overlapping lines, words broken by a narrow column and more, each with
a JSON Pointer and a fix ([the codes](https://github.com/tonysantana1492/pressjet/blob/main/docs/layout-report.md)).
A document that cannot be rendered is a report with `ok: false`, not an error, so it can be any
JSON value, such as one a model wrote.

```ts
import { DiagnosticCode } from "pressjet";

const report = await pressjet.check(documentNode);
for (const problem of report.diagnostics) {
  console.log(`${problem.severity} ${problem.code} at ${problem.pointer}: ${problem.fix}`);
}
const boxes = report.diagnostics.filter((problem) => problem.code === DiagnosticCode.MissingGlyph);
```

When nodes have an `id`, `report.anchors` lists where each was placed:
`{ id, page, x, y, width, height }`, with the page from 1 and the box in points from the page's top
left corner.

`checkHtml(html, settings)` takes the same settings as `html` except `engine` and answers the same
report. The HTML compiler's findings come first: `ignored_css` for CSS the print profile cannot
honour, `ignored_html` for HTML that is not rendered such as scripts, `missing_resource` for an
image, style sheet or font file that is not attached, `font_substituted` when a family or the
weight or style asked for is not available, and `invalid_request` for an unknown or malformed
field.

```ts
const report = await pressjet.checkHtml(leaseHtml, { stylesheets: [printCss], images: { logo } });
```

Barcodes add two warnings: `barcode_too_small` when the modules are drawn too small to scan (its
`module` is their width in millimetres) and `barcode_covered` when content is drawn over one.

## Verification codes

The document property `verification` prints a code in the margin of every page: the document `id`,
a digest of the source, the page number and total and, when the server holds a verification key, an
Ed25519 signature. With a `url`, a phone camera opens that address with the code's fields as query
parameters; without it the code is the text `PJV1:id:digest:page/total:signature`.

```ts
const lease = document(
  { title: "Lease OH-2026-0417", verification: { id: "OH-2026-0417", url: "https://example.com/verify" } },
  page({ style: { padding: 72 } }, text({}, "…")),
);
```

| Setting    | Meaning                                                                                                             |
| ---------- | ------------------------------------------------------------------------------------------------------------------- |
| `id`       | The document's reference, 1 to 64 letters, digits, `_`, `.`, `:`, `/` or `-`. Required.                             |
| `url`      | An `https://` address of at most 200 characters the code opens.                                                     |
| `format`   | `qr` (the default), `pdf417` or `datamatrix`.                                                                       |
| `position` | `bottom-right` (the default), `bottom-left`, `bottom-center`, `top-right`, `top-left`, `left-edge` or `right-edge`. |
| `size`     | The code's short side in points, 18 to 144 (default 72), reduced to fit the margin.                                 |
| `inset`    | Distance from the page edge in points, 0 to 144; centred in the margin by default.                                  |
| `caption`  | Print the id and page number beside the code (default `true`).                                                      |

`html` and `checkHtml` take the same object as `verification` in their settings.

`verify(code)` reads the text a scanner decoded from such a code (`POST /v1/verify`). The signature
is checked with `publicKey`, or else the server's own key, which `info()` lists as
`verificationKey` (`null` when the server signs none). With `layout`, the source document, the code's
digest is compared with it. Codes are public, so a publishable key may call `verify`.

```ts
const result = await pressjet.verify(scannedText, { layout: lease });
if (result.valid && result.signature === "valid" && result.documentMatches) {
  console.log(`Page ${result.page} of ${result.totalPages} of ${result.id}`);
}
```

`valid` is false when the text is not a PressJet code (`reason` says why), names an impossible page,
or the signature or the document contradicts it. A `signature` of `absent` or `unchecked` (signed,
but no key to check it with) proves only what `documentMatches` says.

## Templates, saved documents and batches

Render a template stored on your server by its ID, keep the PDF on the server, or render many
records in the background. [Templates](https://pressjet.dev/docs/templates/) · [Template registry](https://pressjet.dev/docs/guides/template-registry/)

```ts
const pdf = await pressjet.renderTemplate("invoice", { number: "INV-1042", items });

const saved = await pressjet.documents.renderTemplate("invoice", data, { metadata: { customer: "42" } });
const bytes = await pressjet.documents.pdf(saved.id);

const queued = await pressjet.batches.render("invoice", records, { output: "merged" });
const batch = await pressjet.batches.get(queued.id); // poll until batch.state is not "running"
```

| Method                                                              | Returns                                                                                       |
| ------------------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| `renderTemplate(id, data)`                                          | The PDF from `POST /v1/templates/{id}/render`                                                 |
| `documents.renderTemplate(id, data, { metadata }?)`                 | A saved document; also `documents.generate`, `documents.html`, `get`, `pdf`, `list`, `delete` |
| `batches.render(id, records, { output, idempotencyKey, webhook }?)` | A queued batch of up to 10,000 records, `"files"` or `"merged"`                               |
| `batches.get(id)`                                                   | The batch state, counts, errors and document IDs                                              |

Saved documents and batches need the server's durable jobs database. `expandTemplate` from
`pressjet/template` expands a template in your process without a server.

## PAdES signatures, validation and encryption

```ts
const signed = await pressjet.sign(pdf, {
  name: "Ada Lovelace",
  reason: "Approved",
  signingTime: new Date(),
  level: "B-LTA",
  certify: 2,
  visible: { page: 1, rect: [72, 72, 272, 132] },
});
const report = await pressjet.validateSignatures(signed, { trustAnchors: rootPem });
const protectedPdf = await pressjet.encrypt(pdf, {
  ownerPassword: "owner",
  userPassword: "reader",
  permissions: ["print"],
});
```

Each signature is an incremental revision, so a signed PDF can be signed again. Levels above
`B-B` need a time-stamp authority on the server. See [PDF signatures](../../docs/pdf-signatures.md).

## Signing with your own database

`pressjet.signing` wraps the stateless `/v1/signing/*` routes. You store the envelope and its events
(the source of truth); PressJet keeps nothing. Every call takes the envelope you stored and returns
a transition `{ envelope, events, effects }`: save the new envelope and events in one transaction,
then perform the effects. Envelopes, revisions and events are opaque; pass them back as received.
Save the new envelope only if the stored `version` is still the one you loaded, and on `open`
insert it only if no envelope with that `envelopeId` exists; see
[the storage contract](../../docs/signing-library.md#the-storage-contract).

```ts
const { revision, pdf } = await pressjet.signing.prepareTemplate({ templateId: "agreement", data });
const opened = await pressjet.signing.open({ revision, recipients: ["ana@example.com"] });
await insert(opened.envelope, opened.events, pdf); // your database: insert only if absent
for (const effect of opened.effects) if (effect.kind === "invite") await mail(effect.email, effect.token);

// The signer follows the link: show them the view, then record what they decide.
const view = await pressjet.signing.view({ envelope, token });
const decided = await pressjet.signing.decide({
  envelope,
  token,
  decision: {
    action: "accept",
    name: "Ana Ruiz",
    revisionId: view.revisionId,
    pdfSha256: view.pdfSha256,
    consentVersion: view.consentVersion,
    consent: true,
  },
  client: { ipAddress, userAgent },
});
// Save only if the stored version is still envelope.version, the one you loaded.
if (decided.transition) await save(decided.transition.envelope, decided.transition.events, envelope.version);

// An effect of kind "seal" asks for the final PDF and the evidence file.
const sealed = await pressjet.signing.seal({ envelope, pdf });
await save(
  sealed.transition.envelope,
  sealed.transition.events,
  envelope.version,
  sealed.pdf,
  sealed.evidence,
);
```

Also: `preparePdf` (your own PDF and `SigningFieldInput` fields, each with a required `mark`),
`revoke`, `void`, `voidCopy`, `effects` and `verify` (returns nothing; a refusal is thrown). `verify`
sends `events: []` as given, which checks the chain; leave `events` out to check only the seal. See [docs/signing-library.md](../../docs/signing-library.md).

## Errors

```ts
import { ErrorCode, PressjetConnectionError, PressjetError, PressjetTimeoutError } from "pressjet";

try {
  await pressjet.generate(invoice);
} catch (error) {
  if (error instanceof PressjetError) {
    // A refusal: error.status, error.code, error.title, error.detail, error.requestId, error.retryAfter,
    // error.extensions: the problem's other members, such as max, expected, maxBytes, seq, diagnostics
    if (error.code === ErrorCode.InvalidDocument) {
      console.error(error.detail); // what is wrong and where, as a JSON Pointer such as /children/0/…
    }
  } else if (error instanceof PressjetTimeoutError) {
    // The whole call, retries included, took longer than timeoutMs.
  } else if (error instanceof PressjetConnectionError) {
    // The server could not be reached; error.cause holds the underlying failure.
  }
}
```

- `PressjetError` covers every non-2xx answer. Its message reads
  `"<title>: <detail> (<code>, request <requestId>)"`. `ErrorCode` lists every code the server
  sends; an answer that is not a problem document (from a proxy, say) gets the code
  `http_<status>`.
- `PressjetConnectionError` means no complete answer arrived. `PressjetResponseTooLargeError`, a
  kind of connection error, means the answer was larger than `maxResponseBytes`.
- `PressjetTimeoutError` means the call ran out of time.
- Aborting the call with your own `signal` throws the signal's reason.

Rendering is a pure function of the request, so every operation is safe to retry. The client
retries 429, 502, 503 and 504 answers and connection failures, waiting for `Retry-After` when the
server sends it and otherwise 0.5 s × 2^attempt with ±25% jitter, capped at 8 s. It never waits
past the timeout. Each attempt carries a fresh `X-Request-Id` unless you set one in `headers`.

## Configuration

| Option             | Default                                      | Meaning                                                   |
| ------------------ | -------------------------------------------- | --------------------------------------------------------- |
| `apiKey`           | `PRESSJET_API_KEY`                           | Sent as `Authorization: Bearer <key>`.                    |
| `baseUrl`          | `PRESSJET_URL`, else `http://localhost:8080` | The server origin.                                        |
| `timeoutMs`        | `60000`                                      | For the whole call, retries included.                     |
| `maxRetries`       | `2`                                          | Retries after 429, 502, 503, 504 and connection failures. |
| `maxResponseBytes` | `134217728` (128 MiB)                        | Larger answers fail instead of filling memory.            |
| `headers`          | none                                         | Extra headers on every request.                           |
| `fetch`            | the global `fetch`                           | A custom `fetch`, for proxies or tests.                   |

The environment variables are read only where `process.env` exists, so never in browsers.

## Examples

- [`examples/invoice.mjs`](./examples/invoice.mjs) renders an invoice with the builders to a file.
- [`examples/invoice.tsx`](./examples/invoice.tsx) renders an invoice written in JSX.

## Documentation

- [SDK design](https://github.com/tonysantana1492/pressjet/blob/main/docs/sdk-design.md): the
  contract every PressJet SDK follows.
- [HTTP API](https://github.com/tonysantana1492/pressjet/blob/main/spec/openapi.yaml),
  [document format](https://github.com/tonysantana1492/pressjet/blob/main/spec/document.schema.json)
  and [flow format](https://github.com/tonysantana1492/pressjet/blob/main/spec/flow.schema.json).

## Development

```sh
pnpm install
pnpm build      # dist/esm, dist/cjs and their types, with tsc
pnpm test       # unit and conformance tests
pnpm typecheck  # src, tests and examples
```

Integration tests run against a real server when `PRESSJET_TEST_URL` and `PRESSJET_TEST_API_KEY`
are set (`scripts/test-server.sh` in the repository prints both), and are skipped otherwise.

## License

Apache-2.0

## HTML invoices

Use `client.htmlMultipart(html, images, settings?)` to attach JPEG or PNG files as
`Uint8Array` values keyed by the image's `src`. See [binary HTML images](../../docs/html.md#binary-images).

`await client.html("<p>Invoice 42</p>")` returns PDF bytes. The server compiles the HTML and its
print CSS into a document and renders it with the same engine as `generate`. The settings are:

| Setting        | Meaning                                                                                                |
| -------------- | ------------------------------------------------------------------------------------------------------ |
| `stylesheets`  | Print style sheets as CSS text, up to 8.                                                               |
| `images`       | Resource names mapped to PNG or JPEG bytes, base64 or `data:` URLs, up to 16. No URL is fetched.       |
| `omitImages`   | Image names left out on purpose.                                                                       |
| `profile`      | `standard` (the default), `pdf-ua-1`, `pdf-ua-2`, `pdf-a-2b`, `pdf-a-3b`, `pdf-a-4` or `pdf-a-4f`.     |
| `conformance`  | `"pdf-a-2b"`, `"pdf-a-3b"`, `"pdf-a-4"`, `"pdf-a-4f"`, `"pdf-ua-1"`, `"pdf-ua-2"` or an array of them. |
| `created`      | When the document was made, a `Date` (sent as RFC 3339 in UTC) or a string; needed for PDF/A-2b.       |
| `lang`         | The document's language when the HTML has no `lang` attribute.                                         |
| `fontFamily`   | The default family when the CSS names none.                                                            |
| `fonts`        | Font files the CSS may name, as for `generate`.                                                        |
| `engine`       | `native` (the default), or `reference` for the server's optional WeasyPrint service.                   |
| `verification` | A [verification code](#verification-codes) on every page; the native engine only.                      |

[Deployment and limits](../../docs/self-hosting.md#print-existing-html)
