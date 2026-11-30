FROM rust:1.100-slim-trixie AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock .
COPY crates crates
RUN cargo build --release --locked -p pressjet-server

FROM python:3.13-slim-trixie
COPY --from=build /app/target/release/pressjet /usr/local/bin/pressjet
WORKDIR /srv
COPY services/local-console/app.py services/local-console/index.html ./
RUN mkdir /state && chown 65532:65532 /state
USER 65532:65532
ENV PYTHONDONTWRITEBYTECODE=1
CMD ["python3", "app.py"]
