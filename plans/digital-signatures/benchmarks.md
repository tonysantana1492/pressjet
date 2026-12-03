# Signing and validation benchmarks

Command: `cargo run --release -p pressjet-pades --features testkit --example bench -- 30`
(2026-12-03, branch `feat/signature-infrastructure`).

Environment: 12-thread x86-64 host, inside the `pressjet-dev:1.100` container (Rust 1.100,
release profile with thin LTO). The time-stamp authority and OCSP responder are the in-memory
test PKI, so the numbers measure Pressjet's own work and exclude network round trips to a real
TSA or responder (typically 50-500 ms each). Input: a 10-page, 2.7 KB PDF unless stated.
Median of 30 runs; the host was otherwise idle but not isolated, so treat differences under 10 %
as noise.

| Operation | Key | Median | Output bytes |
| --- | --- | ---: | ---: |
| sign B-B | RSA-2048 PKCS#1 v1.5 SHA-256 | 5.32 ms | 10 829 |
| sign B-B | RSA-3072 PSS SHA-256 | 12.31 ms | 11 549 |
| sign B-B | RSA-4096 PKCS#1 v1.5 SHA-512 | 25.85 ms | 12 017 |
| sign B-B | ECDSA P-256 SHA-256 | 0.87 ms | 10 036 |
| sign B-B | ECDSA P-384 SHA-384 | 2.19 ms | 10 259 |
| sign B-B, 2,000 pages (497 KiB) | ECDSA P-256 SHA-256 | 15.96 ms | 516 336 |
| sign B-T | ECDSA P-256 SHA-256 | 3.22 ms | 34 613 |
| sign B-LT | ECDSA P-256 SHA-256 | 14.01 ms | 39 684 |
| sign B-LTA | ECDSA P-256 SHA-256 | 14.14 ms | 65 013 |
| validate B-B (OCSP from the in-memory responder) | ECDSA P-256 SHA-256 | 5.51 ms | — |
| validate B-LTA (offline, from the DSS) | ECDSA P-256 SHA-256 | 19.26 ms | — |
| throughput, 12 threads, independent documents | RSA-2048 PKCS#1 v1.5 SHA-256 | 1 848 signatures/s | — |
| throughput, 12 threads, independent documents | ECDSA P-256 SHA-256 | 6 490 signatures/s | — |

Peak resident memory of the whole benchmark process: 8.4 MiB for the small document, 16.3 MiB
with the 2,000-page one.

Reading the numbers:

- RSA private-key operations dominate RSA signing (blinded, as they should be); ECDSA P-256 is
  six times faster than RSA-2048 at the same security level and produces smaller signatures.
- Each signature verifies itself against its certificate before it is embedded, and the key pair
  is checked when a `SoftwareKey` is built; both are included.
- B-T and above reserve 12 KiB for the time-stamp token (24 KiB of hex in the file), which is
  most of the size difference. A token that turns out larger is measured and the signature is
  redone once.
- Large documents cost parsing and hashing: about 16 ms for 500 KB, linear in size.
- Validation of B-LTA parses every revision it checks (signed revision, final file, revision
  covered by each document time-stamp) and compares objects between them; that is the price of
  the incremental-update and shadow-attack analysis.
