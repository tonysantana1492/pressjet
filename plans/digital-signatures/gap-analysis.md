# Digital signature infrastructure: gap analysis

Baseline: `origin/main` at `a8a506f` (v0.1.0-beta.9), audited on 2026-12-03. Each requirement is
classified as **implemented**, **partial**, **missing** or **insecure**. The status after this
work is in the last column; [architecture.md](architecture.md) explains how it was built and
[compliance.md](compliance.md) how it was checked.

Not done in this change: Adobe Acrobat was not tested; the cloud KMS providers were tested
against stand-ins, not the real services; the WebAssembly builds (WASI and browser) are
compile-checked, not run. The Python, TypeScript, Go and PHP SDKs expose every new option and
route; the Python SDK was also run end to end against a server built from this branch.

## What existed

| Module | What it does |
| --- | --- |
| `pressjet-engine/src/sign.rs` | One PAdES B-B signature per PDF: rewrites the whole file, reserves 16 KiB, builds a CMS SignedData by hand (SHA-256, RSA PKCS#1 v1.5, content-type, message-digest, signing-certificate-v2), optional DocMDP P=1 certification. `ApprovalChain` adds up to eight incremental approvals into pre-declared empty fields. |
| `pressjet-engine/src/der.rs` | A hand-written DER writer and reader (lengths up to 4 bytes). |
| `pressjet-engine/src/pdf_signature.rs` | Detects signature evidence so rewriting operations (merge, stamp, forms, redaction) refuse signed PDFs. |
| `pressjet-engine/src/verification.rs` | Ed25519-signed per-page QR verification codes with key scopes; `/v1/verify`. |
| `pressjet-engine/src/envelope/*` | The multi-signer workflow: HMAC-sealed envelope state, SHA-256 hash-chained events, consent receipts, original and final PDF hashes, CMS-signed evidence JSON (`sign_evidence`). |
| `scripts/verify_signing_agreement.py` | Independent verification of the sealed PDF and evidence with OpenSSL. |
| CI `pdf-readers` job | pdfsig (NSS), pyHanko 0.38.2, pypdf, PyMuPDF and pdfium open signed output. |

No Rust code validated a signature, a certificate chain or a revocation status. Nothing talked to a
time-stamp authority, an OCSP responder or a CRL distribution point.

## Classification

### 1. Cryptographic standards

| Requirement | Before | Finding | After |
| --- | --- | --- | --- |
| PAdES B-B (ETSI EN 319 142-1) | partial | Correct attributes, but the first signature rewrites the whole file and only one algorithm pair exists. | implemented |
| PAdES B-T | missing | No signature time-stamp token. | implemented |
| PAdES B-LT | missing | No DSS dictionary. | implemented |
| PAdES B-LTA | missing | No document time-stamp. | implemented |
| CMS/PKCS#7 detached | partial | Hand-built DER, SHA-256 + RSA only, no CMSAlgorithmProtection. | implemented with RustCrypto `cms`/`der` |
| X.509 | partial | A 6-field hand parser; no extensions, validity or signature checks. | implemented with `x509-cert` |
| PKCS#12 | implemented | `p12-keystore`, RSA keys only. | implemented, RSA and EC keys |
| RSA-2048/3072/4096 | **insecure** | Any RSA size is accepted, including 1024-bit keys. | implemented, < 2048 refused |
| RSA-PSS | missing | | implemented |
| ECDSA | missing | | implemented (P-256, P-384, P-521) |
| SHA-256/384/512 | partial | SHA-256 only. | implemented |
| Algorithm agility, deprecated rejection | missing | Algorithms are constants. | implemented (`AlgorithmPolicy`) |

### 2. Time stamps and certificate validation

| Requirement | Before | After |
| --- | --- | --- |
| RFC 3161 TSA client | missing | implemented (request, response, token verification, nonce and imprint checks) |
| OCSP | missing | implemented (request, response signature, responder authorization, freshness) |
| CRL | missing | implemented (signature, issuer, freshness, serial lookup) |
| Chain validation, trust stores | missing | implemented (path building, signatures, validity, basic constraints, key usage, EKU for TSA/OCSP) |
| DSS | missing (only recognised as a refusal reason) | implemented (`/DSS` with `/Certs`, `/OCSPs`, `/CRLs`, `/VRI`) |
| LTV and archival time-stamps | missing | implemented (B-LT, B-LTA, repeated LTA renewal) |

### 3. Key management

| Requirement | Before | After |
| --- | --- | --- |
| Pluggable signing providers | missing (`Identity` is PKCS#8 bytes) | implemented (`SigningProvider` trait) |
| AWS KMS, Azure Key Vault, Google Cloud KMS | missing | implemented as REST adapters over a caller-provided transport and credential source; exercised against mock services only |
| PKCS#11 HSMs | missing | implemented behind the `pkcs11` feature (`cryptoki`); tested against SoftHSM2 |
| External and remote signing | missing | implemented (`prepare` → digest → `embed`) |
| Keys kept out of logs and serialized data | partial | `Identity.key` is a public `Vec<u8>`; no `Debug`, but nothing wipes it. | key material lives in `Zeroizing` buffers, providers redact `Debug` |
| Zeroization | **insecure** | Private key bytes stay in freed memory and are re-parsed on every signature. | implemented (`zeroize`), see limits in the threat model |

### 4. PDF signature capabilities

| Requirement | Before | After |
| --- | --- | --- |
| Invisible signatures | implemented | implemented |
| Visible signatures | missing (stamps are painted into page content, not a widget appearance) | implemented (appearance stream, caller-supplied or built-in) |
| Multiple independent signatures | partial (pre-declared approval fields only; `sign_pdf` refuses a signed PDF) | implemented |
| Incremental updates | partial (`ApprovalChain` only) | implemented for every signature, DSS and time-stamp |
| DocMDP | partial (P=1 only) | implemented (P=1, 2, 3) |
| FieldMDP | missing | implemented (`All`, `Include`, `Exclude` locks) |
| Certification and locking | partial | implemented |
| Signature preparation and external embedding | missing | implemented |
| Unauthorized modification detection | missing in Rust | implemented (revision diff against the MDP rules) |

### 5. Encryption and security

| Requirement | Before | After |
| --- | --- | --- |
| AES-256 PDF encryption | missing (encrypted inputs are refused) | implemented (V5/R6 via `lopdf`) |
| Password-based protection | missing | implemented (user/owner passwords, permissions) |
| Signature wrapping, shadow attacks, certificate substitution | not applicable (no validator) | implemented checks, see the threat model |
| Audited cryptographic libraries | partial (RustCrypto primitives, hand-written ASN.1) | RustCrypto for every primitive and for ASN.1 |

### 6. Electronic signature evidence

| Requirement | Before | After |
| --- | --- | --- |
| Tamper-evident audit trail | implemented (envelope event chain) | implemented, plus a generic `AuditTrail` primitive |
| Document integrity hashes | implemented | implemented |
| Signer identity and consent metadata | implemented (envelope receipts) | implemented |
| Trusted signing time-stamps | partial (server clock) | implemented (RFC 3161 on signatures and evidence) |
| Verifiable completion certificates | partial (CMS-signed evidence JSON) | implemented (`CompletionCertificate`, CMS + optional time-stamp) |
| Signed QR verification | implemented (Ed25519 codes) | implemented, plus `evidence::qr_payload` signed by any provider |
| Evidence export and independent verification | implemented (OpenSSL script) | implemented; sealed completion certificates verify with `openssl cms -verify`; `pressjet signatures validate` |

### 7. Interoperability

| Requirement | Before | After |
| --- | --- | --- |
| Adobe Acrobat Reader | not verified | not verified in this environment (no Acrobat on Linux); manual check documented |
| Independent validators | B-B via pdfsig and pyHanko in CI | B-B to B-LTA via pyHanko (including offline AdES LTA) and pdfsig, OpenSSL for sealed evidence |
| ISO 32000-2, ETSI PAdES, RFC 5280, RFC 3161 | not evaluated | evaluated in [compliance.md](compliance.md) |

### 8. Performance and architecture

| Requirement | Before | After |
| --- | --- | --- |
| Rust-native, browserless | implemented | implemented; the network stays outside the core |
| Modular providers | missing | implemented |
| WebAssembly | engine builds for `wasm32-wasip1` | `pressjet-pades` builds for `wasm32-wasip1` and, with the Web Crypto random source, `wasm32-unknown-unknown` (both in CI, compile-only) |
| Benchmarks | none for signing | `crates/pressjet-pades/examples/bench.rs`; results in [benchmarks.md](benchmarks.md) |

### 9. Testing

| Requirement | Before | After |
| --- | --- | --- |
| Integration and regression tests | B-B unit tests | full PKI matrix, multi-signature, tampering, attacks, cloud key stand-ins, SoftHSM2, server routes including B-T through an HTTP TSA |
| Cryptographic test vectors | none | FIPS 180-4 digest vectors, the AWS SigV4 `get-vanilla` vector, RFC 8017 DigestInfo prefixes, algorithm identifier round trips; signatures are checked by independent validators rather than fixed-key vectors |
| Fuzzing | none | cargo-fuzz targets in `crates/pressjet-pades/fuzz` (signatures, CMS and tokens, OCSP and CRL), run for 2 minutes each on this branch, plus deterministic mutation tests in the stable suite |
| Expired, revoked, malformed, untrusted certificates | none | covered |
| Dependency scanning, threat model | cargo-deny in CI, no threat model | cargo-deny with every feature (RustSec advisories, licenses, bans, sources): clean; [threat-model.md](threat-model.md) |
