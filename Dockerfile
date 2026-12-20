# syntax=docker.io/docker/dockerfile:1
# Pressjet: one Rust binary on a base image with no shell and no package manager.
#
# The build stage runs on the build machine's own CPU and compiles for the image's platform, so
# the ARM64 image builds at native speed on an x86 runner instead of under emulation.
FROM --platform=$BUILDPLATFORM rust:1.100-slim-trixie@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS build
ARG TARGETARCH
WORKDIR /app

RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) target=x86_64-unknown-linux-gnu; toolchain=x86-64-linux-gnu; debian=amd64 ;; \
      arm64) target=aarch64-unknown-linux-gnu; toolchain=aarch64-linux-gnu; debian=arm64 ;; \
      *) echo "Unsupported image architecture: $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    if [ "$(dpkg --print-architecture)" != "$debian" ]; then \
      apt-get update; \
      apt-get install -y --no-install-recommends "gcc-$toolchain" "libc6-dev-$debian-cross"; \
      rm -rf /var/lib/apt/lists/*; \
      upper=$(echo "$target" | tr 'a-z-' 'A-Z_'); \
      printf 'CARGO_TARGET_%s_LINKER=%s-gcc\n' "$upper" "$(echo "$toolchain" | sed 's/x86-64/x86_64/')" > /cross.env; \
    else \
      : > /cross.env; \
    fi; \
    rustup target add "$target"; \
    echo "$target" > /rust-target

# Dependencies build once and stay cached until a manifest changes.
COPY Cargo.toml Cargo.lock ./
COPY crates/vendor crates/vendor
COPY crates/pressjet-engine/Cargo.toml crates/pressjet-engine/Cargo.toml
COPY crates/pressjet-html/Cargo.toml crates/pressjet-html/Cargo.toml
COPY crates/pressjet-pades/Cargo.toml crates/pressjet-pades/Cargo.toml
COPY crates/pressjet-server/Cargo.toml crates/pressjet-server/Cargo.toml
COPY crates/pressjet-wasm/Cargo.toml crates/pressjet-wasm/Cargo.toml
COPY crates/pressjet/Cargo.toml crates/pressjet/Cargo.toml
RUN set -eu; export $(cat /cross.env); \
    mkdir -p crates/pressjet-wasm/src crates/pressjet-engine/src crates/pressjet-html/src crates/pressjet-pades/src crates/pressjet-server/src crates/pressjet/src; \
    touch crates/pressjet-wasm/src/lib.rs crates/pressjet-engine/src/lib.rs crates/pressjet-html/src/lib.rs crates/pressjet-pades/src/lib.rs crates/pressjet/src/lib.rs; \
    echo 'fn main() {}' > crates/pressjet-server/src/main.rs; \
    cargo build --release --locked --target "$(cat /rust-target)" -p pressjet-server; \
    rm -rf crates/*/src "target/$(cat /rust-target)/release/deps/pressjet"* \
      "target/$(cat /rust-target)/release/deps/libpressjet"* "target/$(cat /rust-target)/release/pressjet"

COPY crates crates
RUN set -eu; export $(cat /cross.env); \
    touch crates/pressjet-wasm/src/lib.rs crates/pressjet-engine/src/lib.rs crates/pressjet-html/src/lib.rs crates/pressjet-pades/src/lib.rs crates/pressjet-server/src/main.rs; \
    cargo build --release --locked --target "$(cat /rust-target)" -p pressjet-server; \
    cp "target/$(cat /rust-target)/release/pressjet" /pressjet

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS runtime
LABEL org.opencontainers.image.title="Pressjet" \
      org.opencontainers.image.description="Fast PDF rendering server" \
      org.opencontainers.image.source="https://github.com/tonysantana1492/pressjet" \
      org.opencontainers.image.licenses="FSL-1.1-ALv2"
COPY --from=build /pressjet /usr/local/bin/pressjet
# The licenses the image is distributed under, and those of everything compiled into it.
COPY LICENSE.md NOTICE THIRD-PARTY-LICENSES.txt /usr/share/licenses/pressjet/
COPY crates/pressjet-engine/fonts/OFL.txt crates/pressjet-engine/fonts/LIBERATION-COPYRIGHT.txt crates/pressjet-engine/fonts/DEJAVU-LICENSE.txt /usr/share/licenses/pressjet/fonts/
ENV PRESSJET_PORT=8080
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=10s --start-period=5s --retries=3 CMD ["/usr/local/bin/pressjet", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/pressjet"]
CMD ["serve"]
