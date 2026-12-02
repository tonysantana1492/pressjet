# The toolchain for fidelity checks: the same poppler on every machine.
# Debian trixie-slim, pinned by index digest (linux/amd64 and others).
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update \
 && apt-get install -y --no-install-recommends python3 poppler-utils \
 && rm -rf /var/lib/apt/lists/*
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 PRESSJET_FIDELITY_CONTAINER=1
WORKDIR /repo
ENTRYPOINT ["python3"]
