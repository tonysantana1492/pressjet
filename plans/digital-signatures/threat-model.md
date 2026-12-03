# Digital signatures: threat model

Scope: `pressjet-pades`, the engine's signing operations, and the server routes that sign,
validate and encrypt. Out of scope: identity verification of signers, authentication of API
callers (see `SECURITY.md`), and the envelope workflow's own state machine, which has its own
tests.

## Assets

1. Signing keys: software keys (PKCS#12/PKCS#8), PKCS#11 objects, cloud KMS keys.
2. The integrity of signed documents and of the evidence that proves it (CMS, time-stamps, DSS).
3. Validation verdicts that integrators act on.
4. The network position of the server (it can reach TSAs, responders and KMS endpoints).

## Adversaries

- A: an untrusted PDF author who submits documents to sign or to validate.
- B: a party who receives a signed PDF and modifies it before passing it on.
- C: a network attacker between the server and a TSA, responder or KMS.
- D: someone who can read logs, crash dumps or swapped memory of the server host.

## Threats and mitigations

| # | Threat | Adversary | Mitigation | Residual risk |
| --- | --- | --- | --- | --- |
| T1 | Content changed after signing, in place | B | The digest covers every byte outside `/Contents`; any change fails integrity. | None known. |
| T2 | Incremental saving attack: a later revision redefines signed objects | B | `pdf::diff` compares every object with the signed revision; redefining existing content, resources or structure is `Other` and fails the signature. | The classification is ours; an exotic but harmless update may be flagged (false positive), never the reverse by design. |
| T3 | Shadow attacks (hide, replace, hide-and-replace) prepared before signing and triggered after | A+B | Same comparison; only form values, appearances of existing fields and annotations are tolerated, each up to the certification level. Annotations exceed the default for uncertified documents. | A form field prepared to change appearance under P=2 can still change what is shown, as the specification allows; certify with P=1 when nothing may change. |
| T4 | Signature wrapping (USF, SWA): `/ByteRange` or `/Contents` moved, duplicated or pointed at other bytes | B | `pdf::inspect` requires one hole starting at offset 0, exactly this dictionary's hex `/Contents`, ending a revision at `%%EOF`, and the same dictionary in the signed revision. | None known. |
| T5 | Certificate substitution: CMS verified with a different certificate than the one signed | B | ESS signing-certificate-v2 (hash plus issuer and serial) is required and checked against the certificate that verifies. | v1 (SHA-1 hash) accepted for time-stamp tokens only, where the token's signature still uses the policy's digest. |
| T6 | Algorithm substitution or downgrade | B | Algorithm identifiers name the digest; CMSAlgorithmProtection is written and checked when present; the policy refuses SHA-1, MD5, small RSA keys and unknown curves everywhere. | Validators of other vendors may accept weaker algorithms in our output's chain; we only emit strong ones. |
| T7 | Forged intermediate with the right name | B | Path building verifies each candidate's signature before choosing it; key identifiers must agree. | None known. |
| T8 | Revoked or expired signer accepted | B | Revocation is required by default; evidence must be signed by the issuer or a delegated responder with `ocsp-nocheck`, be about this certificate, and be fresh for the control time. Expiry is checked at the proof-of-existence time only when a valid time-stamp provides it. | Revocation data produced up to 24 h before the control time is accepted (configurable). |
| T9 | Time-stamp forgery or replay | B, C | Token signature, imprint and (on request) nonce are checked; the TSA certificate must carry a critical time-stamping-only EKU and validate to a trust anchor. | A compromised TSA key can back-date; mitigated only by trusting accredited TSAs and LTA renewal. |
| T10 | SSRF through certificate URLs during validation | A | The core never fetches; servers validate offline by default; `HttpTransport` takes an exact-host allowlist, refuses redirects and credentials in URLs, caps responses at 16 MiB and times out. | An operator who configures an open transport for untrusted documents re-opens SSRF. |
| T11 | Resource exhaustion through hostile PDFs or ASN.1 | A | Workers run with memory and CPU limits; `/Contents` is capped at 512 KiB; path depth 10; form walk 20 000 fields and depth 32; reachability walks 200 000 objects; imported appearances 4 096 objects; fuzz targets over the parsers. | `lopdf` parses the whole document; a large but legal PDF costs time proportional to its size. |
| T12 | Private key disclosure through logs or serialization | D | Providers expose no key material; `SoftwareKey`'s `Debug` prints subject and algorithm only; errors never include key bytes, passphrases, tokens or URLs with query strings; the server zeroizes the PKCS#12 and passphrase buffers and sends the key to a worker per job. | See T13. |
| T13 | Key material left in memory | D | RustCrypto key types wipe themselves on drop; PKCS#8 is held in `Zeroizing` buffers while parsed; RSA signing is blinded. | `p12-keystore` does not wipe its own decrypted buffers; the allocator may have copied secrets during growth; no `mlock`, so pages may be swapped. Use an HSM or KMS provider when this matters. |
| T14 | Side channels on signing | D | RSA private operations use blinding with the OS RNG; ECDSA uses RFC 6979 nonces from `ecdsa` (constant-time scalar arithmetic in RustCrypto). | RustCrypto `rsa` is not formally verified constant-time (see RUSTSEC-2023-0071, Marvin, which concerns decryption); use an HSM for high-assurance keys. |
| T15 | Misconfigured HSM or KMS key signs with a key that does not match the certificate | operator error | Every provider signature is verified against the certificate before embedding. | None. |
| T16 | Downgrade from encrypted to clear when signing | A | Encrypted inputs, including empty-password ones lopdf decrypts silently, are refused for signing. | — |
| T17 | Weak document encryption | A | `/v1/encrypt` writes AES-256 (V5, R6) only; RC4 and AES-128 are never produced. | Password strength is the caller's; the operation refuses empty owner passwords. |
| T18 | Dependency vulnerabilities | — | `cargo deny` (RustSec advisories, licenses, bans, sources) in CI, clean with every feature on this branch; release candidates pinned exactly. | Release-candidate crates have had less review than final releases. |

## Assumptions

- Trust anchors are configured by the deployment and are not taken from the document.
- The server's clock is correct within the 5-minute skew the validator tolerates.
- Time-stamp authorities and OCSP responders configured by the operator are trusted for what they
  sign.
- Legal effect (eIDAS, ESIGN, UETA) depends on identity proofing, consent capture and the
  certificate's qualification, which are outside this component.
