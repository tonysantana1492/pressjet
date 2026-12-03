#!/bin/sh
# Run from the repository root. Set PILOT_IMAGE and PRESSJET_BINARY to use existing builds.
set -eu
pilot="$PWD/experiments/html-invoices"
out=${1:?supply an output directory}
image=${PILOT_IMAGE:-pressjet-invoice-pilot}
binary=${PRESSJET_BINARY:-target/static/release/pressjet}
mkdir -p "$out"

offline() {
    timeout 30s docker run --rm -i --network none --read-only --tmpfs /tmp:size=32m \
        --cap-drop ALL --security-opt=no-new-privileges --memory 256m --pids-limit 64 \
        -e PYTHONPATH=/service -v "$PWD/services/html:/service:ro" -v "$pilot:/pilot:ro" -w /pilot --entrypoint python "$image" -B "$@"
}

# This is attachment configuration. The importer receives no template name.
common_anvil() {
    offline -m print_html --css references/anvil/invoice.css --css references/anvil/invoice-pdf.css \
        --css references/anvil/page-margins.css --omit-image https://app.useanvil.com/img/email-logo-black.png \
        --image https://github.com/anvilco/html-pdf-invoice-template/raw/main/img/heart.png references/anvil/heart.png
}
offline -m unittest
for family in sparksuite anvil; do
    offline references/render.py "$family" > "$out/$family.pdf"
    offline migrate_reference.py "$family" < "$pilot/references/$family/invoice.html" > "$out/$family.json"
    "$binary" render "$out/$family.json" -o "$out/$family-native.pdf"
done
offline -m import_invoice < "$pilot/references/anvil/items-pilot.html" > "$out/items.json"
"$binary" render "$out/items.json" -o "$out/items.pdf"
python3 "$pilot/references/check.py" --make-long > "$out/long.html"
offline migrate_reference.py anvil < "$out/long.html" > "$out/long.json"
"$binary" render "$out/long.json" -o "$out/long.pdf"
common_anvil < "$pilot/references/anvil/invoice.html" > "$out/anvil-common.json"
offline -m print_html --image https://sparksuite.github.io/simple-html-invoice-template/images/logo.png \
    references/sparksuite/logo.png < "$pilot/references/sparksuite/invoice.html" > "$out/sparksuite-common.json"
common_anvil < "$out/long.html" > "$out/long-common.json"
for name in sparksuite anvil long; do
    "$binary" render "$out/$name-common.json" -o "$out/$name-common.pdf"
done
python3 "$pilot/references/check.py" "$out"
