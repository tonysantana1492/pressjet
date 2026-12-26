FROM node:26-bookworm-slim@sha256:91800df00693b328158b9ed5ed77eb28d63afdba500fed37789eed57dc17e214
WORKDIR /opt/bench
COPY forme/package.json forme/package-lock.json ./
RUN npm ci --ignore-scripts --omit=dev --no-audit --no-fund
COPY wasm_html_server.mjs .
USER node
ENTRYPOINT ["node", "wasm_html_server.mjs"]
