# Use a prebuilt static binary and the license files from the release archive.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd
COPY --chmod=755 pressjet /usr/local/bin/pressjet
COPY LICENSE.md NOTICE THIRD-PARTY-LICENSES.txt /usr/share/licenses/pressjet/
COPY fonts /usr/share/licenses/pressjet/fonts/
ENV PRESSJET_PORT=8080 PRESSJET_WORKERS=1 PRESSJET_CACHE_BYTES=0 PRESSJET_EXPERIMENTAL_REUSE=true
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/pressjet"]
CMD ["serve"]
