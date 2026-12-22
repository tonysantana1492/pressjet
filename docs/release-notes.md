# Release notes and availability

Release highlights and the version available from each installation channel. The
[changelog](changelog.md) lists every change.

The documentation site builds from `main`. GitHub release archives and package registry
updates ship separately. Pin deployments and SDKs to an artifact version.
[GitHub releases](https://github.com/tonysantana1492/pressjet/releases) · [Workspace manifest](../Cargo.toml) · [Changelog](changelog.md)

| Channel | Availability | Installation or evidence |
| --- | --- | --- |
| GitHub binary and SDK archives, skill ZIP and release OCI image | 0.2.4 | [Release assets](https://github.com/tonysantana1492/pressjet/releases/tag/v0.2.4) · [Install](beta.md) |
| npm `pressjet` | `0.2.4` (`latest` tag), with native packages for Linux glibc, Linux musl and macOS | `npm install pressjet@0.2.4`. [Registry metadata](https://registry.npmjs.org/pressjet) |
| npm `@pressjet/wasm` | `0.2.4` (`latest` tag) | `npm install @pressjet/wasm@0.2.4`. [Registry metadata](https://registry.npmjs.org/@pressjet%2fwasm) |
| Browser and editor `@pressjet/wasm-browser` | 0.2.4 npm archive on GitHub Releases | [Install with npm](guides/browser.md#one-install-for-react-and-vite) · [Download the archive](https://github.com/tonysantana1492/pressjet/releases/download/v0.2.4/pressjet-wasm-browser-0.2.4.tgz) |
| PyPI | `0.2.4` | `python -m pip install pressjet==0.2.4`. [Files and provenance](https://pypi.org/project/pressjet/0.2.4/) |
| Go | `sdks/go/v0.2.4` | [Module proxy metadata](https://proxy.golang.org/github.com/tonysantana1492/pressjet/sdks/go/@v/v0.2.4.info) · [Install](beta.md#choose-an-sdk) |
| PHP | 0.2.4 ZIP through GitHub Releases | Use the Composer path repository in the [install guide](beta.md#choose-an-sdk). |
| crates.io | `pressjet`, `pressjet-engine`, `pressjet-html` and `pressjet-pades` at `0.2.4` | [Rust facade](https://docs.rs/pressjet/0.2.4/pressjet/) · [Engine](https://docs.rs/pressjet-engine/0.2.4/pressjet_engine/) · [HTML](https://docs.rs/pressjet-html/0.2.4/pressjet_html/) · [PAdES](https://docs.rs/pressjet-pades/0.2.4/pressjet_pades/) · [Rust guide](guides/rust.md) |
| MCP Registry | `dev.pressjet/pressjet` | [Registry record](https://registry.modelcontextprotocol.io/v0.1/servers?search=dev.pressjet%2Fpressjet) |
| `main` | Source build | [Rust build](guides/rust.md) · [Deployment](self-hosting.md) · [Capability catalog](capabilities.md) |

## 0.2.4

[Install the browser printer and editor](guides/browser.md#one-install-for-react-and-vite)
with one npm command. The release archive includes the assets needed to
generate PDFs from HTML or React and to edit existing documents.
The modular archive is 8,853,799 bytes. The full `@pressjet/wasm` archive
is 8,351,054 bytes. These are npm installation downloads. The browser
requests individual assets as features are used in the modular build.
Applications that already use `@pressjet/wasm` can keep their imports.

The HTML renderer improves automatic table widths, cell painting, preserved
tabs and text extraction when several character sequences share a glyph.
It respects embedding restrictions on fonts that require the full program.
The server bounds concurrent asset downloads and releases idle workers
on Linux. See [HTML printing](html.md), [font handling](typography.md)
and [server configuration](self-hosting.md).

## 0.2.3

PressJet now defaults to `smart` pagination. Headings and standalone labels
stay with the start of their descriptions when space permits. Short
paragraphs tend to stay together, and a completed table can end before
a separate signature block.

For browser-style breaks, send `"pagination": "chromium"` to both
`/v1/check` and `/v1/html`, or pass `--pagination chromium` to `render`,
`check` or `inspect`. Both modes use the native engine. See
[Choosing a pagination mode](html.md#choosing-a-pagination-mode) and
[compare page breaks on the same input](guides/pagination.md#compare-html-page-breaks).

[Radio buttons and checkboxes](html.md#printing-form-controls) retain their
proportions in rectangular boxes in static and fillable PDFs. Collapsed
tables ignore table padding, and fixed columns account for cell borders.

The HTML renderer skips unused font faces, checks embedding permissions on
selected fonts and reuses remote connections within a document. Linked
stylesheets can skip unused images and fonts. Linux glibc workers release
memory after large requests. See the [full changelog](changelog.md).

## 0.2.2

Native `/v1/html` now prints form values as page content by default.
Send `"forms": "fillable"` to keep interactive PDF fields. Duplicate names
in fillable forms get a suffix and a warning.

The [HTML guide](html.md) covers browser print settings, improved pagination,
web fonts, missing images and the compatibility report. Remote loading stays
off by default. To use it, configure `PRESSJET_FETCH_ALLOW` and send
`"fetch": true` with a secret key. For reusable assets, use `/v1/assets`.

## 0.2.1

Standard server binaries and Docker images now use adaptive rendering by default.
For direct native requests under 8192 bytes, each worker can reuse compressed
streams and font subsets within the same cache scope. The reuse budget is
64 KiB per worker. Larger or spooled requests clear the retained entries.

To disable reuse, set `PRESSJET_RENDER_MODE=legacy` and restart the server.
When upgrading from the optional 0.2.0 archive, remove
`PRESSJET_EXPERIMENTAL_REUSE` to use the new default. See
[server configuration](guides/server-configuration.md) for mode precedence.

## 0.2.0

Static glibc workers now return unused memory after large or spooled jobs.
Standard installations keep the existing rendering behavior.

To test reuse of compressed streams and font subsets, download the experimental
Linux x86-64 archive and set `PRESSJET_EXPERIMENTAL_REUSE=true`. Reuse is off by
default. See [server configuration](guides/server-configuration.md) for the request
size and memory limits and the [changelog](changelog.md#020) for the full list of changes.

## Beta 12 { #pressjet-beta-12 }

Print HTML can take running headings from chapter titles, put footnotes on the citing page,
and update links and printed page references when content moves. Named pages, running elements,
scoped counters, endnotes and caption indexes support longer manuals and reports.

Edit the field guide or open your own HTML in the [paged-media Playground](https://pressjet.dev/playground/?example=paged-media).
The [HTML guide](html.md) documents the CSS and the [Beta 12 changelog](changelog.md#010-beta12) lists the release changes.

## Earlier release · Beta 11 { #pressjet-beta-11 }

Use one `pressjet-pdf` skill to turn local data into verified reports. Save a recipe
for your next close. CSV, TSV and JSONL use Python's standard library. Add packages
for Excel, Parquet or statistical tests when needed. The CLI runs on Linux and macOS.
On Windows use WSL 2. See [local analytics](agents/README.md#compare-sales-from-a-local-file).

Use [durable render jobs](durable-jobs.md) to enqueue a native document with
`POST /v1/generate/jobs`. Upgrade all workers before using the route. Reports can run
locally with the CLI, or operators can schedule them and expose approved reports via MCP.
See the [Beta 11 changelog](changelog.md#010-beta11).

## Earlier release · Beta 10 { #pressjet-beta-10 }

Beta 10 fixes PAdES B-LT and B-LTA signing with DigiCert and other time-stamp authorities that
need a configured trust anchor. Set `PRESSJET_TRUST_ANCHORS` to the PEM bundle for the signer and
TSA chains. Set `PRESSJET_LOG_FAILURES=true` to record a completion failure's cause and request ID.
See [PDF signatures](pdf-signatures.md).

The server now preserves `413` and overload responses during bounded uploads. HTTP/1.1 clients can
use `Expect: 100-continue` to get a refusal before sending a large body. This release also updates
`serde_json` to address RUSTSEC-2026-0649 and RUSTSEC-2026-0650.
See the [Beta 10 changelog](changelog.md#010-beta10) and [HTTP error guide](errors.md).

## Earlier release · Beta 9 { #pressjet-beta-9 }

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
