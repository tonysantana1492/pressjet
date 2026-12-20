#!/usr/bin/env bash
# Prepare the files served by the static PDF playground. Run from the repository root.
set -euo pipefail
wasm=${1:-target/wasm32-wasip1/release/pressjet_wasm.wasm}
cp bench/results/adaptive-0.2.1/competitors-summary.csv web/assets/service-benchmark-summary.csv
redaction_wasm=${2:-target/wasm-redaction/wasm32-wasip1/release/pressjet_wasm.wasm}
runtime=web/assets/runtime
mkdir -p "$runtime/wasi" "$runtime/licenses"
npm ci --prefix tools/site --include=dev --ignore-scripts --no-audit --no-fund
shim=tools/site/node_modules/@bjorn3/browser_wasi_shim
cp "$shim"/dist/*.js "$runtime/wasi/"
cp "$shim/LICENSE-MIT" "$runtime/licenses/wasi-shim.txt"
cp LICENSE.md "$runtime/licenses/engine.md"
cp NOTICE THIRD-PARTY-LICENSES.txt LICENSES/Apache-2.0.txt crates/pressjet-engine/fonts/*.txt "$runtime/licenses/"
cp "$wasm" "$runtime/pressjet.wasm"
if [[ -f "$redaction_wasm" ]]; then
  cp "$redaction_wasm" "$runtime/redaction.wasm"
fi
# One module fetch starts the browser renderer and its in-memory WASI host.
NODE_PATH="$PWD/tools/site/node_modules" tools/site/node_modules/.bin/esbuild sdks/wasm/renderer.js \
  --bundle --format=esm --minify --target=es2022 --outfile="$runtime/renderer.js"
cp sdks/typescript/dist/esm/template.js "$runtime/template.js"

# Serve the syntax highlighter locally with only the grammars the site uses.
highlight=tools/site/node_modules/@highlightjs/cdn-assets
mkdir -p "$runtime/highlight/languages"
cp "$highlight/es/core.min.js" "$runtime/highlight/"
for language in bash go javascript json php python typescript xml; do
  cp "$highlight/es/languages/$language.min.js" "$runtime/highlight/languages/"
done
cp "$highlight/LICENSE" "$runtime/licenses/highlight.js.txt"

# Serve the Monaco editor locally for the playground editors.
monaco=tools/site/node_modules/monaco-editor
rm -rf "$runtime/monaco"
mkdir -p "$runtime/monaco"
cp -r "$monaco/min/vs" "$runtime/monaco/vs"
rm -f "$runtime"/monaco/vs/nls.messages.*.js
cp "$monaco/LICENSE" "$runtime/licenses/monaco-editor.txt"

# Stage the local PDF preview library. The Playground loads it after a render.
pdfjs=tools/site/node_modules/pdfjs-dist
mkdir -p "$runtime/pdfjs"
for module in pdf pdf.worker; do
  cp "$pdfjs/build/$module.min.mjs" "$runtime/pdfjs/$module.mjs"
done
cp -r "$pdfjs"/{cmaps,standard_fonts,wasm,iccs} "$runtime/pdfjs/"
cp "$pdfjs/LICENSE" "$runtime/licenses/pdfjs.txt"
