FROM ghcr.io/tonysantana1492/pressjet:0.2.4@sha256:016f500832c1d3e18a8e72a160dcf7c07a1cf08e12f841af0109838ec84d6c62 AS pressjet

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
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
