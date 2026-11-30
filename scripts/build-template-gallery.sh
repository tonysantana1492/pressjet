#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
binary=${PRESSJET_BINARY:-pressjet}
output=${1:-docs/agents/examples/previews}
mkdir -p "$output"
scratch=$(mktemp -d)
trap 'rm -f "$scratch/invoice.pdf" "$scratch/dispatch.pdf"; rmdir "$scratch"' EXIT
render() {
  local name=$1 template=$2 data=$3
  "$binary" template check "$template" "$data"
  "$binary" template render "$template" "$data" "$scratch/$name.pdf"
  pdftoppm -f 1 -l 1 -scale-to 300 -singlefile -png "$scratch/$name.pdf" "$output/$name"
}
render invoice docs/agents/examples/invoice.template.json docs/agents/examples/invoice.data.json
render dispatch sdks/typescript/templates/dispatch-slips.json docs/agents/examples/dispatch.data.json
