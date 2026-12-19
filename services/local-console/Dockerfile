FROM rust:1.100-slim-trixie@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS build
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
