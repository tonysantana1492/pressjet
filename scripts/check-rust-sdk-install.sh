#!/usr/bin/env bash
set -euo pipefail

version=${1-}
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$ ]]; then
  echo 'Provide the published Cargo version.' >&2
  exit 2
fi

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
project=$(mktemp -d)
trap 'rm -rf "$project"' EXIT
mkdir "$project/src"
cp "$root/crates/pressjet/examples/in-memory.rs" "$project/src/main.rs"
cat > "$project/Cargo.toml" <<EOF
[package]
name = "pressjet-registry-smoke"
version = "0.0.0"
edition = "2024"
publish = false

[dependencies]
pressjet = "=$version"
pressjet-engine = "=$version"
pressjet-html = "=$version"
pressjet-pades = "=$version"
serde_json = "1"
EOF

cd "$project"
for attempt in {1..12}; do
  if cargo generate-lockfile > registry.log 2>&1; then
    break
  fi
  if (( attempt == 12 )); then
    cat registry.log >&2
    exit 1
  fi
  sleep 5
done
cargo run --locked -- "$project/pdfs"
for output in intake redacted; do
  test "$(head -c 5 "$project/pdfs/$output.pdf")" = '%PDF-'
done
echo "Installed and exercised the three crates at $version."
