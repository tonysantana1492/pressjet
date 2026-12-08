# Contributing

Thank you for helping. PressJet is a small codebase with a strict contract; these notes keep it that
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

`scripts/build-binary.sh` builds the static musl binary (`--gnu`: the glibc 2.28 build that
releases ship by default) and `scripts/test-server.sh` runs it with a test key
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
[Contributor License Agreement](CLA.md) once. Until you do, the `CLA signed` check stays red and
its run summary shows the sentence to post as a comment on the pull request. You keep the copyright in your work and give the
maintainer a broad license to it, including the right to relicense it, so the project can change
or add licenses later without tracking down every contributor.

Your contribution is published under the license of the part of the repository it touches, as the
table in [docs/licensing.md](docs/licensing.md) assigns it: FSL-1.1-ALv2 for the engine and services, with Apache-2.0 components identified in that table.

## Website and benchmark explorer

The deployable static site is in `web/`. Serve it over HTTP. The browser playground loads the same Rust engine as the binary, compiled for WASI, in a dedicated worker when a visitor requests a PDF. The measurements in the charts are archived data. The live renderer reports its timing separately. AI drafting uses the browser's on-device Prompt API where available, with three ready-made examples for other browsers.

To prepare the site locally with Rust 1.100, Node 22+ and pnpm:

```sh
rustup target add wasm32-wasip1
cargo build --release --locked --target wasm32-wasip1 -p pressjet-wasm --lib
(cd sdks/typescript && pnpm install --frozen-lockfile && pnpm build)
scripts/build-site-runtime.sh
python3 scripts/check-site.py
node tools/site/check-render.mjs
python3 -m http.server 8000 --bind 127.0.0.1 --directory web
```

The site build copies the published benchmark CSV from `bench/results/`. When selecting a new dataset in `scripts/build-site-runtime.sh`, review the homepage figures and accompanying copy. The Pages workflow checks local links, data parity and 1/200-page renders before deploying main.

## Documentation site

Public documentation lives in `docs/` as Markdown. Update `mkdocs.yml` when adding a page to
the navigation. Keep Markdown links relative so the docs also work on GitHub.

```sh
python -m pip install -r tools/docs/requirements.txt
python3 scripts/check-docs.py
python -m mkdocs build --strict --site-dir web/docs
python3 scripts/check-site.py
```

When a capability moves or ships, update `docs/capabilities.json` and run
`python3 scripts/check-docs.py --write` to regenerate its table. Use
`python3 scripts/check-docs.py --binary target/release/pressjet` to run the CLI examples.
See [documentation validation](docs/documentation-audit.md#prevent-documentation-drift)
for evidence links and release-channel checks.

The Website workflow publishes [the documentation](https://pressjet.dev/docs/) from `main`.
PRs and release branches build a downloadable `docs-preview` artifact. Serve the extracted
artifact with `python3 -m http.server` to review the candidate guides.

## Creating a release

Use the draft release PR checklist to track the next version. Record landed changes under
`Unreleased` in `CHANGELOG.md`. Set the workspace and SDK versions together, move the changelog
entries into the new version section, and run `python3 scripts/check-docs.py --write` to update
the package READMEs for the version being built. CI checks the SDK versions against `Cargo.toml`.
Run `python3 scripts/check-release.py` with the intended tag, then merge the tested release commit.

`Cargo.toml` describes the source being built. [`release.json`](release.json) identifies the release
people can install. Keep the public manifest on the available version while packages are being
built and published. After verifying the GitHub release, packages and OCI image, update
`release.json` with the new version, OCI digest and the Helm chart's own version. Then run:

```sh
python3 scripts/check-docs.py --write
python3 scripts/check-docs.py
```

Commit the manifest and generated changes together. This updates the public install examples,
default CLI and plugin pins, homepage badge, current changelog link, capability matrix, and
deployment manifests. It carries forward the previous release's published interfaces unless
there is an explicit entry for the new release. Keep historical claims and pinned benchmark
evidence intact. The website workflow checks for stale public references before deployment.

Pushing the matching version tag builds the Linux (glibc and musl) and macOS binaries for both architectures, the SDK archives and Rust crates, the Go submodule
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
publisher for `pressjet-pades`, `pressjet-engine`, `pressjet-html` and `pressjet` on crates.io. The
release job checks the archive hashes before publishing and tests a registry installation on both
Linux architectures. Use `verify_crates` to repeat the installation check separately.

crates.io lets a crate have a trusted publisher only once it exists, so a crate's first version
is published with a token instead. Before the first release that includes a new crate:

1. On crates.io, create an API token with only the `publish-new` scope, limited to that crate's
   name, and a short expiry.
2. Save it as the `CRATES_IO_BOOTSTRAP_TOKEN` secret of the `crates-io` environment.
3. Run the release. The job refuses to start publishing when a new crate has no token, publishes
   the new crates first with it, and the rest through OIDC.
4. Add the trusted publisher on the new crate's settings page, then delete the secret and revoke
   the token.

To verify the OIDC exchange by itself, dispatch the workflow from `main` with
`verify_crates_oidc`. This mode takes no tag and does not publish any packages.

```sh
gh workflow run release.yml --ref main -f verify_crates_oidc=true
```
