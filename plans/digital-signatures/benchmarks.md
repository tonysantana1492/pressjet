# Signing and validation benchmarks

Command: `cargo run --release -p pressjet-pades --features testkit --example bench -- 30`
(2026-12-19, 0.1.1, [raw output](../../bench/results/performance-2026-12-19/pades.txt)).

Environment: 12-thread x86-64 host, built with `rust:1.100-slim-trixie` and run on Linux (Rust 1.100,
release profile with thin LTO). The time-stamp authority and OCSP responder are the in-memory
test PKI, so the numbers measure Pressjet's own work and exclude network round trips to a real
TSA or responder (typically 50-500 ms each). Input: a 10-page, 2.7 KB PDF unless stated.
Median of 30 runs; the host was otherwise idle but not isolated, so treat differences under 10 %
as noise.

| Operation | Key | Median | Output bytes |
| --- | --- | ---: | ---: |
| sign B-B | RSA-2048 PKCS#1 v1.5 SHA-256 | 1.91 ms | 10822 |
| sign B-B | RSA-3072 PSS SHA-256 | 4.37 ms | 11540 |
| sign B-B | RSA-4096 PKCS#1 v1.5 SHA-512 | 8.68 ms | 12008 |
| sign B-B | ECDSA P-256 SHA-256 | 0.35 ms | 10029 |
| sign B-B | ECDSA P-384 SHA-384 | 0.81 ms | 10248 |
| sign B-B, 2,000 pages (497 KiB) | ECDSA P-256 SHA-256 | 6.65 ms | 516329 |
| sign B-T (in-memory TSA and OCSP) | ECDSA P-256 SHA-256 | 1.42 ms | 34606 |
| sign B-LT (in-memory TSA and OCSP) | ECDSA P-256 SHA-256 | 5.63 ms | 39686 |
| sign B-LTA (in-memory TSA and OCSP) | ECDSA P-256 SHA-256 | 6.77 ms | 65015 |
| validate B-B (online OCSP, in memory) | ECDSA P-256 SHA-256 | 2.79 ms | — |
| validate B-LTA (offline, DSS) | ECDSA P-256 SHA-256 | 9.50 ms | — |
| throughput, 12 threads | RSA-2048 PKCS#1 v1.5 SHA-256 | 2847 signatures/s | — |
| throughput, 12 threads | ECDSA P-256 SHA-256 | 12263 signatures/s | — |

peak resident memory: 17.4 MiB

Reading the numbers:

- RSA private-key operations dominate RSA signing (blinded, as they should be); ECDSA P-256 is
  about 5.5 times faster than RSA-2048 at the same security level and produces smaller signatures.
- Each signature verifies itself against its certificate before it is embedded, and the key pair
  is checked when a `SoftwareKey` is built; both are included.
- B-T and above reserve 12 KiB for the time-stamp token (24 KiB of hex in the file), which is
  most of the size difference. A token that turns out larger is measured and the signature is
  redone once.
- Large documents cost parsing and hashing: 6.65 ms for the 497 KiB fixture.
- Validation of B-LTA parses every revision it checks (signed revision, final file, revision
  covered by each document time-stamp) and compares objects between them; that is the price of
  the incremental-update and shadow-attack analysis.
