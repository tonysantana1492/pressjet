#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || ( $# == 3 && "$3" != --publish ) ]]; then
  echo 'Usage: scripts/package-rust-sdk.sh VERSION OUTPUT [--publish]' >&2
  exit 2
fi
version=$1
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$ ]]; then
  echo 'Provide a Cargo version such as 0.1.0-beta.8.' >&2
  exit 2
fi

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
commit=$(git -C "$root" rev-parse HEAD)
mkdir -p "$2"
output=$(cd "$2" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# Use the committed sources and keep the server and workspace private.
git -C "$root" archive "$commit" Cargo.toml Cargo.lock LICENSE.md README.md crates | tar -x -C "$stage"
cd "$stage"
previous=$(sed -n 's/^version = "\([0-9A-Za-z.-]*\)"$/\1/p' Cargo.toml)
test -n "$previous"
sed -i -e "s/^version = \"$previous\"$/version = \"$version\"/" \
  -e "/^pressjet-\(engine\|html\) = /s/version = \"$previous\"/version = \"$version\"/" Cargo.toml
crates=(pressjet-engine pressjet-html pressjet)
for package in "${crates[@]}"; do
  sed -i 's/^publish\.workspace = true$/publish = ["crates-io"]/' "crates/$package/Cargo.toml"
done

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$stage/target}"
# Keep external dependencies locked when the official release version is supplied.
cargo update --workspace
cargo package --workspace --exclude pressjet-server --locked
for package in "${crates[@]}"; do
  cp "$CARGO_TARGET_DIR/package/$package-$version.crate" "$output/"
done
printf '%s\n' "$commit" > "$output/SOURCE_COMMIT"
(cd "$output" && sha256sum "${crates[@]/%/-$version.crate}" > SHA256SUMS)

if [[ ${3-} == --publish ]]; then
  cargo publish --workspace --exclude pressjet-server --locked
fi
