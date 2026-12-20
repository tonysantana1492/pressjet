FROM ghcr.io/tonysantana1492/pressjet:0.2.1@sha256:acfacbb456d7932d0f45907314a4645f5e87ea74641952ce72ce52dc3b649aa0 AS pressjet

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
