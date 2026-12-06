# Release notes and availability

The latest tagged GitHub release is **v0.1.0-beta.9**. The documentation site builds from
`main`. Pin deployments and SDKs to an artifact version.
[GitHub releases](https://github.com/tonysantana1492/pressjet/releases) · [Workspace manifest](../Cargo.toml) · [Changelog](../CHANGELOG.md)

| Channel | Availability | Installation or evidence |
| --- | --- | --- |
| GitHub binary and SDK archives, release OCI image | Beta 9 prerelease | [Artifacts](https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.9) · [Install](beta.md) |
| npm `pressjet` | Beta 7 on npm (`beta` tag); Beta 9 as release tarballs | Beta 9: the tarballs in the [install guide](beta.md#choose-an-sdk). [Registry metadata](https://registry.npmjs.org/pressjet) |
| npm `@pressjet/wasm` | Beta 7 on npm; Beta 9 as a release tarball | Beta 9: `pressjet-wasm-0.1.0-beta.9.tgz` in the [install guide](beta.md#choose-an-sdk). [Registry metadata](https://registry.npmjs.org/@pressjet%2fwasm) |
| PyPI | `0.1.0b9` | `python -m pip install pressjet==0.1.0b9`. [Files and provenance](https://pypi.org/project/pressjet/0.1.0b9/) |
| Go | `sdks/go/v0.1.0-beta.9` | [Module proxy metadata](https://proxy.golang.org/github.com/tonysantana1492/pressjet/sdks/go/@v/v0.1.0-beta.9.info) · [Install](beta.md#choose-an-sdk) |
| PHP | Beta 9 ZIP through GitHub Releases | Use the Composer path repository in the [install guide](beta.md#choose-an-sdk). |
| crates.io | `pressjet`, `pressjet-engine`, `pressjet-html` at Beta 8; Beta 9 `.crate` files on the GitHub release | [Rust facade](https://docs.rs/pressjet/0.1.0-beta.8/pressjet/) · [Engine](https://docs.rs/pressjet-engine/0.1.0-beta.8/pressjet_engine/) · [HTML](https://docs.rs/pressjet-html/0.1.0-beta.8/pressjet_html/) · Beta 9 from its tag: [Rust guide](guides/rust.md) |
| MCP Registry | `dev.pressjet/pressjet` Beta 7 | [Registry record](https://registry.modelcontextprotocol.io/v0.1/servers?search=dev.pressjet%2Fpressjet) |
| `main` | Source build | [Rust build](guides/rust.md) · [Deployment](self-hosting.md) · [Capability catalog](capabilities.md) |

## Published release · Beta 9 { #pressjet-beta-9 }

Beta 9 adds HarfRust typography, programmatic layout inspection, overlays, storage-neutral
signing, ordered signing with up to 32 participants, advanced PAdES and AES-256 encryption, a
react-pdf WASM adapter, form and redaction tooling, and worker memory and queue changes. It also
adds glibc and static Linux binaries and macOS binaries. Check the
[capability matrix](capabilities.md) for the interfaces that expose each feature.

The release workflow builds binary, OCI, SDK and WASM artifacts from tags. Registry publishing
and verification have separate workflow inputs. [Release workflow](../.github/workflows/release.yml) ·
[Beta 9 changelog](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.9/CHANGELOG.md) · [Beta 9 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.9/spec/openapi.yaml)

## Earlier release · Beta 7 { #pressjet-beta-7 }

Beta 7 includes native JSON and print HTML, a WASM SDK with SVG image support, PDF/UA-2 with
PDF/A-4 or PDF/A-4f, Factur-X packaging, PostgreSQL-backed durable render jobs, MCP and basic
PAdES B-B signing. Its signing pilot supports two ordered recipients.
[Beta 7 changelog](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/CHANGELOG.md) · [Beta 7 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/spec/openapi.yaml)
