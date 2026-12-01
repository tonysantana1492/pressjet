FROM node:22-bookworm-slim@sha256:be979e5523c76fa4d5ca4ebd3099078f220aa47ec39c48ad5b5df9314debd6eb
WORKDIR /opt/bench
COPY forme/package.json forme/package-lock.json ./
RUN npm ci --ignore-scripts --omit=dev --no-audit --no-fund
COPY wasm_html_server.mjs .
USER node
ENTRYPOINT ["node", "wasm_html_server.mjs"]
