FROM ghcr.io/tonysantana1492/pressjet:0.2.0@sha256:b4faa5180e02424c032f01ab11e1d8eedc4667dc0315cb982a493bc0a79037d5 AS pressjet

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN mkdir -p /etc/postgresql-common/createcluster.d \
    && printf 'create_main_cluster = false\n' > /etc/postgresql-common/createcluster.d/demo.conf \
    && apt-get update \
    && apt-get install -y --no-install-recommends nginx openssl postgresql-17 tini \
    && rm -rf /var/lib/apt/lists/*

COPY --from=pressjet /usr/local/bin/pressjet /usr/local/bin/pressjet
COPY --from=pressjet /usr/share/licenses/pressjet /usr/share/licenses/pressjet
WORKDIR /opt/pressjet/demo
COPY start.sh nginx.conf demo.css ./
COPY signing-demo.template.json templates/

ENV PATH=/usr/lib/postgresql/17/bin:$PATH \
    PRESSJET_WORKERS=1
USER postgres
EXPOSE 8080
ENTRYPOINT ["/usr/bin/tini", "--", "/bin/bash", "/opt/pressjet/demo/start.sh"]
