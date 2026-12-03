#!/usr/bin/env bash
# Installs the static (musl) release packages from a local assets directory on Alpine, for the
# machine's architecture: the SDK with pressjet-linux-<arch>-musl from npm tarballs, and the
# musllinux wheel with pip. Each runs `pressjet --version` and renders one document. The containers
# are pinned by digest and have no network.
#
#   scripts/check-sdk-install-musl.sh <tag> <absolute assets directory>
set -euo pipefail
tag=${1:?release tag}
assets=${2:?absolute assets directory}
version=${tag#v}
py_version=${version/-beta./b}
root=$(cd "$(dirname "$0")/.." && pwd)
node_image=node:24.22.1-alpine@sha256:06d7adf3e0ef61a13f1d28682726366f97a15aa1888c934d3ecec86c33918b53
python_image=python:3.14.4-alpine@sha256:dd4d2bd5b53d9b25a51da13addf2be586beebd5387e289e798e4083d94ca837a
case $(uname -m) in
  x86_64) npm_arch=x64 ;;
  aarch64) npm_arch=arm64 ;;
  *) echo "no static release package for $(uname -m)" >&2; exit 1 ;;
esac

run() {
  docker run --rm --network none --user "$(id -u):$(id -g)" -e HOME=/tmp -w /tmp \
    -e VERSION="$version" -e PY_VERSION="$py_version" -e NPM_ARCH="$npm_arch" \
    -v "$assets:/assets:ro" -v "$root/spec/fixtures:/fixtures:ro" "$@"
}

# npm refuses pressjet-linux-<arch> here (its libc is glibc); the SDK must find the -musl package.
run "$node_image" sh -euc '
  mkdir app && cd app && npm init -y > /dev/null
  npm install --offline --no-audit --no-fund --cache /tmp/cache \
    "/assets/pressjet-$VERSION.tgz" "/assets/pressjet-linux-$NPM_ARCH-musl-$VERSION.tgz"
  node --input-type=module -e "
    import { packagedBinary } from \"pressjet/local\";
    const binary = await packagedBinary();
    if (!binary?.includes(\"/pressjet-linux-$NPM_ARCH-musl/\")) throw new Error(\"SDK chose \" + binary);"
  test "$(./node_modules/.bin/pressjet --version)" = "pressjet $VERSION"
  ./node_modules/.bin/pressjet render /fixtures/invoice.document.json -o /tmp/npm.pdf --quiet
  test "$(head -c 5 /tmp/npm.pdf)" = %PDF-
  echo "npm on Alpine: pressjet-linux-$NPM_ARCH-musl $VERSION renders"'

run "$python_image" sh -euc '
  python -m venv /tmp/venv
  /tmp/venv/bin/pip install --quiet --no-cache-dir --no-index --only-binary=:all: --find-links /assets \
    "pressjet==$PY_VERSION"
  grep -q "^Tag: py3-none-musllinux_1_2_" /tmp/venv/lib/python3*/site-packages/pressjet-*.dist-info/WHEEL
  test "$(/tmp/venv/bin/pressjet --version)" = "pressjet $VERSION"
  /tmp/venv/bin/pressjet render /fixtures/invoice.document.json -o /tmp/pip.pdf --quiet
  test "$(head -c 5 /tmp/pip.pdf)" = %PDF-
  echo "pip on Alpine: musllinux wheel $PY_VERSION renders"'
