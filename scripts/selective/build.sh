#!/usr/bin/env bash
# Build only the experimental Linux x86-64 worker. The published crate, Cargo registry
# and normal release profiles remain unchanged. Run with --test to test the cache.
set -euo pipefail
cd "$(dirname "$0")/../.."
case "${1-}" in
  ""|--test) ;;
  *) echo "usage: scripts/selective/build.sh [--test]" >&2; exit 2 ;;
esac
stage=$(mktemp -d)
container=
cleanup() {
    if [[ -n "$container" ]]; then docker rm -f "$container" >/dev/null 2>&1 || true; fi
    rm -rf "$stage"
}
trap cleanup EXIT
container=$(docker run -d --rm -v "$PWD:/app:ro" -w /app \
    -v pressjet-cargo-registry:/cargo -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target \
    rust:1.100-slim-trixie sleep infinity)
target=x86_64-unknown-linux-gnu
docker exec "$container" cargo fetch --locked --target "$target"
docker exec "$container" sh -ec 'cd /cargo/registry/src/index.crates.io-*/krilla-0.8.2 && tar cf - .' |
    tar xf - -C "$stage"
patch -s -d "$stage" -p1 --fuzz=0 < scripts/selective/krilla.patch
cp scripts/selective/reuse.rs "$stage/src/"
if [[ ${1-} == --test ]]; then
    mkdir "$stage/src/reuse"
    cp scripts/selective/tests.rs "$stage/src/reuse/"
    printf '\n#[cfg(test)]\nmod tests;\n' >> "$stage/src/reuse.rs"
    # The example-only Parley dependency requires system fontconfig headers.
    sed -i '/^\[dev-dependencies.parley\]/,+1d' "$stage/Cargo.toml"
fi
docker cp "$stage" "$container:/renderer"
# Private path overrides keep the locked registry and standard releases unchanged.
mkdir "$stage/tables"
docker exec "$container" sh -ec 'cd /cargo/registry/src/index.crates.io-* && tar cf - hayro-font-0.6.0 web_atoms-0.3.0' |
    tar xf - -C "$stage/tables"
python3 scripts/selective/pack_tables.py "$stage/tables"
cp scripts/selective/check_tables.rs "$stage/tables/"
docker cp "$stage/tables" "$container:/tables"
docker exec "$container" rustc --edition 2024 /tables/check_tables.rs -o /tmp/check_tables
docker exec "$container" /tmp/check_tables
if [[ ${1-} == --test ]]; then
    docker exec -w /renderer -e TEST_FONT=/app/crates/pressjet-engine/fonts/Archivo_400Regular.ttf \
        "$container" cargo test --lib --no-default-features --features raster-images reuse::tests
else
    docker exec "$container" cargo rustc --config 'paths=["/renderer","/tables/hayro-font-0.6.0","/tables/web_atoms-0.3.0"]' --release --locked \
        -p pressjet-server --bin pressjet --target "$target" -- --cfg pressjet_selective -C target-feature=+crt-static
    mkdir -p target/selective
    docker cp "$container:/target/$target/release/pressjet" target/selective/pressjet
fi
