# Signing and validation benchmarks

Command: `cargo run --release -p pressjet-pades --features testkit --example bench -- 30`
(2026-12-20, 0.2.1, [raw output](../../bench/results/adaptive-0.2.1/pades.txt)).

Environment: 12-thread x86-64 host, built with `rust:1.100-slim-trixie` and run on Linux (Rust 1.100,
release profile with thin LTO). The time-stamp authority and OCSP responder are the in-memory
test PKI, so the numbers measure Pressjet's own work and exclude network round trips to a real
TSA or responder (typically 50-500 ms each). Input: a 10-page, 2.7 KB PDF unless stated.
Median of 30 runs; the host was shared, so treat differences under 10 %
as noise.

| Operation | Key | Median | Output bytes |
| --- | --- | ---: | ---: |
| sign B-B | RSA-2048 PKCS#1 v1.5 SHA-256 | 1.66 ms | 10820 |
| sign B-B | RSA-3072 PSS SHA-256 | 3.74 ms | 11542 |
| sign B-B | RSA-4096 PKCS#1 v1.5 SHA-512 | 7.55 ms | 12006 |
| sign B-B | ECDSA P-256 SHA-256 | 0.30 ms | 10029 |
| sign B-B | ECDSA P-384 SHA-384 | 0.71 ms | 10252 |
| sign B-B, 2,000 pages (497 KiB) | ECDSA P-256 SHA-256 | 8.32 ms | 516329 |
| sign B-T (in-memory TSA and OCSP) | ECDSA P-256 SHA-256 | 1.19 ms | 34606 |
| sign B-LT (in-memory TSA and OCSP) | ECDSA P-256 SHA-256 | 4.89 ms | 39685 |
| sign B-LTA (in-memory TSA and OCSP) | ECDSA P-256 SHA-256 | 5.92 ms | 65018 |
| validate B-B (online OCSP, in memory) | ECDSA P-256 SHA-256 | 2.61 ms | — |
| validate B-LTA (offline, DSS) | ECDSA P-256 SHA-256 | 9.65 ms | — |
| throughput, 12 threads | RSA-2048 PKCS#1 v1.5 SHA-256 | 1847 signatures/s | — |
| throughput, 12 threads | ECDSA P-256 SHA-256 | 9841 signatures/s | — |

peak resident memory: 17.5 MiB

Reading the numbers:

- RSA private-key operations dominate RSA signing (blinded, as they should be); ECDSA P-256 is
  about 5.5 times faster than RSA-2048 at the same security level and produces smaller signatures.
- Each signature verifies itself against its certificate before it is embedded, and the key pair
  is checked when a `SoftwareKey` is built; both are included.
- B-T and above reserve 12 KiB for the time-stamp token (24 KiB of hex in the file), which is
  most of the size difference. A token that turns out larger is measured and the signature is
  redone once.
- Large documents cost parsing and hashing: 8.32 ms for the 497 KiB fixture.
- Validation of B-LTA parses every revision it checks (signed revision, final file, revision
  covered by each document time-stamp) and compares objects between them; that is the price of
  the incremental-update and shadow-attack analysis.
