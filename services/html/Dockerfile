FROM rust:1.101-slim-trixie@sha256:80ef3a39857119e38e07dec5b547e64e0834a0454a94786fd3b4addf82d18f97 AS native
WORKDIR /native
ENV PYO3_NO_PYTHON=1
COPY services/html/native/Cargo.toml services/html/native/Cargo.lock ./
COPY services/html/native/src src
RUN cargo build --release --locked

FROM python:3.15-slim@sha256:b70a7fb3e60ceaf202ec9643be7d05cfddd334840ec58c54cda64242d743e41d
RUN apt-get update && apt-get install -y --no-install-recommends libpango-1.0-0 libpangoft2-1.0-0 libharfbuzz-subset0 fonts-liberation && rm -rf /var/lib/apt/lists/*
COPY services/html/requirements.txt /opt/html/requirements.txt
RUN pip install --only-binary=:all: --require-hashes --no-cache-dir -r /opt/html/requirements.txt && install -d -o 65532 -g 65532 -m 700 /run/pressjet-html
COPY services/html/import_invoice.py services/html/invoice_css.py services/html/print_input.py services/html/print_html.py services/html/worker.py services/html/accessible.py /opt/html/
COPY --from=native /native/target/release/libpressjet_html_layout.so /opt/html/pressjet_html_layout.so
COPY services/html/native_rows.py /opt/html/
# Pressjet's licenses and those of the crates in the native module; the Python packages and
# Debian libraries carry theirs in site-packages/*.dist-info and /usr/share/doc.
COPY LICENSES/Apache-2.0.txt LICENSE.md NOTICE services/html/THIRD-PARTY-LICENSES.txt /usr/share/licenses/pressjet-html/
ENV XDG_CACHE_HOME=/tmp/cache
USER 65532:65532
ENTRYPOINT ["python","-B","/opt/html/worker.py"]
