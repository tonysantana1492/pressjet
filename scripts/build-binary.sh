#!/bin/sh
# Builds a Linux binary of the server in a container, for tests, local runs and releases.
#
#   scripts/build-binary.sh          static musl binary: target/static/release/pressjet
#   scripts/build-binary.sh --gnu    glibc binary for glibc 2.28 and later: target/gnu/release/pressjet
#
# The static build runs in rust:1.100-alpine; Cargo's downloads are kept in the Docker volume
# `pressjet-cargo-registry` between builds.
#
# The glibc build runs in the pinned manylinux_2_28 image (AlmaLinux 8, glibc 2.28) for the
# machine's architecture, so the binary needs no glibc newer than 2.28. It runs as the calling user
# with CARGO_HOME_DIR (default target/cargo-home) as Cargo's home. The Rust toolchain comes from the
# host when rustup is installed (as in CI: RUSTUP_HOME, default ~/.rustup, with the toolchain chosen
# by rust-toolchain or `rustup default`), and otherwise from the local rust:1.100 image.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)

case "$#:${1:-}" in
  0: | 1:--gnu) ;;
  *) echo "usage: scripts/build-binary.sh [--gnu]" >&2; exit 2 ;;
esac

if [ $# -eq 0 ]; then
  docker run --rm \
    -v "$root":/app -w /app \
    -v pressjet-cargo-registry:/usr/local/cargo/registry \
    -e CARGO_TARGET_DIR=/app/target/static \
    rust:1.100-alpine \
    sh -c 'apk add --no-cache musl-dev >/dev/null && cargo build --release --locked -p pressjet-server'
  echo "$root/target/static/release/pressjet"
  exit 0
fi

# quay.io/pypa/manylinux_2_28_<arch>:2026.12.01-1, pinned by digest.
case $(uname -m) in
  x86_64) image=quay.io/pypa/manylinux_2_28_x86_64@sha256:13fcfc34ebda190dc5781b8abef30bb4ebd41b947cc9e48af93a21ce73492fd4 ;;
  aarch64) image=quay.io/pypa/manylinux_2_28_aarch64@sha256:05d90f7f4d0ebc1992532a5da93eaf1e513356ce6c43eed885faf773e41583d5 ;;
  *) echo "no glibc 2.28 build image for $(uname -m)" >&2; exit 1 ;;
esac

cargo_home=${CARGO_HOME_DIR:-$root/target/cargo-home}
mkdir -p "$cargo_home" "$root/target/gnu"
if command -v rustup >/dev/null 2>&1; then
  toolchain="-v ${RUSTUP_HOME:-$HOME/.rustup}:/rustup:ro -v $(dirname "$(command -v rustup)"):/rust-bin:ro"
  rustup_home=/rustup
  rust_bin=/rust-bin
else
  toolchain="--mount type=image,source=rust:1.100,target=/rust"
  rustup_home=/rust/usr/local/rustup
  rust_bin=/rust/usr/local/cargo/bin
fi

# The image's compilers (gcc-toolset) stay on its PATH. The last step refuses a binary that needs
# a newer glibc symbol version than 2.28.
# shellcheck disable=SC2086 # $toolchain holds several arguments.
docker run --rm --user "$(id -u):$(id -g)" \
  -v "$root":/app -w /app \
  -v "$cargo_home":/cargo-home \
  $toolchain \
  -e CARGO_HOME=/cargo-home -e CARGO_TARGET_DIR=/app/target/gnu -e HOME=/tmp \
  -e RUSTUP_HOME="$rustup_home" -e RUST_BIN="$rust_bin" \
  "$image" \
  sh -c 'export PATH="$RUST_BIN:$PATH" &&
    cargo build --release --locked -p pressjet-server &&
    newest=$(objdump -T target/gnu/release/pressjet | grep -o "GLIBC_[0-9.]*" | sort -uV | tail -1) &&
    if [ "$(printf "%s\nGLIBC_2.28\n" "$newest" | sort -V | tail -1)" != GLIBC_2.28 ]; then
      echo "target/gnu/release/pressjet needs $newest, newer than glibc 2.28" >&2; exit 1
    fi'

echo "$root/target/gnu/release/pressjet"
