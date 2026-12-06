# pressjet-pades

The PDF signature core of [PressJet](https://github.com/tonysantana1492/pressjet): PAdES B-B,
B-T, B-LT and B-LTA signing (ETSI EN 319 142-1), validation shaped after ETSI EN 319 102-1, and
pluggable signing providers. Pure computation by default: no network, no threads, no files.

```rust
use pressjet_pades::{sign, validate, AlgorithmPolicy, Level, Services, SignatureOptions,
    SoftwareKey, TrustStore, ValidationPolicy};

let key = SoftwareKey::from_pkcs12(&archive, &passphrase)?;
let options = SignatureOptions { name: Some("Ada".into()), ..Default::default() };
let signed = sign(&pdf, &options, Level::BB, &key, Services::default(), &AlgorithmPolicy::default())?;

let policy = ValidationPolicy::new(TrustStore::from_bytes(&root_pem)?);
let report = validate(&signed, &policy, None)?;
assert!(report.valid);
```

| Feature | Adds |
| --- | --- |
| `network` | `transport::HttpTransport`: timeouts, size limit, no redirects, a host allowlist. |
| `pkcs11` | `provider::pkcs11::Pkcs11Key` for HSMs and tokens. |
| `testkit` | An in-memory PKI, TSA and OCSP responder for tests. Never for production. |

Levels above B-B take a `TimestampAuthority` and a `RevocationSource` in `Services`; `extend`
adds them to an existing signature without its key. See the
[user guide](https://pressjet.dev/docs/pdf-signatures/), the
[architecture](https://github.com/tonysantana1492/pressjet/blob/main/plans/digital-signatures/architecture.md) and the
[threat model](https://github.com/tonysantana1492/pressjet/blob/main/plans/digital-signatures/threat-model.md).

Benchmarks: `cargo run --release -p pressjet-pades --features testkit --example bench`.
Fuzzing (nightly and a C++ compiler): `cd crates/pressjet-pades/fuzz && cargo +nightly fuzz run signatures`.
Targets: `signatures` (whole PDFs through inspection and validation), `cms` (CMS, time-stamp tokens,
certificates), `revocation` (OCSP responses and CRLs). Seeding `corpus/signatures` with the interop
fixtures reaches deeper paths faster.
