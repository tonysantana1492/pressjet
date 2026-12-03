#!/bin/sh
# Run from the repository root after building the native server image.
set -eu
api_image=${1:-pressjet:local}
result=$(mktemp -d)
volume=$(docker volume create)
api=
html=
cleanup() {
    if [ -n "$api" ]; then docker rm -f "$api" >/dev/null; fi
    if [ -n "$html" ]; then docker rm -f "$html" >/dev/null; fi
    docker volume rm "$volume" >/dev/null
    rm -rf "$result"
}
trap cleanup EXIT
export PRESSJET_TEST_API_KEY=pj_sk_test_0123456789abcdef0123456789abcdef
docker build -q -t pressjet-html:check -f services/html/Dockerfile .
html=$(docker run -d --network none --read-only --tmpfs /tmp:size=64m --cpus 1 --memory 1g --memory-swap 1g --pids-limit 64 --cap-drop ALL --security-opt no-new-privileges \
    -e PRESSJET_HTML_MAX_BYTES=262144 -e PRESSJET_HTML_FONTS=Archivo \
    -v "$PWD/crates/pressjet-engine/fonts/Archivo_400Regular.ttf:/usr/local/share/fonts/brand.ttf:ro" \
    -v "$volume:/run/pressjet-html" pressjet-html:check)
api=$(docker run -d --read-only --cap-drop ALL --security-opt no-new-privileges \
    -p 127.0.0.1::8080 --cpus 2 --memory 1g --pids-limit 64 -e PRESSJET_API_KEY="$PRESSJET_TEST_API_KEY" \
    -e PRESSJET_HTML_SOCKET=/run/pressjet-html/layout.sock -e PRESSJET_CACHE_BYTES=0 \
    -v "$volume:/run/pressjet-html:ro" "$api_image")
PRESSJET_TEST_URL=http://$(docker port "$api" 8080/tcp)
export PRESSJET_TEST_URL
for attempt in $(seq 1 50); do
    if curl -fs "$PRESSJET_TEST_URL/health" >/dev/null && docker exec "$html" test -S /run/pressjet-html/layout.sock; then break; fi
    sleep 0.2
done
docker run --rm --network none --read-only --tmpfs /tmp:size=32m --entrypoint python -w /test \
    -e PYTHONPATH=/opt/html -v "$PWD/experiments/html-invoices:/test:ro" pressjet-html:check -B -m unittest
docker run --rm --network none --read-only --tmpfs /tmp:size=32m --entrypoint python \
    -e PYTHONPATH=/opt/html:/bench -v "$PWD/bench:/bench:ro" \
    -v "$PWD/services/html/test_native_rows.py:/test_native_rows.py:ro" \
    pressjet-html:check -B /test_native_rows.py
python3 services/html/check.py "$result"
pdffonts "$result/invoice.ua.pdf" | grep -E 'Archivo.*yes +yes +yes'
chmod 755 "$result"
validator=verapdf/cli@sha256:3252b49319482369382ab44bcc661d5f7ac6f14d0d5d84a62df2d89b936c28c0
for name in invoice.ua invoice.native.ua lists.native.ua; do
    docker run --rm --network none -v "$result:/results:ro" "$validator" --flavour ua1 --format text "/results/$name.pdf" > "$result/$name.validation.txt"
    cat "$result/$name.validation.txt"
    grep -q "^PASS /results/$name.pdf ua1" "$result/$name.validation.txt"
done
if [ -n "${PRESSJET_TEST_OUTPUT_DIR:-}" ]; then
    cp "$result/invoice.ua.pdf" "$PRESSJET_TEST_OUTPUT_DIR/invoice.ua.pdf"
fi
if [ "$#" -ge 2 ]; then
    python3 bench/html_service.py "$api" "$html" "$2"
fi
