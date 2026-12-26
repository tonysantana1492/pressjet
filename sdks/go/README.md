# PressJet Go SDK

**0.2.5** · [Documentation](https://pressjet.dev/docs/sdks/go/) · [What PressJet does](https://pressjet.dev/docs/features/)

The official Go client for [PressJet](https://pressjet.dev/), self-hosted PDF infrastructure. Render
PDFs from HTML or a document tree built with typed builders, render stored templates one at a time
or in batches, merge, overlay, rasterize, encrypt and sign PDFs (PAdES), and run e-signature
agreements stored in your own database, all through a PressJet server. Standard library only;
Go 1.26 or newer.

## Install

```sh
go get github.com/tonysantana1492/pressjet/sdks/go@v0.2.5
```

```go
import pressjet "github.com/tonysantana1492/pressjet/sdks/go"
```

## Quick start

```go
client := pressjet.NewClient() // reads PRESSJET_API_KEY and PRESSJET_URL

doc := pressjet.Document(pressjet.DocumentProps{Title: "Invoice INV-001"},
	pressjet.Page(pressjet.PageProps{Size: pressjet.A4, Style: &pressjet.Style{Padding: pressjet.Pt(40)}},
		pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{
			FontSize: pressjet.Pt(20), FontWeight: pressjet.FontWeightBold,
		}}, "Invoice"),
		pressjet.Text(pressjet.TextProps{}, "Billed to ",
			pressjet.Text(pressjet.TextProps{Style: &pressjet.Style{FontWeight: pressjet.FontWeightBold}},
				"Acme Corp.")),
		pressjet.PageNumber("Page {pageNumber} of {totalPages}", pressjet.PageNumberProps{}),
	),
)

pdf, err := client.Generate(ctx, doc)
```

A complete program is in [`examples/invoice`](examples/invoice/main.go).

## Operations

Every method takes a `context.Context` first.

| Method | Returns |
| --- | --- |
| `Generate(ctx, doc, ...CallOption)` | PDF bytes |
| `HTML(ctx, html, *HTMLOptions)` | PDF bytes |
| `Preview(ctx, doc, *RasterOptions, ...CallOption)` | `*PreviewResult{PDF, TotalPages, Pages}` with decoded PNG bytes per page |
| `Check(ctx, doc, ...CallOption)` | `*CheckResult{OK, PageCount, Pages, Diagnostics, Anchors, Dropped}`, the layout report; `doc` may be a `*Node` or any JSON value such as a `json.RawMessage` |
| `CheckHTML(ctx, html, *HTMLOptions)` | `*CheckResult` for HTML, as `HTML` would print it with the native engine; the HTML compiler's findings come first |
| `Verify(ctx, code, *VerifyOptions{PublicKey, Layout})` | `*VerifyResult{Valid, Reason, ID, Digest, Page, TotalPages, Signature, DocumentMatches}` for the decoded text of a scanned verification code |
| `Draw(ctx, flow, appendPDFs...)` | PDF bytes |
| `Merge(ctx, pdfs...)` | PDF bytes |
| `Overlay(ctx, pdf, marks, ...CallOption)` | PDF bytes with each `OverlayMark` painted over its pages |
| `EditText(ctx, pdf, edits, *EditTextOptions, ...CallOption)` | PDF bytes with text it shows changed, in the font and color it had. See [Edit text](https://pressjet.dev/docs/edit-text/) |
| `ReadText(ctx, pdf, pages...)` | `[]TextPage`, each page's text blocks with their place and font |
| `Rasterize(ctx, data, *RasterOptions)` | `*RasterResult{TotalPages, Pages}` |
| `Sign(ctx, pdf, SignatureDetails{Name, Reason, SigningTime, Level, ...})` | signed PDF bytes |
| `ValidateSignatures(ctx, pdf, *ValidationOptions)` | `*SignatureValidationReport` |
| `Encrypt(ctx, pdf, EncryptOptions)` | encrypted PDF bytes |
| `Info(ctx)` | `*ServerInfo` (operations, fonts, verification key, page sizes, limits) |
| `Health(ctx)` | `*HealthStatus{Status, Version}` |

Byte inputs are base64-encoded for you. `RasterOptions`, `HTMLOptions` and `VerifyOptions` may be
`nil` to use the server defaults. `SigningTime` is sent as RFC 3339 in UTC; a zero time is left out, so the server records its own clock. The server refuses a time more than 300 s from its clock.

`pressjet.WithFonts(fonts...)` sends TrueType or OpenType faces with `Generate`, `Preview` or
`Check` (at most 32 per request), so `FontFamily` can name them:

```go
brand := pressjet.Font{Family: "Brand", Weight: 700, Style: pressjet.FontStyleNormal, Src: ttf}
pdf, err := client.Generate(ctx, doc, pressjet.WithFonts(brand))
```

`Family`, `Weight` and `Style` default to what the file says. `CheckResult.Anchors` lists where
each node with an `ID` was placed: `{ID, Page, X, Y, Width, Height}` in points from the page's top
left corner. Diagnostic codes are constants such as `pressjet.DiagnosticMissingGlyph`,
`pressjet.DiagnosticFontSubstituted` and `pressjet.DiagnosticBarcodeTooSmall` (with
`Diagnostic.Module`, the module width in millimetres); `Diagnostic.Code` stays a plain string.

### Verification codes

`DocumentProps.Verification` prints a code in the margin of every page: the document id, a digest
of the source, the page number and total, and an Ed25519 signature when the server holds a
verification key. `Verify` reads a scanned code back:

```go
doc := pressjet.Document(pressjet.DocumentProps{Title: "Lease", Verification: &pressjet.Verification{
	ID: "OH-2026-0417", URL: "https://verify.example/check", Position: pressjet.VerificationBottomRight,
}}, pages...)

result, err := client.Verify(ctx, scannedText, &pressjet.VerifyOptions{Layout: doc})
// result.Valid, result.Signature (pressjet.SignatureValid, ...), *result.DocumentMatches
```

`Verification` also takes `Format` (`pressjet.BarcodeQR`, the default, `BarcodePDF417` or
`BarcodeDataMatrix`), `Size` (18 to 144 points), `Inset` (`pressjet.Float`) and `Caption`
(`*bool`, true by default). `VerifyOptions.PublicKey` checks the signature with another server's
key, as its `ServerInfo.VerificationKey` lists it; empty means the called server's own key.
`Layout`, when set, is compared with the code's digest. A publishable key may call `Verify`.

## Builders

```text
Document(DocumentProps{Title, Author, Lang, Created, Conformance}, pages...)
Page(PageProps{Size, Style}, children...)
View(ViewProps{Style, Fixed, Wrap, Break, KeepTogether, KeepWithNext, Role, Level, Alt, ID}, children...)
Text(TextProps{Style, Fixed, Wrap, Break, KeepTogether, KeepWithNext, Role, Level, Alt, ID}, children...)
                                                  strings, numbers, text and image nodes
Image(ImageProps{Src, Style, Fixed, Wrap, Break, KeepWithNext, Role, Alt, ID})
                                                  Src: []byte, base64 string or data: URL
Barcode(BarcodeProps{Format, Value, ErrorCorrection, Columns, Style, Fixed, Wrap, Break,
                     KeepWithNext, Role, Alt, ID})
                                                  QR, PDF417, Data Matrix or Code 128, as vectors
SVG(SVGProps{Src, Href, Style, Fixed, Wrap, Break, KeepWithNext, Role, Alt, ID})
                                                  inline SVG markup, kept as vectors
Table(TableProps{Columns, Rows, Style, HeaderStyle, RowStyle, RepeatHeader, KeepWithNext,
                 Break, ID})
                                                  header row repeats on every page; rows never split
Chart(ChartProps{Kind, Alt, Categories, Series, Points, Stacked, Horizontal, Legend, ValueLabels,
                 Grid, DataTable, Axis, Style, KeepWithNext, Break, ID})
                                                  bar, line, area, pie, donut or scatter chart
PageNumber(template, PageNumberProps{Style, Fixed, HideOnFirstPage})
                                                  "" means "{pageNumber} / {totalPages}"; fixed by default
```

- `nil` children and `false` are dropped, and slices are flattened, so conditional content reads
  naturally. Numbers become strings.
- Every builder returns a `*Node`, a plain struct that marshals to `{type, properties, children}`.
  Unset properties are omitted.
- `HideOnFirstPage` (with `Fixed`) leaves a repeating node off its first page, for a running
  header that starts on page 2.
- `Chart` takes `Series` (`ChartSeries{Name, Values, Color}`) for every kind but `ChartScatter`, which
  takes `Points`; `Axis.Minimum` and `Maximum` are `*float64`, so `new(0.0)` pins a zero.
- `Table` columns are `TableColumn{Header, Width, Align, Style}`; each row lists one cell per
  column: a string, a number, `nil` for an empty cell, or a block node.
- `Fixed`, `Wrap`, `Break`, `KeepTogether` and `KeepWithNext` are `*bool`, so
  `pressjet.Bool(false)` is sent while an unset value is omitted. `KeepWithNext` allows no page
  break before the next node; `KeepTogether` moves a view or text whole when it fits on a page.
- `Role` (`pressjet.RoleHeading`, `pressjet.RoleFigure`, ...), `Level` (1 to 6) and `Alt` build
  the logical structure of a tagged PDF. `ID` (`^[A-Za-z0-9_.:-]{1,64}$`, unique) names the node:
  the layout report lists where it was placed and the PDF carries it as a named destination.
- `DocumentProps.Lang` is a language tag such as `es-MX`; PDF/UA-1 needs it. `Created` is an
  ISO 8601 date-time; PDF/A-2b needs it. `Conformance` lists the standards the PDF is written to (`StandardPDFA2B`, `StandardPDFA3B`, `StandardPDFA4`, `StandardPDFA4F`, `StandardPDFUA1`, `StandardPDFUA2`):
  `pressjet.Conformance{pressjet.StandardPDFA2B, pressjet.StandardPDFUA1}`.
- `Barcode` is a block, so it stands wherever a view may but not inside text. `Format` is
  `pressjet.BarcodeQR`, `BarcodePDF417`, `BarcodeDataMatrix` or `BarcodeCode128`; `Value` may hold
  `{pageNumber}` and `{totalPages}`. `ErrorCorrection` is a QR level (`pressjet.ErrorCorrectionM`,
  ...) or a PDF417 level from `pressjet.PDF417Level(0)` to `PDF417Level(8)`; `Columns` (1 to 30)
  is for PDF417. Style `Color` sets the dark modules; without a width or height the code takes one
  point per module.
- `SVG` is a block too. `Src` is SVG markup, up to 128 KB, in the SVG namespace with a viewBox or
  dimensions. The engine draws a closed profile: shapes, paths and groups, `use` and `symbol`,
  clip paths, linear and radial gradients with `spreadMethod="pad"`, style sheets of simple
  selectors, and `text` and `tspan` set as selectable text. It refuses what lies outside it
  (raster images, masks, patterns, filters, markers, scripts, reflected or repeated gradients,
  text on a path, a `use` that contains itself) and SVGs past its element, style and text budgets;
  nothing outside the SVG is read. The
  [document format](https://github.com/tonysantana1492/pressjet/blob/main/docs/document-format.md) lists the profile.
- `PageProps.Size` is a `PageSize` string: `pressjet.A4`, `pressjet.Letter`, `pressjet.Legal`,
  `pressjet.A5`, optionally followed by `landscape` or `portrait` (`"A4 landscape"`), or a width
  and height with units (`"210mm 297mm"`).
- `Style` has one field per style property. Enumerated values have typed constants
  (`pressjet.FlexDirectionRow`, `pressjet.DisplayBlock`, `pressjet.FontStyleItalic`,
  `pressjet.BorderDashed`, ...). `FontFamily` is any family or a CSS-style list such as
  `"Brand, Archivo, sans-serif"`; `pressjet.FontHelvetica`, `FontTimesRoman`, `FontCourier` and
  `FontArchivo` are the families every server embeds. One-side borders (`BorderTop`, ...) take a
  width or the shorthand `pressjet.Len("1 solid #ddd")`; `Orphans` and `Widows` are line counts.
  Lengths use `*Length`: `pressjet.Pt(10)`, `pressjet.Num(1)` (bare numbers such as flex),
  `pressjet.Pct(50)`, `pressjet.Len("2cm")` or `pressjet.Auto`. Numeric font weights use
  `pressjet.Weight(600)`; opacity uses `pressjet.Float(0.5)`. `BackgroundImage` takes a CSS
  linear or radial gradient and `BoxShadow` up to 4 outer shadows in points
  (`"0 4pt 12pt rgba(0, 0, 0, 0.25)"`); a blurred shadow past the document's mask budget is left
  out and reported as `pressjet.DiagnosticShadowBudget`.

For long plain text (terms, logs), `Flow` describes commands drawn on fixed pages:

```go
flow := pressjet.Flow{
	Page:     pressjet.FlowPage{Width: 612, Height: 792, Margin: 48},
	Defaults: pressjet.FlowDefaults{Size: 11, Gap: 6},
	Commands: []pressjet.FlowCommand{
		{Type: pressjet.FlowText, Text: "Terms of service", Font: pressjet.FlowFontBold, Size: 16},
		{Type: pressjet.FlowSpace, Amount: 12},
		{Type: pressjet.FlowPageBreak},
		{Type: pressjet.FlowText, Text: "Second page"},
	},
}
pdf, err := client.Draw(ctx, flow)
```

## Templates, saved documents and batches

Render a template stored on your server by its ID, keep the PDF on the server, or render many
records in the background. [Templates](https://pressjet.dev/docs/templates/) · [Template registry](https://pressjet.dev/docs/guides/template-registry/)

```go
pdf, err := client.RenderTemplate(ctx, "invoice", map[string]any{"number": "INV-1042", "items": items})

saved, err := client.Documents().RenderTemplate(ctx, "invoice", data, map[string]string{"customer": "42"})
bytes, err := client.Documents().PDF(ctx, saved.ID)

queued, err := client.Batches().Render(ctx, "invoice", records, &pressjet.BatchOptions{Output: "merged"})
batch, err := client.Batches().Get(ctx, queued.ID) // poll until batch.State is not "running"
```

| Method | Returns |
| --- | --- |
| `RenderTemplate(ctx, id, data)` | The PDF from `POST /v1/templates/{id}/render` |
| `Documents().RenderTemplate(ctx, id, data, metadata)` | A saved document; also `Generate`, `HTML`, `Get`, `PDF`, `List`, `Delete` |
| `Batches().Render(ctx, id, records, opts)` | A queued batch of up to 10,000 records, `"files"` or `"merged"` |
| `Batches().Get(ctx, id)` | The batch state, counts, errors and document IDs |

Saved documents and batches need the server's durable jobs database.

## PAdES signatures, validation and encryption

```go
signed, err := client.Sign(ctx, pdf, pressjet.SignatureDetails{
	Name: "Ada Lovelace", Reason: "Approved", Level: pressjet.LevelBLTA, CertifyLevel: 2,
	Visible: &pressjet.VisibleSignature{Page: 1, Rect: [4]float64{72, 72, 272, 132}},
})
report, err := client.ValidateSignatures(ctx, signed, &pressjet.ValidationOptions{TrustAnchors: []string{rootPEM}})
protected, err := client.Encrypt(ctx, pdf, pressjet.EncryptOptions{OwnerPassword: "owner", UserPassword: "reader", Permissions: []string{"print"}})
```

Each signature is an incremental revision, so a signed PDF can be signed again. Levels above
`B-B` need a time-stamp authority on the server. See [PDF signatures](../../docs/pdf-signatures.md).

## Signing with your own database

`client.Signing()` wraps the stateless `/v1/signing/*` routes. You store the envelope and its events
(the source of truth); PressJet keeps nothing. Every call takes the envelope you stored and returns
a `*pressjet.Transition` with `Envelope`, `Events` and `Effects`: save the new envelope and events in
one transaction, then perform the effects. `Envelope`, `Revision` and `Event` are opaque named types
over `json.RawMessage`: they keep the JSON exactly as received, so pass them back as they came
(`envelope.JSON()` is the exact bytes to store). Accessors such as `ID()`, `Version()` and
`Status()` read them without rebuilding them. Save the new envelope only if the stored version is
still the one you loaded, and on `Open` insert it only if no envelope with that ID exists; see
[the storage contract](../../docs/signing-library.md#the-storage-contract).

```go
signing := client.Signing()
prepared, err := signing.PrepareTemplate(ctx, pressjet.PrepareTemplateRequest{
	TemplateID: "agreement", Data: data,
})
opened, err := signing.Open(ctx, pressjet.OpenRequest{
	Revision: prepared.Revision, Recipients: []string{"ana@example.com"},
})
insert(opened.Envelope, opened.Events, prepared.PDF) // your database: insert only if absent
for _, effect := range opened.Effects {
	if effect.Kind == "invite" {
		mail(effect.Email, effect.Token)
	}
}

// The signer follows the link: show them the view, then record what they decide.
view, err := signing.View(ctx, envelope, token)
decided, err := signing.Decide(ctx, pressjet.DecideRequest{
	Envelope: envelope, Token: token,
	Decision: pressjet.Decision{
		Action: "accept", Name: "Ana Ruiz", RevisionID: view.RevisionID,
		PDFSHA256: view.PDFSHA256, ConsentVersion: view.ConsentVersion, Consent: true,
	},
	Client: &pressjet.ClientFacts{IPAddress: ip, UserAgent: agent},
})
if decided.Transition != nil { // nil: the same decision was already recorded
	// Save only if the stored version is still envelope.Version(), the one you loaded.
	save(decided.Transition.Envelope, decided.Transition.Events, envelope.Version())
}

// An effect of kind "seal" asks for the final PDF and the evidence file.
sealed, err := signing.Seal(ctx, envelope, prepared.PDF)
save(sealed.Transition.Envelope, sealed.Transition.Events, envelope.Version(), sealed.PDF, sealed.Evidence)
```

Also: `PreparePDF` (your own PDF and `[]pressjet.FieldInput`, each with a required `Mark`),
`Revoke`, `Void`, `VoidCopy`, `Effects`, `Verify(ctx, envelope, events)` and `VerifySeal(ctx,
envelope)`, which return only an error. `Verify` always sends the events, nil as `[]`, and checks
their chain: an empty list is refused with `event_chain_broken` for an envelope that has events.
`VerifySeal` checks the seal alone. `OpenRequest.ExpiresAt` is sent in UTC to the millisecond. Refusals are `*pressjet.Error`; the problem's other members, such as `max`,
`expected`, `maxBytes`, `seq` and `diagnostics`, are in `problem.Extensions` as raw JSON. See
[docs/signing-library.md](../../docs/signing-library.md).

## Errors

Every refusal is a `*pressjet.Error` with `Status`, `Code`, `Title`, `Detail`, `Type`,
`RequestID`, `RetryAfter` and `Extensions` (the problem document's other members, as `json.RawMessage`). Its message reads `"<title>: <detail> (<code>, request <id>)"`.

```go
pdf, err := client.Generate(ctx, doc)
var problem *pressjet.Error
switch {
case errors.As(err, &problem) && problem.Code == pressjet.CodeInvalidDocument:
	log.Printf("fix the document: %s", problem.Detail) // names a JSON Pointer such as /children/0
case errors.Is(err, context.DeadlineExceeded):
	log.Print("timed out") // the error is a *pressjet.TimeoutError
case err != nil:
	log.Print(err)
}
```

- Constants list every code: `CodeUnauthorized`, `CodeRateLimited`, `CodeInvalidDocument`, ...
  An answer that is not a problem document gets the code `http_<status>` (`pressjet.HTTPCode(502)`).
- `errors.Is(err, &pressjet.Error{Code: pressjet.CodeUnauthorized})` matches by code.
- Connection failures are `*pressjet.ConnectionError`; timeouts are `*pressjet.TimeoutError`. Both
  wrap their cause. A canceled context returns an error wrapping `context.Canceled`.
- An answer larger than the response limit returns an error wrapping `pressjet.ErrResponseTooLarge`.
- `pressjet.IsRetryable(err)` reports the cases the client already retries.

## Configuration

| Option | Default |
| --- | --- |
| `WithAPIKey(key)` | `PRESSJET_API_KEY`; sent as `Authorization: Bearer <key>` |
| `WithBaseURL(url)` | `PRESSJET_URL`, else `http://localhost:8080` |
| `WithTimeout(d)` | 60 s for the whole call, retries included; 0 disables it |
| `WithMaxRetries(n)` | 2 |
| `WithMaxResponseBytes(n)` | 128 MiB |
| `WithHeader(key, value)` | none; added to every request |
| `WithHTTPClient(c)` | a new `http.Client` |

Calls are retried after 429, 502, 503, 504 and connection failures. The client waits for
`Retry-After` when the server sends it, otherwise 0.5 s × 2^attempt with ±25% jitter, capped at
8 s, and never past the timeout or the context deadline. Every request sends
`User-Agent: pressjet-go/<version>` and a fresh `X-Request-Id`.

Per call, the context's deadline shortens the timeout, and `pressjet.ContextWithHeaders(ctx, h)`
adds headers.

## Tests

```sh
go test ./...
```

Integration tests run against a real server when `PRESSJET_TEST_URL` and `PRESSJET_TEST_API_KEY`
are set (`scripts/test-server.sh` in the repository starts one) and are skipped otherwise.

## Documentation

- [HTTP API](../../spec/openapi.yaml), [document format](../../spec/document.schema.json) and
  [flow format](../../spec/flow.schema.json)
- [SDK design](../../docs/sdk-design.md)
- [Package reference](https://pkg.go.dev/github.com/tonysantana1492/pressjet/sdks/go)

## License

Apache-2.0. See [LICENSE](LICENSE).

## HTML invoices

Use `client.HTMLMultipart(ctx, html, images, opts)` to attach raw JPEG or PNG bytes
keyed by the image's `src`. See [binary HTML images](../../docs/html.md#binary-images).

`client.HTML(ctx, "<p>Invoice 42</p>", nil)` returns PDF bytes. `HTMLOptions` carries print
`Stylesheets`, `Images` (raw PNG or JPEG bytes; no URL is fetched), `OmitImages`, `FontFamily`,
`Fonts`, `Lang`, `Created`, `Conformance`, `Verification` (native engine only), `Profile`
(`pressjet.ProfileStandard`, `ProfilePDFUA1`, `ProfilePDFUA2`, `ProfilePDFA2B`, `ProfilePDFA3B`, `ProfilePDFA4` or `ProfilePDFA4F`) and `Engine`: `pressjet.EngineNative` (the default) renders
with the same engine as `Generate`, and `pressjet.EngineReference` uses the server's optional
reference service, refused with `CodeHtmlNotConfigured` without one.

`client.CheckHTML(ctx, html, opts)` takes the same options and returns the layout report, with
codes such as `pressjet.DiagnosticIgnoredCSS`, `DiagnosticIgnoredHTML` and
`DiagnosticMissingResource` first; it does not send `Engine`.
[Deployment and limits](../../docs/self-hosting.md#print-existing-html)
