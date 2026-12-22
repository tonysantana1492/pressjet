---
description: "Install PressJet 0.2.4: one-command installer, Docker image, npm, PyPI, crates.io and Go packages, and Linux and macOS binaries."
---

# Install PressJet 0.2.4

Install PressJet with one command, run the Docker image, add an SDK from npm, PyPI, crates.io, the Go module proxy or Composer, or download the Linux and macOS binaries.

[Download v0.2.4](https://github.com/tonysantana1492/pressjet/releases/tag/v0.2.4) · [Benchmarks](https://pressjet.dev/benchmarks/) · [Blog](https://pressjet.dev/blog/)

The GitHub release distributes the Linux x86-64 and ARM64 executables as a glibc build (the default, glibc 2.28 or later) and a static musl build (Alpine and older glibc), the macOS Apple silicon and Intel executables, the Node renderer packages for each of them, the TypeScript/JavaScript SDK, CLI wheels for glibc, musl and macOS, a universal Python SDK wheel and a source archive, Go and PHP SDK archives, the template gallery, and the WebAssembly SDK. The HTTP document format stays at version 1. Keep the binary, SDK and optional HTML worker on matching versions.
For registry availability, see [release availability](release-notes.md).

## Install with one command

```sh
curl -fsSL https://pressjet.dev/install.sh | sh
```

The installer downloads the `pressjet` binary for Linux or macOS, checks its SHA-256 against the
release, links it into `~/.local/bin` without `sudo`, and adds the MCP server and the
`pressjet-pdf` skill to Claude Code, Codex and Cursor when they are installed. Set
`PRESSJET_VERSION` to pick a release, `PRESSJET_BIN_DIR` to choose the folder, or
`PRESSJET_NO_AGENTS=1` to skip the agent setup.

Download the [standalone pressjet-pdf skill ZIP](https://github.com/tonysantana1492/pressjet/releases/download/v0.2.4/pressjet-pdf-skill-v0.2.4.zip)
to install it in an existing agent workspace. See [skill setup](agents/README.md#install-a-project-skill)
for the project install command and optional report dependencies.

On Windows, run the installer inside a Linux distribution such as Ubuntu under
[WSL 2](https://learn.microsoft.com/en-us/windows/wsl/install). See the
[skill platform and Python requirements](agents/README.md#platform-and-python-requirements).

| Package | Install |
| --- | --- |
| Server image | `docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY ghcr.io/tonysantana1492/pressjet:0.2.4` |
| TypeScript and JavaScript | `npm install pressjet@0.2.4` |
| WebAssembly renderer | `npm install @pressjet/wasm@0.2.4` |
| Python | `python -m pip install pressjet==0.2.4` |
| Go | `go get github.com/tonysantana1492/pressjet/sdks/go@v0.2.4` |
| Rust | `cargo add pressjet@0.2.4` |
| PHP | Composer path repository from the release ZIP; see [Choose an SDK](#choose-an-sdk) |

The sections below install from the GitHub release by hand.

## Print your first PDF

From a Linux shell with GitHub CLI, run (this is the glibc build; Alpine and glibc older than 2.28 need the static build, below):

```sh
tag=v0.2.4
name="pressjet-$tag-$(uname -m)-unknown-linux-gnu"
gh release download "$tag" -R tonysantana1492/pressjet \
  -p "$name.tar.gz" -p "$name.tar.gz.sha256"
sha256sum -c "$name.tar.gz.sha256"
tar xzf "$name.tar.gz"
printf '%s\n' '{"type":"document","properties":{},"children":[{"type":"page","properties":{"size":"A4"},"children":[{"type":"text","properties":{},"children":["My first Pressjet PDF"]}]}]}' > hello.json
"./$name/pressjet" --version
"./$name/pressjet" render hello.json -o hello.pdf
```

For the static build, use `-unknown-linux-musl` in place of `-unknown-linux-gnu` in the name. On macOS, use `pressjet-$tag-aarch64-apple-darwin` (Apple silicon) or `pressjet-$tag-x86_64-apple-darwin` (Intel) and `shasum -a 256 -c` for the check.

The same executable can run as a service. Set a secret key of at least 32 characters, then run `"./$name/pressjet" serve`. The native OCI image is `ghcr.io/tonysantana1492/pressjet:0.2.4`. Bind it to loopback for local testing:

```sh
export PRESSJET_API_KEY="$(openssl rand -hex 32)"
docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY \
  ghcr.io/tonysantana1492/pressjet:0.2.4
```

For an offline or registry-free installation, download the two matching `*-image-v0.2.4-amd64.tar.gz` (or `arm64`) release assets and run `docker load -i FILE.tar.gz` for each. They load under the same versioned image names.

## Render a template with JSON data

Use the native CLI to validate a v1 template and render a paginated invoice. Run these commands from the repository root with the installed CLI on your path. [Template gallery](examples/index.md)

```sh
cd docs/agents/examples
pressjet template check invoice.template.json invoice.data.json &&
  pressjet template render invoice.template.json invoice.data.json invoice.pdf
```

## Print existing HTML

0.2.4 compiles print HTML natively from the CLI and API. Save a print-ready file as `invoice.html`
and run `pressjet check invoice.html` and `pressjet render invoice.html -o invoice.pdf`. Over HTTP,
send `{"version":1,"html":"<h1>Invoice</h1>"}` to `POST /v1/html`. The optional HTML worker serves
requests that set `"engine": "reference"`. [Self-hosting guide](self-hosting.md#print-existing-html)

0.2.4 includes MCP over stdio and Streamable HTTP. [Connect an MCP client](agents/README.md#connect-an-mcp-client-over-stdio)

## Choose an SDK

**Node.js 22+ / TypeScript.** Install the SDK from npm. npm picks the native package for your
platform: `pressjet-linux-<arch>` is the glibc build, `pressjet-linux-<arch>-musl` the static one
and `pressjet-darwin-<arch>` the macOS one.

```sh
npm install pressjet@0.2.4
./node_modules/.bin/pressjet --version
printf '%s\n' '{"pages":[{"label":"First dispatch"}]}' > data.json
./node_modules/.bin/pressjet-template render dispatch-slips data.json dispatch.pdf
```

If your platform package is still being processed by npm, download the matching
[release executable](#print-your-first-pdf) and set `PRESSJET_BINARY` to its path.

**Python 3.11+.** Install the wheel in your virtual environment. On Linux x86-64 and ARM64 and on
macOS, the platform wheel installs the SDK and the `pressjet` command: `manylinux_2_28` for glibc,
`musllinux_1_2` for the static build and `macosx_12_0` for macOS. The universal wheel contains the
HTTP SDK. All are on GitHub Releases.

```sh
release=https://github.com/tonysantana1492/pressjet/releases/download/v0.2.4
arch=$(uname -m)
python -m pip install "$release/pressjet-0.2.4-py3-none-manylinux_2_28_$arch.whl"
pressjet --version
```

For Alpine or a glibc older than 2.28, install `pressjet-0.2.4-py3-none-musllinux_1_2_$arch.whl`. On macOS, install `pressjet-0.2.4-py3-none-macosx_12_0_arm64.whl` or `pressjet-0.2.4-py3-none-macosx_12_0_x86_64.whl`.

**Go 1.26+.** Use the module tag from your Go project.

```sh
go get github.com/tonysantana1492/pressjet/sdks/go@v0.2.4
```

To install the SDK from the GitHub archive, run these commands in your Go module:

```sh
gh release download v0.2.4 -R tonysantana1492/pressjet -p pressjet-go-v0.2.4.zip
mkdir -p packages/pressjet-go
unzip -q pressjet-go-v0.2.4.zip -d packages/pressjet-go
go mod edit -require=github.com/tonysantana1492/pressjet/sdks/go@v0.2.4 \
  -replace=github.com/tonysantana1492/pressjet/sdks/go=./packages/pressjet-go
```

**PHP 8.3+.** With Composer and ext-curl, use the release archive as a local path repository. Set the explicit package version because the extracted directory has no Git tags.

```sh
gh release download v0.2.4 -R tonysantana1492/pressjet -p pressjet-php-v0.2.4.zip
mkdir -p packages/pressjet
unzip -q pressjet-php-v0.2.4.zip -d packages/pressjet
composer config repositories.pressjet '{"type":"path","url":"packages/pressjet","options":{"versions":{"pressjet/pressjet":"0.2.4"}}}'
composer require pressjet/pressjet:0.2.4
```

The release includes `SHA256SUMS` for the binaries and server SDK archives. Download it alongside your chosen files and run `sha256sum --ignore-missing -c SHA256SUMS`. Each SDK guide includes working examples for the authenticated HTTP API. [TypeScript](../sdks/typescript/README.md) · [Python](../sdks/python/README.md) · [Go](../sdks/go/README.md) · [PHP](../sdks/php/README.md)

## Render in the browser or on an edge worker

For React and Vite, install the modular printer and editor from the
[release archive](https://github.com/tonysantana1492/pressjet/releases/download/v0.2.4/pressjet-wasm-browser-0.2.4.tgz). Choose this package to load code and fonts
on demand. See the [browser guide](guides/browser.md#one-install-for-react-and-vite).

```sh
npm install https://github.com/tonysantana1492/pressjet/releases/download/v0.2.4/pressjet-wasm-browser-0.2.4.tgz
```

For a single engine file or an edge worker, install the full WebAssembly SDK from npm.

```sh
npm install @pressjet/wasm@0.2.4
```

The package includes adapters for React, Preact, Vue and Svelte. The [WebAssembly guide](../sdks/wasm/README.md) covers loading the engine in a browser or an edge worker.

## Evaluate PressJet

Use a representative document, check extracted text and page breaks, and measure a complete export. The December 20 service comparison uses 21 warm sequential requests per configuration on one logical CPU, with eight rendering paths across seven deployments. Agent token costs and local CLI memory use have their own measurements. [Performance and raw observations](performance.md) · [Agent results](../reports/pdf-agent-benchmark.md)

Report issues with the version, input format, expected output and a synthetic reproduction. [Issue tracker](https://github.com/tonysantana1492/pressjet/issues)
