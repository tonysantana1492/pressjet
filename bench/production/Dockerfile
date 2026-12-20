FROM rust:1.100-slim-trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
    linux-perf python3 time util-linux gcc libc6-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/*
