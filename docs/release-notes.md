# Release notes and availability

What each PressJet release contains and which version each package registry carries. Beta 9 is on GitHub Releases, the server image, npm, PyPI, crates.io and the Go module; the [changelog](changelog.md) lists every change.

The latest tagged GitHub release is **v0.1.0-beta.9**. The documentation site builds from
`main`. Pin deployments and SDKs to an artifact version.
[GitHub releases](https://github.com/tonysantana1492/pressjet/releases) · [Workspace manifest](../Cargo.toml) · [Changelog](changelog.md)

| Channel | Availability | Installation or evidence |
| --- | --- | --- |
| GitHub binary and SDK archives, release OCI image | Beta 9 prerelease | [Artifacts](https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.9) · [Install](beta.md) |
| npm `pressjet` | `0.1.0-beta.9` (`latest` tag), with native packages for Linux glibc, Linux musl and macOS | `npm install pressjet@0.1.0-beta.9`. [Registry metadata](https://registry.npmjs.org/pressjet) |
| npm `@pressjet/wasm` | `0.1.0-beta.9` (`latest` tag) | `npm install @pressjet/wasm@0.1.0-beta.9`. [Registry metadata](https://registry.npmjs.org/@pressjet%2fwasm) |
| PyPI | `0.1.0b9` | `python -m pip install pressjet==0.1.0b9`. [Files and provenance](https://pypi.org/project/pressjet/0.1.0b9/) |
| Go | `sdks/go/v0.1.0-beta.9` | [Module proxy metadata](https://proxy.golang.org/github.com/tonysantana1492/pressjet/sdks/go/@v/v0.1.0-beta.9.info) · [Install](beta.md#choose-an-sdk) |
| PHP | Beta 9 ZIP through GitHub Releases | Use the Composer path repository in the [install guide](beta.md#choose-an-sdk). |
| crates.io | `pressjet`, `pressjet-engine`, `pressjet-html` and `pressjet-pades` at `0.1.0-beta.9` | [Rust facade](https://docs.rs/pressjet/0.1.0-beta.9/pressjet/) · [Engine](https://docs.rs/pressjet-engine/0.1.0-beta.9/pressjet_engine/) · [HTML](https://docs.rs/pressjet-html/0.1.0-beta.9/pressjet_html/) · [PAdES](https://docs.rs/pressjet-pades/0.1.0-beta.9/pressjet_pades/) · [Rust guide](guides/rust.md) |
| MCP Registry | `dev.pressjet/pressjet` `0.1.0-beta.9` (latest) | [Registry record](https://registry.modelcontextprotocol.io/v0.1/servers?search=dev.pressjet%2Fpressjet) |
| `main` | Source build | [Rust build](guides/rust.md) · [Deployment](self-hosting.md) · [Capability catalog](capabilities.md) |

## Published release · Beta 9 { #pressjet-beta-9 }

Beta 9 adds HarfRust typography with bidi text and hyphenation, layout inspection, the overlay
API, a versioned template registry with PostgreSQL tenancy, quotas and usage, and the three
signing modes: **PressJet Sign** (sender and signer pages, sequential and parallel stages),
the **Signing API** (agreements stored in your own database) and **PressJet Cloud** (multi-document
envelopes, roles, reminders, embedded signing, webhooks, envelope templates, bulk send, SSO and
qualified signatures). It also adds PAdES B-T, B-LT and B-LTA with validation, AES-256
encryption, AcroForm and redaction tooling, a react-pdf WASM adapter, glibc and static Linux
binaries and macOS binaries. Check the
[capability matrix](capabilities.md) for the interfaces that expose each feature.

The release workflow builds binary, OCI, SDK and WASM artifacts from tags. Registry publishing
and verification have separate workflow inputs. [Release workflow](../.github/workflows/release.yml) ·
[Beta 9 changelog](changelog.md#010-beta9) · [Beta 9 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.9/spec/openapi.yaml)

## Earlier release · Beta 7 { #pressjet-beta-7 }

Beta 7 includes native JSON and print HTML, a WASM SDK with SVG image support, PDF/UA-2 with
PDF/A-4 or PDF/A-4f, Factur-X packaging, PostgreSQL-backed durable render jobs, MCP and basic
PAdES B-B signing. PressJet Sign supported two ordered recipients.
[Beta 7 changelog](changelog.md#010-beta7) · [Beta 7 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/spec/openapi.yaml)
