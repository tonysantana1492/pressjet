# Barcodes and verification codes

Pressjet draws barcodes as vectors, and can stamp every page of a document with a code that
says where the document came from. A person who holds a printed or forwarded copy scans the code
and learns which document it is, which page they hold, and whether the copy still matches the
source the issuer keeps.

## Barcodes

A `barcode` node draws one symbol. It goes in a page or a view, like a block image, and is never
split across pages.

```json
{
  "type": "barcode",
  "properties": {
    "format": "qr",
    "value": "https://example.com/lease/OH-2026-0417",
    "style": { "width": 72 }
  },
  "children": []
}
```

| Format | Holds | Notes |
| --- | --- | --- |
| `qr` | Any text, up to 2,331 bytes (at `M`) | `errorCorrection`: `L`, `M` (default), `Q` or `H`. |
| `pdf417` | Any text, up to 1,033 bytes | `errorCorrection` 0 to 8 (chosen by size when absent), `columns` 1 to 30. Without `columns` it takes the shape of its box. |
| `datamatrix` | Any text, up to 1,555 bytes | Square symbols. |
| `code128` | Printable ASCII | A linear code: it fills its box. Give it a width and a height. |

- **Size.** Without a width or height a code takes one point per module. A two-dimensional code
  keeps square modules and is centred in its box, with its quiet zone inside the box. Modules
  under 0.25 mm are reported as `barcode_too_small`.
- **Color.** `style.color` sets the dark modules; light modules are not painted.
- **Page numbers.** `{pageNumber}` and `{totalPages}` in `value` are replaced on each page, as in
  `pageNumberText`.
- **Accessibility.** A barcode is a figure in a tagged PDF; `alt` describes it, `"Barcode"` by
  default.

"QR Code" is a registered trademark of DENSO WAVE INCORPORATED.

## Verification codes

The document property `verification` adds a code to the margin of every page:

```json
{
  "type": "document",
  "properties": {
    "title": "Residential lease",
    "verification": { "id": "OH-2026-0417", "url": "https://verify.example.com/check" }
  },
  "children": []
}
```

Each page's code carries:

| Field | Meaning |
| --- | --- |
| `id` | The document's reference, such as a contract number: 1 to 64 letters, digits or `- _ . : /`. |
| `d` | A digest of the source: the first 16 bytes of the SHA-256 of the document JSON with its keys sorted and the `verification` property left out, in base64url. |
| `p` | The page number and the page count, such as `3/12`. A missing page shows. |
| `k` | The [key scope](#key-scopes) the code was issued for: 16 hex digits naming the API key that asked for the document. Present only in signed codes. |
| `s` | An Ed25519 signature of the key scope, the id, the digest and the page count, when the server holds a verification key and the key that asked may obtain signed codes. |

With `url`, the code is that address with `id`, `v`, `d`, `p`, `k` and `s` query parameters, so a
phone camera opens the issuer's page. Without it, the code is the text
`PJV1:<id>:<digest>:<page>/<total>:<key scope>:<signature>`, or
`PJV1:<id>:<digest>:<page>/<total>` when it is not signed.

In a `url`, put `{id}` as the last path segment, as in `https://verify.example.com/check/{id}`,
and the code carries the id there instead of as `id`; or leave `{id}` out and the code carries
`id=`. A code without `id` is read with its last path segment as the id, so a signed code whose
url puts `{id}` anywhere else does not verify.

| Option | Default | Meaning |
| --- | --- | --- |
| `format` | `qr` | `qr`, `pdf417` or `datamatrix`. |
| `position` | `bottom-right` | `bottom-right`, `bottom-left`, `bottom-center`, `top-right`, `top-left`, `left-edge` or `right-edge`. The edge positions run the code and its caption up the side margin, as many legal documents do. |
| `size` | 72 | The code's short side in points, 18 to 144. |
| `caption` | `true` | Print the id and the page number beside the code. |
| `inset` | centred | Distance from the page edge in points. |

**The code never covers content.** It is sized to fit the page's own margin (its padding), less a
gap, so a document with narrow margins gets a smaller code rather than one over its text. When a
code would be too small to scan, the layout report says so, and a code that something else is
drawn over is reported as `barcode_covered`: choose another `position` or a wider margin.

## Checking a code

`POST /v1/verify` reads the text a scanner returns:

```json
{ "version": 1, "code": "https://verify.example.com/check?id=OH-2026-0417&v=1&d=…&p=3/12&s=…" }
```

```json
{
  "valid": true,
  "id": "OH-2026-0417",
  "digest": "QY7VmyuA4Q_ang5sqG8xaA",
  "page": 3,
  "totalPages": 12,
  "signature": "valid",
  "keyScope": "34c26e154bab5ff5"
}
```

- **`signature`** is `valid` or `invalid` when a public key is known (the request's `publicKey`,
  or else the server's own key), `unchecked` when the code is signed and no key is known, and
  `absent` when the code carries no signature.
- **`keyScope`** is the key scope a signed code names. Send `keyScope` (16 hex digits) in the
  request to accept only the codes issued for that scope: a code issued for another key, one that
  names no scope, or one whose signature no key could check (`unchecked`) is then not valid.
- **`legacy`** is `true` for a code signed before codes named a key scope. Such codes keep
  verifying, but say nothing about which key asked for them.
- **`layout`**, the source document the issuer kept, adds `documentMatches`: whether the code was
  printed from exactly that source.
- **`valid`** is false when the text is not a verification code, or when anything checked
  contradicts it; `reason` then says what: `page` (outside `1…total`), `unsigned` (a public key
  is known but the code carries no signature), `signature` (the signature is invalid), `scope`
  (not issued for the `keyScope` asked for), `unchecked` (a `keyScope` was asked for but no public
  key is known to check the signature) or `document` (the document does not match).
- **Shapes.** A code's id is 1 to 64 letters, digits or `- _ . : /`, and its digest is 22
  base64url characters, as every stamp writes them; text of any other shape is not a code.
- **Unsigned codes.** When a public key is known, an unsigned code is not valid: a deployment that
  signs its codes never prints one without a signature for its own documents. Without any key
  (a deployment without `PRESSJET_VERIFICATION_KEY`, and no `publicKey` in the request), an
  unsigned code is valid when its page and document check out; it proves only what
  `documentMatches` says, as does a code whose signature is `unchecked`.

`/v1/verify` answers JSON and may be called with a publishable key, so a verification page can
check codes from the browser. The CLI does the same without a server:

```bash
pressjet verify '<scanned text>' --key <public key> --document lease.json --key-scope 34c26e154bab5ff5
```

It prints the answer and exits 1 when the code does not hold.

Codes that name a key scope are read by this version and later; an older `pressjet verify` or
server reports their signature as invalid.

## Key scopes

On a server with several API keys, one deployment key signs the codes of every key's documents.
So that a verifier can tell its own documents from those another key asked for, each signed code
names the key scope it was issued for, and the signature covers it:

| Who asks for the document | Key scope |
| --- | --- |
| A key in `PRESSJET_API_KEYS_FILE` | The first 16 hex digits of the SHA-256 of the key: the start of its `hash` after `sha256:`. |
| The single `PRESSJET_API_KEY` | The first 16 hex digits of the SHA-256 of that key. |
| Anyone, with `PRESSJET_AUTH=disabled` | `0000000000000000`, the anonymous scope. |
| `pressjet render` and renders in your own process with the Rust crates | `0000000000000000`. |
| A durable job | The scope of the key that queued it. |
| A signing project of the signing service | The first 16 hex digits of the SHA-256 of the project's name. |

To find the scope of a key you hold:

```bash
printf %s "$PRESSJET_API_KEY" | sha256sum | cut -c1-16
```

Rotating a key changes its scope: codes printed before keep verifying (they carry the old scope),
so a verifier that checks `keyScope` should accept the old and the new scope during the rotation.

**Who gets signed codes.** Signing a code is the `verification:sign` capability of a key. Secret
keys have it; a key file entry can turn it off with `"signVerificationCodes": false`. Publishable
keys never have it (an entry that sets it to `true` is refused), so documents rendered with a
publishable key, such as a preview in the browser, carry an unsigned code, which `/v1/verify`
reports as `unsigned` on a server that holds a key. Render the documents you issue with a secret
key.

## Keys

```bash
pressjet keys verification
```

prints a new seed and its public key. Set the seed as `PRESSJET_VERIFICATION_KEY` on the server
(and wherever `pressjet render` should sign), and publish the public key: `/v1/info` lists it as
`verificationKey`. Without a key, codes carry no signature and `/v1/verify` can only compare
digests. Installing a key makes codes printed unsigned before it fail with `unsigned`. Rotating
the key does not invalidate codes already printed if verifiers keep the old public key.

## What a code does not prove

- **It is not a digital signature of the PDF.** It proves that the issuer produced a document with
  this id, source and page count for the key scope it names. To bind the PDF bytes themselves, also sign it with
  [`/v1/sign`](self-hosting.md#signing).
- **A copy can be edited around the code.** The code proves which document a page belongs to; to
  know whether a printed page says what the source says, compare it with the issuer's copy, which
  `documentMatches` identifies.
- **The signature covers the page count, not each page's content.** Pages of two documents with
  the same id and source cannot be told apart, because they are the same document.
