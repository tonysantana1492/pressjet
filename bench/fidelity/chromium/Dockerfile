# Chromium references for Gate B: Gotenberg 9.10.3 (the version bench/competitors pins), pinned by
# index digest, with the engine's bundled fonts installed so both renderers draw the same faces.
# The build context is crates/pressjet-engine/fonts (chromium.py reference builds it):
#   docker build -t pressjet-chromium -f bench/fidelity/chromium/Dockerfile crates/pressjet-engine/fonts
FROM gotenberg/gotenberg:9.10.3@sha256:a7726e0f52a4344656031393f0f61fdf35cd28aaf697c7ac3aea9519d72d726e
USER root
COPY *.ttf /usr/local/share/fonts/
RUN chmod 644 /usr/local/share/fonts/*.ttf && fc-cache -f
USER gotenberg
