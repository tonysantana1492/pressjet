FROM rust:1.100-slim-trixie@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS native
WORKDIR /native
ENV PYO3_NO_PYTHON=1
COPY services/html/native/Cargo.toml services/html/native/Cargo.lock ./
COPY services/html/native/src src
RUN cargo build --release --locked

FROM python:3.15-slim@sha256:08a4c22c92b79ec821a7ad49768480039ee5b7accac3955228e75366e30abc8e
RUN apt-get update && apt-get install -y --no-install-recommends libpango-1.0-0 libpangoft2-1.0-0 libharfbuzz-subset0 fonts-liberation && rm -rf /var/lib/apt/lists/*
COPY services/html/requirements.txt /opt/html/requirements.txt
RUN pip install --only-binary=:all: --require-hashes --no-cache-dir -r /opt/html/requirements.txt && install -d -o 65532 -g 65532 -m 700 /run/pressjet-html
COPY experiments/html-invoices/import_invoice.py experiments/html-invoices/invoice_css.py experiments/html-invoices/print_input.py experiments/html-invoices/print_html.py services/html/worker.py services/html/accessible.py /opt/html/
COPY --from=native /native/target/release/libpressjet_html_layout.so /opt/html/pressjet_html_layout.so
COPY services/html/native_rows.py /opt/html/
# Pressjet's licenses and those of the crates in the native module; the Python packages and
# Debian libraries carry theirs in site-packages/*.dist-info and /usr/share/doc.
COPY LICENSE.md NOTICE services/html/THIRD-PARTY-LICENSES.txt /usr/share/licenses/pressjet-html/
ENV XDG_CACHE_HOME=/tmp/cache
USER 65532:65532
ENTRYPOINT ["python","-B","/opt/html/worker.py"]
