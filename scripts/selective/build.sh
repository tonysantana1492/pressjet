#!/usr/bin/env bash
# Build the standard worker with static glibc for Linux benchmark comparisons.
set -euo pipefail
cd "$(dirname "$0")/../.."
case "${1-}" in
    ""|--test) ;;
    *) echo "usage: scripts/selective/build.sh [--test]" >&2; exit 2 ;;
esac
mkdir -p target/selective
docker run --rm -v "$PWD:/app:ro" -w /app -v "$PWD/target/selective:/out" \
    -v pressjet-cargo-registry:/cargo -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target \
    rust:1.100-slim-trixie sh -ec '
        if [ "$1" = --test ]; then
            cargo test --locked --manifest-path crates/vendor/krilla-0.8.2/Cargo.toml \
                --lib --no-default-features --features raster-images reuse::tests
        else
            target=x86_64-unknown-linux-gnu
            cargo rustc --release --locked -p pressjet-server --bin pressjet \
                --target "$target" -- -C target-feature=+crt-static
            cp "/target/$target/release/pressjet" /out/pressjet
        fi
    ' build "${1-}"
