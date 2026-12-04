FROM node:26-bookworm-slim@sha256:c54438ba7af5c051f986abcbd084d07111a0c442343f3c27941806a4dddcb57c
WORKDIR /opt/bench
COPY forme/package.json forme/package-lock.json ./
RUN npm ci --ignore-scripts --omit=dev --no-audit --no-fund
COPY wasm_html_server.mjs .
USER node
ENTRYPOINT ["node", "wasm_html_server.mjs"]
