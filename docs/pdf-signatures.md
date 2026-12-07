# PDF signatures: PAdES, validation and encryption

PressJet signs PDFs at all four PAdES baseline levels (B-B, B-T, B-LT and B-LTA), validates
detached CMS/CAdES signatures, certifies documents with DocMDP, and encrypts PDFs with AES-256.
Keys can come from a PKCS#12 file, a PKCS#11 HSM, AWS KMS, Azure Key Vault or Google Cloud KMS.
[Release availability](release-notes.md)

| Level | What it adds | Needs |
| --- | --- | --- |
| B-B | A CAdES detached signature bound to the signer's certificate | A certificate and its key |
| B-T | An RFC 3161 time-stamp that proves when the signature existed | A time-stamp authority (TSA) |
| B-LT | The certificates and OCSP or CRL answers needed to validate it later, in the PDF's DSS | Access to the issuers' OCSP or CRL servers |
| B-LTA | A document time-stamp over all of it, renewable before it expires | The TSA again |

Signing appends incremental revisions and leaves earlier signed bytes intact. Later
changes remain subject to document certification, field locks and revision validation. The
server sends B-B to the signing worker and completes higher levels without passing the key to
its network transport. [Revision preparation](../crates/pressjet-pades/src/pdf/prepare.rs) ·
[Modification checks](../crates/pressjet-pades/src/pdf/diff.rs)

## Algorithms and trust

The default policy accepts RSA PKCS#1 v1.5 and RSA-PSS with 2048–8192-bit RSA keys and ECDSA
with NIST P-256, P-384 or P-521. Allowed digests are SHA-256, SHA-384 and SHA-512. PSS
validation requires compatible MGF1 and digest-length salt. The default software signing
algorithm is RSA PKCS#1 v1.5 with SHA-256 or a curve-matched ECDSA digest. SHA-1 and MD5 are
refused as signature digests. SHA-1 identifiers defined for OCSP or DSS are a separate use.
Rust callers can narrow the policy. [Algorithm policy and tests](../crates/pressjet-pades/src/algorithm.rs)

CMS binds signed attributes, the certificate and the covered PDF bytes. X.509 path validation
checks issuer signatures, validity, relevant key usage and constraints to an explicit trust
anchor. Timestamp checks cover the RFC 3161 imprint, nonce where applicable, signature and
TSA purpose. Revocation checks use supported OCSP responses or CRLs with issuer, signature and
freshness checks. The DSS stores available certificates and evidence for offline validation.
Certificate policy processing, name constraints, indirect and delta CRLs, and signature field
seed-value enforcement are outside the supported validation subset.
[Certificate paths](../crates/pressjet-pades/src/chain.rs) ·
[Timestamps](../crates/pressjet-pades/src/tsp.rs) ·
[Revocation](../crates/pressjet-pades/src/revocation.rs) ·
[DSS](../crates/pressjet-pades/src/pdf/dss.rs) ·
[RFC 3161](https://www.rfc-editor.org/rfc/rfc3161) · [RFC 6960](https://www.rfc-editor.org/rfc/rfc6960)

## Sign over HTTP

`POST /v1/sign` with the server's certificate (`PRESSJET_SIGNING_P12_BASE64` and
`PRESSJET_SIGNING_P12_PASSPHRASE`; RSA 2048 bits or more, or ECDSA P-256, P-384 or P-521).

```json
{
  "version": 1,
  "pdf": "<base64>",
  "signature": {
    "name": "Ada Lovelace",
    "reason": "Approved",
    "level": "B-LTA",
    "certify": 2,
    "visible": { "page": 1, "rect": [72, 72, 272, 132] },
    "lock": { "action": "include", "fields": ["Total"] },
    "digest": "SHA-256"
  }
}
```

| Field | Meaning |
| --- | --- |
| `level` | `B-B` (default), `B-T`, `B-LT`, `B-LTA`. Above B-B the server needs `PRESSJET_TSA_URL`. |
| `certify` | `true` or `1`: no changes allowed afterwards; `2`: form filling and signing; `3`: also annotations. Only the first signature may certify. |
| `field` | Sign this empty signature field, or name the new one. |
| `visible` | Page, rectangle `[left, bottom, right, top]` in points, and optional `lines` of text. |
| `lock` | Lock form fields once signed: `all`, or `include`/`exclude` a list of `fields`. |
| `digest` | `SHA-256`, `SHA-384` or `SHA-512`. |
| `rsaPadding` | `pkcs1` (default) or `pss`, for RSA keys. |

Configuration for levels above B-B:

| Variable | Meaning |
| --- | --- |
| `PRESSJET_TSA_URL` | The RFC 3161 time-stamp authority. The server reaches no other host for time-stamps. |
| `PRESSJET_TSA_AUTHORIZATION` | An `Authorization` header value for a commercial TSA. |
| `PRESSJET_REVOCATION_HOSTS` | Comma-separated OCSP and CRL hosts the server may contact for B-LT and B-LTA. Unset: the hosts your own certificates name. |
| `PRESSJET_TRUST_ANCHORS` | PEM file with anchors for both the document signer and TSA chains at B-LT and B-LTA. When unset, completion uses self-issued certificates carried by the signatures or stored in the PDF's validation data. |

Set `PRESSJET_LOG_FAILURES=true` to log the reason for a completion failure with its request ID
on standard error.

## Validate

`POST /v1/validate-signatures` with `pdf` and `trustAnchors` (PEM text; or set
`PRESSJET_TRUST_ANCHORS` to a PEM file). The answer lists each inspected signature and document timestamp. You can pass
`validationTime` and `revocation` (`require`, `bestEffort` or `off`). The response's
`valid` flag means every reported signature and timestamp passed and at least one was found.

```json
{
  "valid": true,
  "signatures": [{
    "field": "Signature1", "kind": "signature", "indication": "PASSED", "level": "B-LTA",
    "signer": { "subject": "CN=Ada Lovelace,O=Example,C=US" },
    "algorithm": "ECDSA with SHA-256",
    "proofOfExistence": "2026-12-03T10:00:00Z",
    "modifications": { "level": "validationData", "details": [] },
    "errors": [], "warnings": []
  }]
}
```

`indication` follows ETSI EN 319 102-1: `PASSED`, `FAILED` (tampered, revoked, wrong key usage,
forbidden algorithm, modified beyond what the certification allows) or `INDETERMINATE` (untrusted
chain, expired without a time-stamp, missing revocation data). The server validates offline,
from the PDF's own DSS: a PDF's certificates choose the OCSP and CRL URLs, so fetching them would
let anyone make the server call arbitrary hosts. Sign at B-LT or B-LTA, or validate with the CLI's
`--online` and an explicit host list.

What validation checks, beyond the cryptography:

- The byte range starts the file, its only gap is exactly the signature's `/Contents`, and it
  ends a revision (signature wrapping).
- Every object changed after a signature is classified; redefining page content, resources or a
  locked field fails the signature (incremental saving and shadow attacks).
- The certificate that verifies is the one the signature names (ESS signing-certificate-v2).
- SHA-1, MD5, RSA below 2048 bits and unknown curves fail, in signatures, certificates, OCSP
  answers and CRLs.

## Encrypt

`POST /v1/encrypt` with `pdf` and `encryption`:

```json
{ "version": 1, "pdf": "<base64>",
  "encryption": { "ownerPassword": "…", "userPassword": "…", "permissions": ["print", "copy"] } }
```

AES-256 only (PDF 2.0, V5 R6). Signed PDFs are refused: encryption rewrites every string and
stream, which breaks their signatures.

The owner password is required and must differ from the user password. An empty user password
allows the document to open without an entry prompt. Readers interpret permission flags.
Metadata encryption is the default. Signing and the documented mutation paths require
unencrypted input. [Implementation and tests](../crates/pressjet-engine/src/encrypt.rs)

The [local document workspace](../tools/document-workspace/README.md#protect-and-sign)
can sign a password-protected copy incrementally. It also produces offline HTML and JSON reports
with the file digest, byte integrity, certificate trust and coverage. The workspace runs separately
from the signing endpoints and requires a supplied PKCS#12 identity and trust roots.

## SDKs

| SDK | Sign with PAdES options | Validate | Encrypt |
| --- | --- | --- | --- |
| Python | `client.sign(..., level=, certify=, field=, visible=, lock=, digest=, rsa_padding=)` | `client.validate_signatures(pdf, trust_anchors=)` | `client.encrypt(pdf, owner_password=, ...)` |
| TypeScript | `pressjet.sign(pdf, { level, certify, field, visible, lock, digest, rsaPadding })` | `pressjet.validateSignatures(pdf, { trustAnchors })` | `pressjet.encrypt(pdf, { ownerPassword, ... })` |
| Go | `client.Sign(ctx, pdf, SignatureDetails{Level, CertifyLevel, Visible, Lock, ...})` | `client.ValidateSignatures(ctx, pdf, &ValidationOptions{...})` | `client.Encrypt(ctx, pdf, EncryptOptions{...})` |
| PHP | `$pressjet->sign(..., level:, certify:, visible:, lock:, digest:)` | `$pressjet->validateSignatures($pdf, trustAnchors:)` | `$pressjet->encrypt($pdf, ownerPassword:, ...)` |

## Command line

```sh
pressjet signatures validate signed.pdf --trust root.pem
pressjet signatures validate signed.pdf --trust root.pem --online ocsp.example.com,crl.example.com --json
pressjet signatures extend signed.pdf --level B-LTA --tsa https://tsa.example.com \
  --online ocsp.example.com -o archived.pdf
```

`extend` on a B-LTA document adds a new archival time-stamp: run it before the last one's TSA
certificate expires as part of an archival maintenance policy.
Use `pressjet render request.json --operation encrypt -o encrypted.pdf` for the encryption
request. For signing, call the server from a command-line HTTP client or use an MCP session
configured with a signing identity. The MCP tool exposes baseline signing fields.
Advanced controls are available through HTTP or Rust. Validation exits 0 when all
signatures pass, 1 for failed, indeterminate or unsigned input, and 2 for operational errors.
[CLI parser and dispatch](../crates/pressjet-server/src/signatures.rs)

## Rust

```rust
use pressjet_pades::{sign, validate, AlgorithmPolicy, Level, Services, SignatureOptions,
    SoftwareKey, TrustStore, ValidationPolicy};

let key = SoftwareKey::from_pkcs12(&archive, &passphrase)?;
let signed = sign(&pdf, &SignatureOptions { name: Some("Ada".into()), ..Default::default() },
    Level::BB, &key, Services::default(), &AlgorithmPolicy::default())?;
let report = validate(&signed, &ValidationPolicy::new(TrustStore::from_bytes(&root_pem)?), None)?;
```

Keys can live elsewhere; every provider's signature is checked against its certificate before it
is embedded:

| Provider | Type | Notes |
| --- | --- | --- |
| PKCS#12 or PKCS#8 in memory | `SoftwareKey` | Owned software key material is zeroized on drop. |
| PKCS#11 token or HSM | `provider::pkcs11::Pkcs11Key` (feature `pkcs11`) | Found by label; RSA PKCS#1 v1.5, RSA-PSS, ECDSA. |
| AWS KMS | `provider::remote::KmsProvider` with `KeyService::AwsKms` | SigV4 with `AwsCredentials`; `MessageType: DIGEST`. |
| Azure Key Vault | `KmsProvider` with `KeyService::AzureKeyVault` | Bearer token (static or managed identity). |
| Google Cloud KMS | `KmsProvider` with `KeyService::GoogleKms` | Bearer token (static or metadata server). |
| Anything that can sign a digest | `CallbackProvider` | A closure. |
| A signer that answers later | `prepare_signature` + `cms::PendingCms` | Send `PendingCms::digest()`, then `finish` with the signature and `PreparedPdf::embed`. |

`pressjet_pades::evidence` adds what an e-signature workflow records around the PDF: a
hash-chained `AuditTrail`, a `CompletionCertificate` sealed as CMS with an optional timestamp,
and `qr_payload` for a signed QR code. The electronic agreement workflow emits its own CMS
evidence. Keep provider credentials, certificate renewal, and key custody in your integration.
[Evidence implementation and checks](../crates/pressjet-pades/tests/evidence.rs) ·
[Electronic signing](signing-workflows.md)

## Interoperability and compliance

CI exercises pyHanko validation, including offline ETSI AdES LTA, and Poppler pdfsig CMS
checks on selected test-PKI outputs. The PKCS#11 integration uses SoftHSM. The cloud KMS
tests use simulated transports. Acrobat and production cloud or HSM deployments remain
separate interoperability checks. The evaluation against ISO 32000-2,
ETSI EN 319 142-1 and 319 102-1, RFC 5280, 3161 and 6960 is in
[`plans/digital-signatures/compliance.md`](../plans/digital-signatures/compliance.md). PressJet
documents the scope of profile evidence in the [standards matrix](standards.md).

### Verify the SHA-384 fixture in Acrobat

The PAdES CI job validates `b-t-sha384.pdf` with pyHanko. It checks the RSA
signature, the SHA-384 document digest, and the embedded RFC 3161 signature
timestamp, including the timestamp's SHA-384 message imprint and trust back to
the test root. The timestamp comes from the local test authority.

1. Download the `pades-sha384-acrobat-fixture` artifact from the PAdES CI job, or
   generate it with
   `cargo run --locked -p pressjet-pades --features testkit --example interop -- interop`.
2. In a disposable Acrobat profile, import `root.cer` into Trusted Certificates
   and trust it as a root for signature validation. The PDF embeds the
   intermediate certificates. Use the root from the same run as the PDF.
3. Open `b-t-sha384.pdf`, open the Signatures panel and validate the signature.
   In Signature Properties, record the signature validation status, whether
   Acrobat reports changes after signing, the document digest algorithm, and
   whether the embedded timestamp and its certificate are trusted.
4. Record the Acrobat version, platform, fixture run, and any revocation
   warnings. The test authority's revocation URLs are offline, so report any
   trust or revocation warning alongside the signature and timestamp results.
