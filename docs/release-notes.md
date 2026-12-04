# Release notes and availability

Availability was checked on December 4, 2026. The latest tagged GitHub prerelease is
**v0.1.0-beta.7** at `5ea22ac`. The audited upstream `main` is `8f5f887`; its workspace
version is **0.1.0-beta.9** and it has no corresponding GitHub tag. The documentation site builds
from `main` and includes development features. Pin deployments and SDKs to an artifact version.
[GitHub releases](https://github.com/tonysantana1492/pressjet/releases) · [Workspace manifest](../Cargo.toml) · [Changelog](../CHANGELOG.md)

| Channel | Latest observed availability | Installation or evidence |
| --- | --- | --- |
| GitHub binary and SDK archives, release OCI image | Beta 7 prerelease | [Artifacts](https://github.com/tonysantana1492/pressjet/releases/tag/v0.1.0-beta.7) · [Install](beta.md) |
| npm `pressjet` | `beta` points to Beta 7; `latest` points to Beta 2 | Use `npm install pressjet@0.1.0-beta.7`. [Registry metadata](https://registry.npmjs.org/pressjet) |
| npm `@pressjet/wasm` | Beta 7 at both `beta` and `latest` | Use `npm install @pressjet/wasm@0.1.0-beta.7`. [Registry metadata](https://registry.npmjs.org/@pressjet%2fwasm) |
| PyPI | `0.1.0b7` | `python -m pip install pressjet==0.1.0b7`. [Files and provenance](https://pypi.org/project/pressjet/0.1.0b7/) |
| Go | `sdks/go/v0.1.0-beta.7` | [Module proxy metadata](https://proxy.golang.org/github.com/tonysantana1492/pressjet/sdks/go/@v/v0.1.0-beta.7.info) · [Install](beta.md#choose-an-sdk) |
| PHP | Beta 7 ZIP through GitHub Releases | Use the Composer path repository in the [install guide](beta.md#choose-an-sdk). |
| crates.io | `pressjet`, `pressjet-engine`, `pressjet-html` at Beta 8 | [Rust facade](https://docs.rs/pressjet/0.1.0-beta.8/pressjet/) · [Engine](https://docs.rs/pressjet-engine/0.1.0-beta.8/pressjet_engine/) · [HTML](https://docs.rs/pressjet-html/0.1.0-beta.8/pressjet_html/) |
| MCP Registry | `dev.pressjet/pressjet` Beta 7 | [Registry record](https://registry.modelcontextprotocol.io/v0.1/servers?search=dev.pressjet%2Fpressjet) |
| `main` | Beta 9 development, source build | [Rust build](guides/rust.md) · [Deployment](self-hosting.md) · [Capability catalog](capabilities.md) |

## Development · 0.1.0-beta.9

Branch features include HarfRust typography, programmatic layout inspection, overlays, storage-neutral
signing, ordered signing with up to 32 participants, advanced PAdES and AES-256 encryption, a
react-pdf WASM adapter, form and redaction tooling, and worker memory and queue changes. Check the
[capability matrix](capabilities.md) for the interfaces that expose each feature.

The release workflow builds binary, OCI, SDK and WASM artifacts from tags. Registry publishing
and verification have separate workflow inputs. The crates.io Beta 8 publication does not imply
that a matching server image or WASM package exists. The standalone `pressjet-pades` crate is
available from the development workspace. Release branches and deployment previews
are development evidence. [Release workflow](../.github/workflows/release.yml)

## Published release · Beta 7 { #pressjet-beta-7 }

Beta 7 includes native JSON and print HTML, a WASM SDK with SVG image support, PDF/UA-2 with
PDF/A-4 or PDF/A-4f, Factur-X packaging, PostgreSQL-backed durable render jobs, MCP and basic
PAdES B-B signing. Its signing pilot supports two ordered recipients.
[Beta 7 changelog](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/CHANGELOG.md) · [Beta 7 OpenAPI contract](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.7/spec/openapi.yaml)
