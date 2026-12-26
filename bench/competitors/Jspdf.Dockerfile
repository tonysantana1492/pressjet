FROM node:26-bookworm-slim@sha256:91800df00693b328158b9ed5ed77eb28d63afdba500fed37789eed57dc17e214
WORKDIR /opt/bench
COPY jspdf/package.json jspdf/package-lock.json ./
RUN npm ci --omit=dev --no-audit --no-fund
COPY jspdf_server.mjs .
USER node
ENTRYPOINT ["node", "jspdf_server.mjs"]
