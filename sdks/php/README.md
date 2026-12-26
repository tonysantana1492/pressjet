# PressJet for PHP

**0.2.5** · [Documentation](https://pressjet.dev/docs/sdks/php/) · [What PressJet does](https://pressjet.dev/docs/features/)

The official PHP SDK for [PressJet](https://pressjet.dev/), self-hosted PDF infrastructure and an
alternative to Dompdf and wkhtmltopdf. Render PDFs from HTML or a document tree built with
builders, render stored templates one at a time or in batches, merge, overlay, rasterize, encrypt
and sign PDFs (PAdES), and run e-signature agreements stored in your own database, all through a
PressJet server.

- PHP 8.3 or newer, with `ext-curl` and `ext-json`. No other runtime dependencies.
- Typed for PHPStan and editors: style keys and values are documented array shapes.
- Retries, timeouts and response size limits built in; every server refusal becomes a typed exception.

## Install

Use the [Composer path-repository instructions](https://github.com/tonysantana1492/pressjet/blob/main/docs/beta.md#choose-an-sdk) with the PHP SDK archive.

## Quick start

```php
use Pressjet\Client;

use function Pressjet\{document, page, view, text, pageNumber};

$pressjet = new Client(apiKey: 'pj_sk_...', baseUrl: 'https://pdf.example.com');

$invoice = document(
    ['title' => 'Invoice INV-001'],
    page(
        ['size' => 'A4', 'style' => ['padding' => 40, 'fontFamily' => 'Helvetica', 'fontSize' => 10]],
        text(['style' => ['fontSize' => 20, 'fontWeight' => 'bold']], 'Invoice'),
        text([], 'Billed to ', text(['style' => ['fontWeight' => 'bold']], 'Acme Corp.')),
        pageNumber('Page {pageNumber} of {totalPages}', style: ['position' => 'absolute', 'bottom' => 20, 'right' => 40]),
    ),
);

file_put_contents('invoice.pdf', $pressjet->generate($invoice));
```

A complete example is in [`examples/invoice.php`](examples/invoice.php).

## Builders

```php
use function Pressjet\{document, page, view, text, image, barcode, svg, pageNumber};
```

| Builder | Properties | Children |
| --- | --- | --- |
| `document(array $properties, ...$pages)` | `title`, `author`, `lang`, `created`, `conformance`, `verification` | pages |
| `page(array $properties, ...$children)` | `size`, `style` | views, text, images, barcodes |
| `view(array $properties, ...$children)` | `style`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `keepTogether`, `keepWithNext`, `role`, `level`, `alt`, `id` | views, text, images, barcodes |
| `text(array $properties, ...$children)` | `style`, `fixed`, `hideOnFirstPage`, `wrap`, `break`, `pageNumberText`, `keepWithNext`, `keepTogether`, `role`, `level`, `alt`, `id` | strings, numbers, text, images |
| `image(src: ..., bytes: ..., style: ..., fixed: ..., hideOnFirstPage: ..., wrap: ..., break: ..., keepWithNext: ..., role: ..., alt: ..., id: ...)` | named arguments | none |
| `barcode(string $format, string $value, errorCorrection: ..., columns: ..., style: ..., fixed: ..., hideOnFirstPage: ..., wrap: ..., break: ..., keepWithNext: ..., role: ..., alt: ..., id: ...)` | named arguments | none |
| `svg(string $src, style: ..., fixed: ..., hideOnFirstPage: ..., wrap: ..., break: ..., keepWithNext: ..., role: ..., alt: ..., id: ..., href: ...)` | named arguments | none |
| `table(array $columns, ?iterable $rows, style: ..., headerStyle: ..., rowStyle: ..., repeatHeader: ..., keepWithNext: ..., break: ..., id: ...)` | named arguments | none; cells are strings, numbers, null or nodes |
| `chart(string $kind, alt: ..., categories: ..., series: ..., points: ..., stacked: ..., horizontal: ..., legend: ..., valueLabels: ..., grid: ..., dataTable: ..., axis: ..., style: ..., keepWithNext: ..., break: ..., id: ...)` | named arguments | none; `series` are arrays of `values` with optional `name` and `color`, `points` for scatter |
| `pageNumber(string $template = '{pageNumber} / {totalPages}', style: ..., fixed: true, hideOnFirstPage: ...)` | named arguments | none |

- `fixed` repeats a node on every page its parent spans (headers, footers), `wrap: false` keeps it
  on one page, and `break: true` starts it on a new page. `keepWithNext: true` allows no page
  break between a node and the next one (a heading and its first paragraph), and `keepTogether`
  keeps a view or paragraph on one page when it fits.
- `size` is `LETTER` (the default), `A4`, `LEGAL` or `A5`, optionally followed by `landscape` or
  `portrait` (`'A4 landscape'`), or a width and a height with units (`'210mm 297mm'`).
- `role` places a node in the logical structure of a tagged PDF (`heading`, `paragraph`, `list`,
  `listItem`, `label`, `listBody`, `table`, `tableHead`, `tableBody`, `row`, `headerCell`,
  `cell`, `figure`, `caption`, `section`, `quote`, or `artifact` for decoration), with `level`
  (1 to 6) for a heading and `alt` for a figure or image. `id` (`^[A-Za-z0-9_.:-]{1,64}$`, unique)
  names a node: the PDF carries it as a named destination and `check()` reports where it landed.
- On the document, `lang` is a language tag such as `'en'` or `'es-MX'`, `created` is when it was
  made (ISO 8601, or a `DateTimeInterface` sent as RFC 3339 in UTC), and `conformance` is
  `'pdf-a-2b'`, `'pdf-a-3b'`, `'pdf-a-4'`, `'pdf-a-4f'`, `'pdf-ua-1'`, `'pdf-ua-2'` or a list of them. PDF/UA-1 needs `title` and `lang`; PDF/A-2b
  needs `created`.

  ```php
  document(
      ['title' => 'Lease', 'lang' => 'en', 'created' => new DateTimeImmutable(), 'conformance' => ['pdf-a-2b', 'pdf-ua-1']],
      page(['size' => 'LETTER'],
          text(['role' => 'heading', 'level' => 1, 'keepWithNext' => true, 'id' => 'rent'], 'Rent'),
          text(['role' => 'paragraph'], 'The tenant pays on the first day of each month.'),
      ),
  );
  ```

- Children that are `null` or `false` are dropped and arrays (or any iterable) are flattened, so
  conditional and repeated content reads naturally:

  ```php
  view([],
      array_map(fn ($line) => text([], $line), $lines),
      $paid ? text([], 'Paid') : null,
  );
  ```

- Numbers inside `text()` become strings. Properties left unset or `null` are omitted.
- Unknown property or style keys, and children a node cannot hold (a string inside a `view()`, for
  example), throw `InvalidArgumentException` when the node is built.
- Nodes are plain values (`$node->type`, `$node->properties`, `$node->children`) that serialize
  with `json_encode()` or `$node->toJson()` exactly as
  [`spec/document.schema.json`](../../spec/document.schema.json) expects.

### Styles

A style is an associative array. Every builder documents the full style shape, so PHPStan and
editors complete keys and check values such as `'fontWeight' => 'bold'` or
`'justifyContent' => 'space-between'`. To type a style in your own code:

```php
/**
 * @phpstan-import-type StyleArray from \Pressjet\Style
 */
final class Theme
{
    /** @var StyleArray */
    public const HEADING = ['fontSize' => 20, 'fontWeight' => 'bold'];
}
```

`Pressjet\Style::KEYS` lists every allowed key. Lengths are points as numbers, or strings such as
`'12mm'`, `'50%'` or `'auto'`.

`fontFamily` takes any family or a CSS-style list such as `'Brand, Archivo, sans-serif'`; the first
available wins. The built-in families are `Helvetica`, `Times-Roman`, `Courier` and `Archivo`;
others are installed on the server or sent with the request's `fonts` (see [Fonts](#fonts)).
Side borders (`borderTop`, `borderRight`, `borderBottom`, `borderLeft`) take a width or the
shorthand `'1 solid #ddd'`. `backgroundImage` takes a CSS linear or radial gradient and
`boxShadow` up to 4 outer shadows in points (`'0 4pt 12pt rgba(0, 0, 0, 0.25)'`); a blurred shadow
past the document's mask budget is left out and reported as `shadow_budget`.

### Images and binary input

PHP has one string type for text and bytes, so the SDK makes the difference explicit:

- `image(bytes: file_get_contents('logo.png'))` takes the raw PNG or JPEG file contents; the SDK
  base64-encodes them.
- `image(src: 'data:image/png;base64,...')` takes base64 or a `data:` URL and sends it unchanged.

Client methods that take files (`merge`, `overlay`, `editText`, `draw`'s appended PDFs, `rasterize`, `sign`) treat a
plain string as raw bytes and base64-encode it. Wrap an already encoded value in `Pressjet\Base64`
to send it unchanged:

```php
use Pressjet\Base64;

$pressjet->merge([$pdfBytes, new Base64($pdfAsBase64)]);
```

### SVG artwork

`svg()` keeps inline SVG markup (up to 128 KB, in the SVG namespace with a viewBox or dimensions)
as vectors, anywhere an image goes. The engine draws a closed profile: shapes, paths and groups,
`use` and `symbol`, clip paths, linear and radial gradients with `spreadMethod="pad"`, style
sheets of simple selectors, and `text` and `tspan` set as selectable text. It refuses what lies
outside it (raster images, masks, patterns, filters, markers, scripts, reflected or repeated
gradients, text on a path, a `use` that contains itself) and SVGs past its element, style and text
budgets; nothing outside the SVG is read. The
[document format](../../docs/document-format.md) lists the profile.

```php
svg('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><circle cx="24" cy="24" r="20" fill="#0ea5e9"/></svg>', style: ['width' => 36, 'height' => 36], alt: 'Logo');
```

### Barcodes and verification codes

`barcode()` draws a QR, PDF417, Data Matrix or Code 128 symbol as vectors, anywhere an image goes.
Without a width or height it takes one point per module; `color` in its style sets the dark
modules, and `{pageNumber}` and `{totalPages}` in its value are filled in on each page.
`errorCorrection` is `'L'`, `'M'`, `'Q'` or `'H'` for QR and 0 to 8 for PDF417, which also takes
`columns` (1 to 30). A module narrower than 0.25 mm is reported as `barcode_too_small` (with
`$diagnostic->module` in millimetres), and one with something drawn over it as `barcode_covered`.

```php
barcode('qr', 'https://example.com/lease/OH-2026-0417', errorCorrection: 'Q', style: ['width' => 72]);
barcode('code128', 'OH-2026-0417', style: ['width' => 180, 'height' => 40]);
```

The document property `verification` prints a code in the margin of every page with the document's
id, a digest of its source, the page number and total, and, when the server holds a verification
key, a signature. `id` is required; `url` (https) makes it a link a phone camera opens; `format` is
`qr` (the default), `pdf417` or `datamatrix`; `position` is `bottom-right` (the default),
`bottom-left`, `bottom-center`, `top-right`, `top-left`, `left-edge` or `right-edge`; `size` (18 to
144 points, 72 by default), `inset` (points from the page edge) and `caption` (true by default: the
id and page beside the code) complete it. `html()` takes the same `verification` setting.

```php
document(
    ['title' => 'Lease', 'verification' => ['id' => 'OH-2026-0417', 'url' => 'https://verify.example.com/check']],
    page([], text([], 'The tenant pays on the first day of each month.')),
);
```

`verify()` reads back the text a scanner returns (see [Client](#client)). Codes and their format
are described in [`docs/verification.md`](../../docs/verification.md).

## Client

```php
$pdf = $pressjet->generate($document);                       // PDF bytes

$preview = $pressjet->preview($document, ['scale' => 1.5]);  // Pressjet\Preview
$preview->pdf;                                               // PDF bytes
$preview->totalPages;
$preview->pages[0]->png;                                     // PNG bytes, plus pageNumber, width, height

$report = $pressjet->check($document);                       // Pressjet\Check, the layout report
$report->ok;                                                 // false when a diagnostic is an error
foreach ($report->diagnostics as $problem) {                 // Pressjet\Diagnostic
    echo "{$problem->code} at {$problem->pointer}: {$problem->fix}\n";
}
$report = $pressjet->check(json_decode($modelOutput));       // JSON decoded to objects, not arrays
foreach ($report->anchors as $anchor) {                      // Pressjet\Anchor, for nodes with an id
    echo "{$anchor->id} on page {$anchor->page} at {$anchor->x}, {$anchor->y}\n";
}
$report = $pressjet->checkHtml($html, ['stylesheets' => [$css]]); // the same report for HTML

$answer = $pressjet->verify($scannedText);                    // Pressjet\Verification
$answer->valid;                                              // false when the code does not hold
$answer->id; $answer->page; $answer->totalPages;             // what the code says
$answer->signature;                                          // 'valid', 'invalid', 'unchecked' or 'absent'
$answer = $pressjet->verify($scannedText, publicKey: $key, layout: $lease); // adds documentMatches

$pdf = $pressjet->draw($flow, appendPdfs: [$otherPdf]);       // Pressjet\Flow or an array
$pdf = $pressjet->merge([$first, $second]);
$raster = $pressjet->rasterize($pdf, ['maximumPages' => 1]); // Pressjet\Raster
$raster = $pressjet->rasterize($png, ['mimeType' => 'image/png']);
$overlaid = $pressjet->overlay($pdf, [[
    'pages' => 'all',
    'width' => 300,
    'height' => 80,
    'content' => ['type' => 'text', 'properties' => ['style' => ['opacity' => 0.25]], 'children' => ['DRAFT']],
]]);
$edited = $pressjet->editText($pdf, [['page' => 1, 'find' => 'Acme Corp', 'replace' => 'Wonderful Widgets']]);
$pages = $pressjet->readText($pdf, [1]);                      // text blocks with their place and font
$signed = $pressjet->sign($overlaid, name: 'Ada Lovelace', reason: 'Approved', signingTime: new DateTimeImmutable());

$pressjet->info();    // ['name' => 'pressjet', 'version' => ..., 'operations' => [...], 'verificationKey' => ..., 'limits' => [...]]
$pressjet->health();  // ['status' => 'ok', 'version' => ...]
```

Raster options are `scale`, `maximumPages`, `maximumInputPixels`, `mimeType` and
`maximumImageDimension` (see [`spec/openapi.yaml`](../../spec/openapi.yaml)). `signingTime` is optional; the server records its own clock and refuses a time more than 300 s from it. When given, it is sent
as RFC 3339 in UTC. Servers without a signing certificate refuse `sign()` with
`signing_not_configured`.

`verify()` takes the decoded text of a code printed by the document property `verification`.
`publicKey` (base64url, as `info()` lists it in `verificationKey`) checks the signature, by
default with the server's own key; `signature` is `unchecked` when the code is signed and no key
is known, and `absent` when the server that printed it had none. `layout`, the source document
the issuer kept (a `Document`, or JSON decoded to objects), adds `documentMatches`. Text that is
not a verification code answers with `valid` false and a `reason`, not an exception. A
publishable key may call `verify()`.

A layout report's `anchors` list, for every node with an `id`, the page it first appears on and
its box there (`x`, `y`, `width`, `height` in points from the page's top left corner).
`Pressjet\DiagnosticCode` lists every diagnostic code, including `font_substituted`,
`invalid_request`, `ignored_css`, `ignored_html`, `missing_resource`, `barcode_too_small` and
`barcode_covered`.

### Fonts

`generate()`, `preview()` and `check()` take a `fonts:` argument, and `html()` and `checkHtml()` a
`fonts` setting: up to 32 TrueType or OpenType files the document may name in `fontFamily`.
`src` is the raw file contents (or a `Base64` value); `family` defaults to the family the file
names.

```php
$brand = ['family' => 'Brand', 'weight' => 700, 'style' => 'normal', 'src' => file_get_contents('Brand-Bold.ttf')];

$pdf = $pressjet->generate($document, fonts: [$brand]);
$preview = $pressjet->preview($document, ['scale' => 1.5], fonts: [$brand]);
$report = $pressjet->check($document, fonts: [$brand]);
```

A family without the weight or style asked for is reported as `font_substituted`.

### Flows

A flow draws long plain text (terms, logs) on fixed pages without a layout tree
([`spec/flow.schema.json`](../../spec/flow.schema.json)):

```php
use Pressjet\Flow;

$terms = new Flow(
    page: ['width' => 612, 'height' => 792, 'margin' => 48],
    defaults: ['size' => 11, 'gap' => 6],
    title: 'Terms',
    commands: [
        Flow::text('Terms of service', font: 'bold', size: 16, gap: 12),
        Flow::text('These terms apply to every order.'),
        Flow::space(12),
        Flow::pageBreak(),
        Flow::text('Second page'),
    ],
    footer: ['text' => 'Page {pageNumber} of {totalPages}', 'x' => 48, 'y' => 24, 'size' => 8, 'color' => [0.4, 0.4, 0.4]],
);

$pdf = $pressjet->draw($terms);
```

`Flow::reserve($points)` starts a new page unless that much room is left, and
`Flow::image(bytes: ...)` or `Flow::image(src: ...)` draws an image.

## Configuration

```php
$pressjet = new Client(
    apiKey: 'pj_sk_...',            // default: PRESSJET_API_KEY
    baseUrl: 'https://pdf.example.com', // default: PRESSJET_URL, else http://localhost:8080
    timeout: 60.0,                 // seconds for a whole call, including retries
    maxRetries: 2,                 // after 429, 502, 503, 504 and connection failures
    maxResponseBytes: 128 * 1024 * 1024,
    headers: ['X-Tenant' => 'acme'],
);
```

Every request sends `Authorization: Bearer <key>`, `User-Agent: pressjet-php/<version>` and a fresh
`X-Request-Id` (kept across the retries of one call). Rendering is a pure function of the request,
so every operation is safe to retry: the client waits for `Retry-After` when the server sends it,
and otherwise backs off from 0.5 s, doubling each time with ±25% jitter, capped at 8 s and never
past the timeout.

Override the timeout or add headers for one call with `RequestOptions`, the `options` argument of
every method (it follows the call's inputs; `fonts` comes after it, so pass that by name):

```php
use Pressjet\RequestOptions;

$pressjet->generate($document, new RequestOptions(timeout: 10.0, headers: ['X-Request-Id' => $traceId]));
```

### Custom HTTP transport

Requests go through `Pressjet\Http\Transport`, a one-method interface
(`send(Request): Response`). The default is `Pressjet\Http\CurlTransport`. To use another HTTP
stack, such as a PSR-18 client, implement the interface and pass it as
`new Client(transport: $yourTransport)`. The client keeps retries, errors and decoding; a transport
only moves bytes and throws `ConnectionException`, `TimeoutException` or
`ResponseTooLargeException`.

## Templates, saved documents and batches

Render a template stored on your server by its ID, keep the PDF on the server, or render many
records in the background. [Templates](https://pressjet.dev/docs/templates/) · [Template registry](https://pressjet.dev/docs/guides/template-registry/)

```php
$pdf = $pressjet->renderTemplate('invoice', ['number' => 'INV-1042', 'items' => $items]);

$saved = $pressjet->documents()->renderTemplate('invoice', $data, ['customer' => '42']);
$bytes = $pressjet->documents()->pdf($saved['id']);

$queued = $pressjet->batches()->render('invoice', $records, output: 'merged');
$batch = $pressjet->batches()->get($queued['id']); // poll until $batch['state'] is not 'running'
```

| Method | Returns |
| --- | --- |
| `renderTemplate($id, $data)` | The PDF from `POST /v1/templates/{id}/render` |
| `documents()->renderTemplate($id, $data, $metadata)` | A saved document; also `generate`, `html`, `get`, `pdf`, `list`, `delete` |
| `batches()->render($templateId, $records, output:, idempotencyKey:, webhook:)` | A queued batch of up to 10,000 records, `'files'` or `'merged'` |
| `batches()->get($id)` | The batch state, counts, errors and document IDs |

Saved documents and batches need the server's durable jobs database.

## PAdES signatures, validation and encryption

```php
$signed = $pressjet->sign($pdf, name: 'Ada Lovelace', reason: 'Approved', signingTime: new DateTimeImmutable(),
    level: 'B-LTA', certify: 2, visible: ['page' => 1, 'rect' => [72, 72, 272, 132]]);
$report = $pressjet->validateSignatures($signed, trustAnchors: file_get_contents('root.pem'));
$protected = $pressjet->encrypt($pdf, ownerPassword: 'owner', userPassword: 'reader', permissions: ['print']);
```

Each signature is an incremental revision, so a signed PDF can be signed again. Levels above
`B-B` need a time-stamp authority on the server. See [PDF signatures](../../docs/pdf-signatures.md).

## Signing with your own database

`$client->signing()` wraps the stateless `/v1/signing/*` routes. You store the envelope and its
events (the source of truth); PressJet keeps nothing. Every call takes the envelope you stored and
returns a transition `['envelope' => ..., 'events' => [...], 'effects' => [...]]`: save the new
envelope and events in one transaction, then perform the effects. Save the new envelope only if the
stored version is still the one you loaded, and on `open` insert it only if no envelope with that
`envelopeId` exists; see [the storage contract](../../docs/signing-library.md#the-storage-contract).

Envelopes, revisions and events are opaque: pass them back exactly as received. They are
`\stdClass` trees, not arrays, on purpose. `json_decode($json, true)` turns the empty object `{}`
(the `data` of a `revoked` event) into `[]`, which changes what the seal covers and makes the
server refuse the envelope with `envelope_seal_invalid`. Store them with `Signing::toJson()`, load
them with `Signing::fromJson()` and read a member with `Signing::member($envelope, 'status')`.
Every parameter that takes one is typed `\stdClass` (events: `list<\stdClass>`); an array is
refused.

```php
use Pressjet\Signing;

$prepared = $pressjet->signing()->prepareTemplate('agreement', $data); // ['revision' => ..., 'pdf' => bytes]
$opened = $pressjet->signing()->open($prepared['revision'], ['ana@example.com']);
insert(Signing::toJson($opened['envelope']), Signing::toJson($opened['events']), $prepared['pdf']); // your database: insert only if absent
foreach ($opened['effects'] as $effect) {
    if ($effect['kind'] === 'invite') {
        mail_invitation($effect['email'], $effect['token']);
    }
}

// The signer follows the link: show them the view, then record what they decide.
$envelope = Signing::fromJson($storedEnvelope);
$view = $pressjet->signing()->view($envelope, $token);
$decided = $pressjet->signing()->decide(
    $envelope,
    $token,
    [
        'action' => 'accept',
        'name' => 'Ana Ruiz',
        'revisionId' => $view['revisionId'],
        'pdfSha256' => $view['pdfSha256'],
        'priorAcceptanceId' => null,
        'consentVersion' => $view['consentVersion'],
        'consent' => true,
    ],
    client: ['ipAddress' => $ip, 'userAgent' => $userAgent],
);
$loadedVersion = Signing::member($envelope, 'version');
if ($decided['transition'] !== null) {
    // Save only if the stored version is still $loadedVersion.
    save(Signing::toJson($decided['transition']['envelope']), Signing::toJson($decided['transition']['events']), $loadedVersion);
}

// An effect of kind "seal" asks for the final PDF and the evidence file.
$sealed = $pressjet->signing()->seal($envelope, $pdf);
save(Signing::toJson($sealed['transition']['envelope']), Signing::toJson($sealed['transition']['events']), $loadedVersion, $sealed['pdf'], $sealed['evidence']);
```

Also: `preparePdf` (your own PDF and fields, each with a required `mark` and no `anchorId`),
`revoke`, `void`, `voidCopy`, `effects` and `verify` (`verify($envelope)` checks only the seal;
`verify($envelope, [])` sends `"events":[]` and checks the chain; it returns nothing; a refusal throws `ApiException`, whose `extensions()` holds the problem's other
members such as `max`, `expected`, `maxBytes`, `seq` and `diagnostics`). See
[docs/signing-library.md](../../docs/signing-library.md).

## Errors

Everything the client throws while talking to a server extends
`Pressjet\Exception\PressjetException`:

| Exception | When |
| --- | --- |
| `ApiException` | The server refused the request. |
| `ConnectionException` | The server could not be reached (after retries). `getCode()` is the curl error number. |
| `TimeoutException` | The call, including retries, passed its timeout. `getPrevious()` keeps the last failure. |
| `ResponseTooLargeException` | The answer was larger than `maxResponseBytes`. |
| `UnexpectedResponseException` | A successful answer did not have the promised shape. |

`ApiException` carries the problem document:

```php
use Pressjet\ErrorCode;
use Pressjet\Exception\ApiException;

try {
    $pressjet->generate($document);
} catch (ApiException $error) {
    $error->status;     // 422
    $error->errorCode;  // 'invalid_document'
    $error->title;      // 'The document cannot be rendered'
    $error->detail;     // what is wrong and where, as a JSON Pointer: '... at /children/0/properties/size'
    $error->requestId;  // quote it when asking for support
    $error->retryAfter; // seconds, on 429 and 503

    if ($error->is(ErrorCode::InvalidDocument)) {
        // ...
    }

    echo $error->getMessage(); // "<title>: <detail> (<code>, request <requestId>)"
}
```

The code is `$error->errorCode` rather than `$error->code` because PHP reserves `Exception::$code`
for an integer; `getCode()` returns the HTTP status. `Pressjet\ErrorCode` lists every code the API
defines, and `$error->errorCodeEnum()` returns it (or `null`). An answer that is not a problem
document gets the code `http_<status>`.

Mistakes in your own input, such as an unknown style key, throw `InvalidArgumentException` before
any request is sent.

## Development

PHP is only needed inside Docker:

```sh
docker run --rm -v "$PWD:/app" -w /app composer:2 composer install
docker run --rm -v "$PWD:/app" -w /app composer:2 vendor/bin/phpstan analyse
docker run --rm -v "$PWD:/app" -w /app composer:2 vendor/bin/phpunit
```

Integration tests run when `PRESSJET_TEST_URL` and `PRESSJET_TEST_API_KEY` are set; start a server
with `scripts/test-server.sh` at the repository root and pass `--network host` plus both variables
to the test container.

## Links

- [SDK design](../../docs/sdk-design.md)
- [HTTP API](../../spec/openapi.yaml), [document format](../../spec/document.schema.json),
  [flow format](../../spec/flow.schema.json)

## License

Apache-2.0. See [LICENSE](LICENSE).

## HTML invoices

Use `$client->htmlMultipart($html, $images, $settings)` to attach raw JPEG or PNG
bytes keyed by the image's `src`. See [binary HTML images](../../docs/html.md#binary-images).

`$client->html('<p>Invoice 42</p>')` returns PDF bytes. The settings are:

| Setting | Meaning |
| --- | --- |
| `stylesheets` | Print CSS, as strings. |
| `images` | Resource names mapped to raw PNG or JPEG bytes (or `Base64` values). No URL is fetched. |
| `omitImages` | Resource names to leave out. |
| `profile` | `standard` (the default), `pdf-ua-1`, `pdf-ua-2`, `pdf-a-2b`, `pdf-a-3b`, `pdf-a-4` or `pdf-a-4f`. |
| `conformance` | `pdf-a-2b`, `pdf-a-3b`, `pdf-a-4`, `pdf-a-4f`, `pdf-ua-1`, `pdf-ua-2` or a list of them. |
| `created` | When the document was made, ISO 8601 or a `DateTimeInterface`; needed for PDF/A-2b. |
| `lang` | The language when the HTML has no `lang` attribute. |
| `fontFamily` | The default family when the CSS names none. |
| `fonts` | Font files, as in [Fonts](#fonts). |
| `engine` | `native` (the default) or `reference`, the optional reference service. |
| `verification` | A verification code on every page, as the document property of that name; the native engine only. |

`$client->checkHtml($html, $settings)` takes the same settings except `engine` and returns the
layout report: what the HTML and CSS compiler leaves out or cannot find (`ignored_css`,
`ignored_html`, `missing_resource`, `invalid_request`) comes first, each with its fix.
[Deployment and limits](../../docs/self-hosting.md#print-existing-html)
