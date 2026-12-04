# Digital signature infrastructure: architecture and decisions

Status: implemented on `feat/signature-infrastructure` (2026-12-03). The gap analysis that
motivated it is in [gap-analysis.md](gap-analysis.md); the threat model in
[threat-model.md](threat-model.md); the standards evaluation in [compliance.md](compliance.md).

## Shape

```
pressjet-pades (new crate, no network, no threads)
├── algorithm   digest and signature algorithms, AlgorithmPolicy
├── key         public keys from SPKI, verification over a digest
├── provider    SigningProvider trait; SoftwareKey (PKCS#8, PKCS#12); CallbackProvider;
│   ├── remote  AWS KMS, Azure Key Vault, Google Cloud KMS over a Transport
│   └── pkcs11  PKCS#11 tokens and HSMs (feature `pkcs11`)
├── cms         SignedData building (PendingCms) and verification (ParsedCms)
├── tsp         RFC 3161 requests, tokens, TimestampAuthority trait
├── revocation  OCSP and CRL checks, RevocationSource trait
├── chain       TrustStore, path building, path validation
├── pdf
│   ├── prepare     incremental signature revisions, DocMDP, FieldMDP, embedding
│   ├── appearance  visible signature appearances
│   ├── dss         Document Security Store
│   ├── inspect     reading signatures back, structural (wrapping) checks
│   ├── diff        what changed after each signature (shadow attacks, MDP)
│   └── fields      the AcroForm field tree
├── sign        PAdES levels: sign, sign_reserving, extend, document time-stamps
├── validate    ETSI EN 319 102-1 shaped validation report
├── evidence    audit trail, completion certificate, signed QR payload
├── transport   Transport trait; HttpTransport (feature `network`) with an allowlist
└── testkit     in-memory PKI, TSA and OCSP responder (feature `testkit`, tests only)

pressjet-engine  sign.rs maps /v1/sign, approvals and envelope certification onto pressjet-pades
pressjet-server  finishes B-T/B-LT/B-LTA after the worker signs; /v1/validate-signatures; /v1/encrypt
pressjet (CLI)   pressjet sign --level, pressjet signatures validate
```

## Decisions

### 1. A separate crate, below the engine

The signature code does not depend on layout, fonts or rendering, and the rendering engine does
not need certificates. A separate crate keeps the cryptographic surface reviewable on its own,
lets an integrator validate signatures without pulling in the layout engine, and keeps its
dependencies (RustCrypto ASN.1 and primitives, `lopdf`) out of crates that do not need them.

### 2. Established libraries for every primitive and every ASN.1 structure

The previous signer built DER by hand (`der.rs`, 125 lines) and parsed certificates with a
six-field reader. Both are gone. Primitives come from RustCrypto (`rsa`, `p256`, `p384`, `p521`,
`ecdsa`, `sha2`), structures from RustCrypto's `der`, `x509-cert`, `cms`, `x509-tsp` and
`x509-ocsp`. The protocol logic that remains ours is the composition: which attributes a PAdES
signature carries, how a path is validated, what a revision may change. `cms`, `x509-tsp` and
`x509-ocsp` are release candidates pinned with `=`; they are the versions that match `der 0.8`,
which `rsa 0.10` already required. Moving to their final releases is a version bump.

### 3. Only B-B needs the key; the rest is keyless augmentation

`sign` produces B-B with optional room for a time-stamp token; `extend` adds the signature
time-stamp (rewriting `/Contents` in place, since unsigned attributes are outside both the CMS
signature and the byte range), the DSS revision and document time-stamps. Consequences:

- The server's signing worker, which receives the private key for one job, stays offline. The
  server process reaches the TSA and responders afterwards.
- B-LTA renewal (a new archival time-stamp before the last one's certificate expires) is the
  same `extend` call, years later, without any key.
- A signature without reserved room still reaches B-T: PAdES accepts a document time-stamp over
  it, and `extend` adds one.

### 4. The network is a trait

`Transport`, `TimestampAuthority` and `RevocationSource` are traits. The core never opens a
socket, so it builds for WebAssembly and runs in sandboxed workers. `HttpTransport` (feature
`network`, `ureq` with rustls) enforces timeouts, a 16 MiB response limit, no redirects and an
optional host allowlist. Validation of untrusted PDFs must use an allowlist, because the
certificates in such a PDF choose the OCSP, CRL and issuer URLs (SSRF).

### 5. Every signature is an incremental revision

`/v1/sign` used to rewrite the whole file and refuse a signed one. It now appends a revision, so
any number of independent signatures can be added; earlier ones stay valid and the original
bytes are preserved, which also makes the original's hash provable. Exceptions, both deliberate:

- A damaged but unsigned input (cross-reference table rebuilt by the parser) is rewritten once
  before signing, so every reader parses the signed file the same way. A damaged signed input is
  refused.
- The envelope's certification (`sign_document`) keeps its single-revision shape, because the
  void flow (`strip_pressjet_certification`) recognises exactly that structure. Only its CMS
  changed.

### 6. Providers sign digests, and every signature is checked

`SigningProvider::sign_digest` receives the digest of the signed attributes. That is the common
denominator of PKCS#11 (`CKM_ECDSA`, `CKM_RSA_PKCS` over a DigestInfo, `CKM_RSA_PKCS_PSS`),
AWS KMS (`MessageType: DIGEST`), Azure Key Vault (`sign` over a digest) and Google Cloud KMS
(`asymmetricSign` with `digest`). After every provider call the signature is verified against the
provider's certificate before it is embedded (`sign_checked`), so a misconfigured key alias, an
HSM fault or a KMS key rotated under the certificate produces an error, not an invalid PDF.

External signing has two levels: `prepare_signature` returns the byte-range digest for a signer
that builds its own CMS (`PreparedPdf::embed`), and `PendingCms` returns the signed-attributes
digest for a signer that only signs (a browser, a phone, a remote service), then assembles the
CMS once the raw signature comes back.

### 7. CMS profile

SignedData v1, one SignerInfo identified by issuer and serial, `id-data` detached content,
signed attributes content-type, message-digest, ESS signing-certificate-v2 (with issuer and
serial) and CMSAlgorithmProtection (RFC 6211). No CMS signing-time (PAdES puts the claimed time in
`/M`). Signature algorithm identifiers name the digest (`sha256WithRSAEncryption`,
`ecdsa-with-SHA384`, RSASSA-PSS with explicit parameters), so the algorithm cannot be swapped
without breaking the signature.

### 8. Algorithm policy in one place

`AlgorithmPolicy` lists allowed digests, schemes, curves and RSA sizes. The default: SHA-256,
SHA-384, SHA-512; RSA PKCS#1 v1.5, RSA-PSS, ECDSA; P-256, P-384, P-521; RSA 2048-8192 bits. SHA-1
and MD5 are recognised only to be refused, in signatures, certificates, OCSP responses and CRLs.
Two narrow exceptions use SHA-1 as an identifier, never as a signature: OCSP CertIDs (responders
commonly answer only SHA-1 CertIDs) and the ESS signing-certificate v1 that RFC 3161 authorities
still emit, accepted for time-stamp tokens only.

### 9. Validation is time-aware

`validate` follows the structure of ETSI EN 319 102-1: each signature ends PASSED, FAILED or
INDETERMINATE with its reasons. Document time-stamps are evaluated newest first; each valid one
becomes the control time for everything it covers. A signer certificate that has expired since
still validates if a time-stamp proves the signature existed while it was valid and embedded
revocation data from that time shows it was not revoked. Revocation evidence is accepted when it
was produced within a grace period (24 h by default) of the time it must cover.

### 10. Modification analysis decides what a later revision may change

Every object of the final file is compared with the revision a signature covers. Changes are
classified as validation data, new signatures, form filling, annotations or other. The allowed
level comes from the certification (P=1: validation data; P=2: form filling; P=3: annotations)
and, for documents without certification, from the policy (form filling by default). FieldMDP
locks make any change to a locked field "other". Redefining page content, resources or any
existing object that is not a form value or an appearance is always "other". This is what
defeats incremental saving and shadow attacks.

## What was left out, and why

- **Signing encrypted PDFs.** An incremental revision of an encrypted file would encrypt the new
  `/Contents`, which must stay in clear. Encrypting is offered as a separate operation on an
  unsigned or freshly signed document; encrypting a signed PDF invalidates its signatures, so
  `/v1/encrypt` refuses signed input.
- **Policy processing (RFC 5280 6.1.3 certificate policies).** Paths are validated without
  policy constraints; no policy OID is required. Deployments that need qualified-certificate
  policies should add an explicit check.
- **Name constraints.** A critical name-constraints extension makes a path fail, rather than be
  half-processed.
- **Delegated OCSP responders without `id-pkix-ocsp-nocheck`.** Their own status is not chased;
  such responses are not accepted as evidence.
- **Adobe-specific `adbe-revocationInfoArchival`.** Not written (PAdES uses the DSS) and not read.
