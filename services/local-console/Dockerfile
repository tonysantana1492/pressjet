FROM rust:1.101-slim-trixie@sha256:80ef3a39857119e38e07dec5b547e64e0834a0454a94786fd3b4addf82d18f97 AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock .
COPY crates crates
RUN cargo build --release --locked -p pressjet-server

FROM python:3.15-slim-trixie@sha256:b70a7fb3e60ceaf202ec9643be7d05cfddd334840ec58c54cda64242d743e41d
COPY --from=build /app/target/release/pressjet /usr/local/bin/pressjet
WORKDIR /srv
COPY --chmod=0444 services/local-console/app.py services/local-console/index.html services/local-console/admin.html ./
RUN mkdir /state && chown 65532:65532 /state
USER 65532:65532
ENV PYTHONDONTWRITEBYTECODE=1
CMD ["python3", "app.py"]
