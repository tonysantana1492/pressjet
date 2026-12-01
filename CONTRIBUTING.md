# Contributing

Thank you for helping. Pressjet is a small codebase with a strict contract; these notes keep it that
way.

## Ground rules

- **The specification leads.** A change to what documents or requests may contain starts in
  `spec/` (JSON Schema, OpenAPI), then the engine, then every SDK, in the same pull request.
- **Deterministic and closed.** The same request must give the same bytes. Nothing may be fetched
  or read from disk while rendering. Every new property is validated against a closed set with
  bounds.
- **No silent behavior changes.** A change that alters output for existing documents needs a note
  in `CHANGELOG.md`.
- **Tests with the change.** Bug fixes come with a test that fails without the fix.

## Working on the engine and server

You need Docker, or Rust 1.100+.

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Without a local Rust toolchain:

```bash
docker run --rm -v "$PWD":/app -w /app rust:1.100-slim-trixie cargo test --workspace
```

`scripts/build-binary.sh` builds a static binary and `scripts/test-server.sh` runs it with a test key
and the test signing certificate, for the SDK integration tests.

## Working on an SDK

Read [docs/sdk-design.md](docs/sdk-design.md); every SDK follows it. Each SDK's README lists its
commands. Integration tests run when `PRESSJET_TEST_URL` and `PRESSJET_TEST_API_KEY` are set:

```bash
scripts/test-server.sh 18080 &
export PRESSJET_TEST_URL=http://127.0.0.1:18080 PRESSJET_TEST_API_KEY=pj_sk_test_0123456789abcdef0123456789abcdef
```

## Pull requests

- One topic per pull request, with a description of the problem and how you checked the fix.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org):
  `fix(engine): keep rows whole across page breaks`.
- CI must pass: formatting, lints, tests for the engine, server and all SDKs, and `cargo deny`.

## License of contributions

Before your first pull request can be merged, you sign the
[Contributor License Agreement](CLA.md) once. A bot comments on the pull request with the sentence
to post; the check stays red until you do. You keep the copyright in your work and give the
maintainer a broad license to it, including the right to relicense it, so the project can change
or add licenses later without tracking down every contributor.

Your contribution is published under the license of the part of the repository it touches, as the
table in [docs/licensing.md](docs/licensing.md) assigns it: FSL-1.1-ALv2 for `crates/` and
`services/`, Apache-2.0 for the other folders.

## Website and benchmark explorer

The deployable static site is in `web/`. Serve it over HTTP. The browser playground loads the same Rust engine as the binary, compiled for WASI, in a dedicated worker when a visitor requests a PDF. The measurements in the charts are archived data. The live renderer reports its timing separately. AI drafting uses the browser's on-device Prompt API where available, with three ready-made examples for other browsers.

To prepare the site locally with Rust 1.100, Node 22+ and pnpm:

```sh
rustup target add wasm32-wasip1
cargo build --release --locked --target wasm32-wasip1 -p pressjet-engine --example browser-sdk
(cd sdks/typescript && pnpm install --frozen-lockfile && pnpm build)
scripts/build-site-runtime.sh
python3 scripts/check-site.py
node tools/site/check-render.mjs
python3 -m http.server 8000 --bind 127.0.0.1 --directory web
```

When the benchmark changes, update `web/assets/native-html-rows-summary.csv` from the audited benchmark summary, then review the four homepage figures and accompanying copy. The Pages workflow checks local links, data parity and 1/200-page renders before deploying main.

## Documentation site

Public documentation lives in `docs/` as Markdown. Update `mkdocs.yml` when adding a page to
the navigation. Keep Markdown links relative so the docs also work on GitHub.

```sh
python -m pip install -r tools/docs/requirements.txt
python -m mkdocs serve
python -m mkdocs build --strict
```

The Website workflow builds the same Markdown for the product site's `/docs/` path. The
custom domain uses a separate Pages deployment because GitHub Pages assigns one domain per site.

## Creating a release

Use the draft release PR checklist to track the changes planned for the next version. Record
landed changes under `Unreleased` in `CHANGELOG.md`. Before merging the release PR, set the
workspace and SDK versions together, move the changelog entries into the new version section,
and update the installation links and release notes. For a beta, use a SemVer version such as
`0.1.0-beta.1` and the corresponding Python version `0.1.0b1`. Run
`python3 scripts/check-release.py v0.1.0-beta.1` with the intended tag, then merge the tested
release commit.

Pushing the matching version tag builds both Linux binaries, the SDK archives and Rust crates, the Go submodule
tag and both multi-platform images. GitHub release downloads work independently of registry
credentials. Beta tags create a GitHub prerelease and versioned container tags. The release
checks clean npm and pip installs from the release archives on both Linux architectures.

The npm, PyPI and crates.io jobs use OpenID Connect (OIDC) trusted publishers. After the GitHub release
is created, the release workflow queues WASM publication on `main`. To retry WASM publication
for an existing release, dispatch `release.yml` on `main` with its tag and `publish_wasm`
enabled. Use `publish_npm` for the Node SDK and native packages or `publish_pypi` for the
Python SDK. The PHP mirror uses the optional `SPLIT_TOKEN` secret.

Use `publish_crates` on `main` to publish the Rust packages of an existing GitHub release.
Configure the `crates-io` environment, repository and `release.yml` workflow as a trusted
publisher for `pressjet-engine`, `pressjet-html` and `pressjet` on crates.io. The release job
checks the archive hashes before publishing and tests a registry installation on both Linux
architectures. Use `verify_crates` to repeat the installation check separately.

For the first `0.1.0-beta.8` Rust release, dispatch `release.yml` on `release/beta-8` with
`tag=v0.1.0-beta.8` and `bootstrap_crates` enabled to verify and archive the packages. Also
enable `publish_crates` to upload that version using the `CARGO_REGISTRY_TOKEN` secret in the
`crates-io` environment. Once all three crates are registered, configure their trusted
publishers and remove the bootstrap token.
