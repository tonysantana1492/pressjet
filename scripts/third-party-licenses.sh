#!/bin/sh
# Writes the license texts of every Rust crate compiled into the shipped binaries:
# THIRD-PARTY-LICENSES.txt for the pressjet binary and image, and
# services/html/THIRD-PARTY-LICENSES.txt for the HTML reference service's native module.
# With --check, fails when either file is out of date. Needs cargo-about 0.8
# (cargo install cargo-about --locked --version 0.8.4).
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
mode=${1:-write}
status=0

generate() {
  manifest=$1
  output=$2
  fresh=$(mktemp)
  cargo about generate --config "$root/about.toml" --manifest-path "$manifest" --fail \
    "$root/about.hbs" --output-file "$fresh"
  if [ "$manifest" = "$root/crates/pressjet-server/Cargo.toml" ]; then
    printf '\n%s\n\n' 'Vendored PDF417 codeword patterns (https://github.com/Sofiman/pdf417)' >> "$fresh"
    cat "$root/LICENSES/pdf417-MIT.txt" >> "$fresh"
  fi
  # Some upstream license files use CRLF; the repository stores LF.
  tr -d '\r' < "$fresh" > "$fresh.lf" && mv "$fresh.lf" "$fresh"

  if [ "$mode" = --check ]; then
    if ! cmp -s "$fresh" "$output"; then
      echo "$output is out of date; run scripts/third-party-licenses.sh" >&2
      status=1
    fi
    rm "$fresh"
  else
    mv "$fresh" "$output"
    chmod 644 "$output"
    echo "$output"
  fi
}

generate "$root/crates/pressjet-server/Cargo.toml" "$root/THIRD-PARTY-LICENSES.txt"
generate "$root/services/html/native/Cargo.toml" "$root/services/html/THIRD-PARTY-LICENSES.txt"
exit "$status"
