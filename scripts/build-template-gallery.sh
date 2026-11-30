#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
binary=${PRESSJET_BINARY:-pressjet}
output=${1:-target/template-gallery}
mkdir -p "$output"
render() {
  local name=$1 template=$2 data=$3 expected_pages=$4 pages
  "$binary" template check "$template" "$data"
  cp "$template" "$output/$name.template.json"
  cp "$data" "$output/$name.data.json"
  "$binary" template render "$output/$name.template.json" "$output/$name.data.json" "$output/$name.pdf"
  pages=$(LC_ALL=C pdfinfo "$output/$name.pdf" | awk '$1 == "Pages:" {print $2}')
  test "$pages" = "$expected_pages"
  pdftoppm -f 1 -l 1 -scale-to 300 -singlefile -png "$output/$name.pdf" "$output/$name"
  python3 - "$output" "$name" "$pages" "$("$binary" --version)" <<'PY'
import hashlib
import json
from pathlib import Path
import sys

directory, name, pages, version = sys.argv[1:]
directory = Path(directory)
files = {}
for role, extension in (("template", "template.json"), ("data", "data.json"),
                        ("download", "pdf"), ("thumbnail", "png")):
    file = directory / f"{name}.{extension}"
    files[role] = {"file": file.name, "sha256": hashlib.sha256(file.read_bytes()).hexdigest()}
entry = {"manifestVersion": 1, "id": name, "renderer": version, "pageCount": int(pages), "files": files,
         "licenses": ["LICENSE.md", "NOTICE", "OFL.txt", "LIBERATION-COPYRIGHT.txt", "DEJAVU-LICENSE.txt"]}
(directory / f"{name}.manifest.json").write_text(json.dumps(entry, indent=2) + "\n")
PY
}
cp LICENSE.md NOTICE crates/pressjet-engine/fonts/{OFL,LIBERATION-COPYRIGHT,DEJAVU-LICENSE}.txt "$output/"
render invoice docs/agents/examples/invoice.template.json docs/agents/examples/invoice.data.json 2
render dispatch sdks/typescript/templates/dispatch-slips.json docs/agents/examples/dispatch.data.json 2
