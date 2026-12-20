#!/usr/bin/env bash
# Prepare the optional Linux asset alongside the regular versioned downloads.
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=target/selective/pressjet
version=$("$binary" --version)
version=${version#pressjet }
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][a-zA-Z0-9.-]+)?$ ]]
if [[ -n ${RELEASE_TAG:-} && $RELEASE_TAG != "v$version" ]]; then
    echo "Experimental build and release tag differ" >&2
    exit 1
fi
if readelf -d "$binary" | grep NEEDED; then
    echo "Expected a static binary" >&2
    exit 1
fi
readelf -h "$binary" | grep 'Advanced Micro Devices X86-64' >/dev/null
name="pressjet-v$version-experimental-reuse-x86_64-linux"
out=${1:-target/selective}
mkdir -p "$out"
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
mkdir "$temp/$name"
cp "$binary" LICENSE.md NOTICE THIRD-PARTY-LICENSES.txt "$temp/$name/"
cp scripts/selective/USAGE.md "$temp/$name/README.md"
cp -R skills "$temp/$name/"
cp -r crates/pressjet-engine/fonts "$temp/$name/fonts"
find "$temp/$name/fonts" -type f ! -name '*.txt' -delete
tar -czf "$out/$name.tar.gz" -C "$temp" "$name"
(cd "$out" && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256")
echo "$out/$name.tar.gz"
