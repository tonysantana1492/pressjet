# Standards evaluation

This is an engineering evaluation of what `pressjet-pades` implements against each standard and
how it was checked. It is not a conformity assessment or certification: no accredited body has
assessed Pressjet, and nothing here claims legal compliance with eIDAS, ESIGN or UETA.

## How it was checked

| Validator | Version | What it confirmed |
| --- | --- | --- |
| pyHanko (`validate_pdf_signature`, `validate_pdf_timestamp`) | 0.38.2 | Integrity, CMS signature, trust path, coverage, modification level and DocMDP for B-B (RSA PKCS#1 v1.5, RSA-PSS, ECDSA P-384), B-T, certified, visible and two-signer PDFs. |
| pyHanko, revocation hard-fail with the PDF's DSS only | 0.38.2 | B-LT and a two-signer B-LT document validate with no network access. |
| pyHanko `ades_lta_validation` (ETSI EN 319 102-1, 5.6.3), offline | 0.38.2 | B-LTA reaches `AdESPassed.OK`. |
| poppler `pdfsig` (NSS) | Debian trixie | Every CMS signature verifies, including RSA-PSS and P-384; the chain is trusted when NSS can finish its own online revocation check. pdfsig does not verify ETSI.RFC3161 document time-stamps. |
| Pressjet's own validator | this branch | 13 end-to-end tests plus unit tests: every algorithm, every level, multi-signature, certification levels, field locks, external signing, revoked, expired, untrusted and wrong-usage certificates, in-place tampering, `/ByteRange` manipulation, garbage `/Contents`, content replacement and annotation overlay after signing. |

The fixtures are produced by `cargo run -p pressjet-pades --features testkit --example interop`
and checked by `scripts/check-pades-interop.py` (CI job "PAdES interoperability").

**Adobe Acrobat Reader was not tested**: it does not run in this Linux environment. To check by
hand, open the fixtures in Acrobat after adding `root.pem` as a trusted certificate
(Preferences → Signatures → Identities & Trusted Certificates → Import, then trust it for
signatures and certified documents). Acrobat will also try the test PKI's OCSP and CRL URLs,
which do not resolve; `nss-trust.pdf` has none.

## ISO 32000-2 (PDF 2.0)

| Clause | Status |
| --- | --- |
| 12.8.1 Signature fields, `/ByteRange`, `/Contents` | Implemented. One hole per signature; byte range covers the whole file except the hole. |
| 12.8.2.2 DocMDP (P=1, 2, 3) | Implemented, written and enforced in validation. |
| 12.8.2.4 FieldMDP (`All`, `Include`, `Exclude`), `/Lock` | Implemented, written and enforced in validation. |
| 12.8.3.3 CAdES signatures (`ETSI.CAdES.detached`) | Implemented. `adbe.pkcs7.detached` is read but not written. |
| 12.8.4.3 DSS, VRI | Implemented. VRI keys are the SHA-1 of the `/Contents` string, as Adobe and pyHanko compute them. |
| 12.8.5 Document time-stamps (`ETSI.RFC3161`) | Implemented. |
| 7.6.4 Standard security handler, AES-256 (V5, R6) | Implemented for encryption through `lopdf`; signing encrypted files is not supported. |
| 12.7.4.5 Signature field appearances | Implemented (text appearance, or an imported PDF page). |
| `/SV` seed values | Not enforced. A seed value that demands a specific filter or certificate is ignored. |

## ETSI EN 319 142-1 (PAdES baseline)

| Requirement | Status |
| --- | --- |
| B-B: CAdES detached, signing-certificate-v2, no CMS signing-time, `/M` present | Implemented. |
| B-T: signature time-stamp, or a document time-stamp covering the signature | Both implemented. |
| B-LT: DSS with certificates and revocation data for the signer and time-stamp paths | Implemented; written in an incremental revision. |
| B-LTA: document time-stamp over the DSS; renewal | Implemented; `extend(.., B-LTA)` renews. |
| commitment-type-indication, signature-policy-identifier, signer-attributes-v2 | Not written (optional in the baseline). |
| content-time-stamp | Not written (optional). |

## ETSI EN 319 102-1 (validation)

The validator follows its structure (PASSED / FAILED / INDETERMINATE with reasons, proof of
existence from time-stamps, past validation with embedded revocation data), with simplifications
listed in [architecture.md](architecture.md): no certificate policy processing, no name
constraints, no chasing of delegated OCSP responders without `ocsp-nocheck`, and a fixed
freshness rule (evidence produced within a grace period of the control time). Sub-indications are
reported as text, not as the standard's codes.

## RFC 5280 (X.509 path validation)

Implemented: path building with signature verification, validity at the control time, basic
constraints and path length, key usage for CAs, CRL issuers and signers, extended key usage for
time-stamping and OCSP signing, rejection of unknown critical extensions, CRL signature, issuer,
critical extensions and serial lookup. Not implemented: certificate policies, policy mappings and
constraints (accepted but not processed), name constraints (refused when critical), delta and
indirect CRLs (refused), CRL distribution point scoping.

## RFC 3161 and RFC 5816 (time-stamps)

Implemented: requests with a random nonce and `certReq`, response status, nonce, imprint and
digest checks, token signature, ESS signing-certificate v1 or v2 (RFC 5816), and a TSA path whose
leaf has a critical extended key usage of time stamping only.

## RFC 6960 (OCSP)

Implemented: requests with a SHA-1 CertID, basic responses signed by the issuer or a delegated
responder issued by it with `id-kp-OCSPSigning`, signature algorithm policy, CertID matching
(SHA-1 or SHA-2), good, revoked and unknown statuses, `thisUpdate` and `nextUpdate`. Nonces are
not sent (most responders cache responses and ignore them).

## RFC 5652, RFC 5035, RFC 6211 (CMS)

Implemented as described in [architecture.md](architecture.md), decision 7.

## eIDAS, ESIGN, UETA

Pressjet provides technical building blocks that such workflows use: advanced signatures bound to
a certificate, qualified-capable signatures when the key lives in a QSCD (an HSM through PKCS#11
or a qualified remote signing service), time-stamps from a qualified TSA, long-term validation
material, tamper-evident audit trails, consent records and completion certificates. Whether a
deployment meets any of these laws depends on identity proofing, the certificate's issuer and
qualification, the signing device, consent capture and record retention, which are outside this
component and have not been assessed.
