#!/usr/bin/env bash
# Build the modular browser SDK alongside the full WASM SDK from the same checkout.
set -euo pipefail
out=target/wasm-browser-release
mkdir -p "$out/packs" target/wasm-package
binary=target/wasm32-wasip1/release/pressjet_wasm.wasm
cp "$binary" "$out/full.wasm"
build() {
  cargo +1.100 build --locked --release --target wasm32-wasip1 -p pressjet-wasm --lib "$@"
}
for feature in patterns patterns-common patterns-other; do
  build --no-default-features --features "$feature"
  if [[ $feature == patterns ]]; then
    cp "$binary" "$out/packs/$feature.wasm"
  else
    wasm-opt "$binary" --all-features -Oz --merge-similar-functions -o "$out/packs/$feature.wasm"
  fi
done
node sdks/wasm/tests/dictionaries.mjs "$out/packs/patterns.wasm" "$out/packs"
build --no-default-features --features editor
wasm-opt "$binary" --all-features --code-folding --simplify-locals \
  --duplicate-function-elimination --dce --vacuum -o "$out/editor-host.wasm"
wasm-opt "$out/editor-host.wasm" --all-features --merge-similar-functions \
  --duplicate-function-elimination --dce --vacuum -o "$out/editor.wasm"
build --features compact
wasm-opt "$binary" --all-features --duplicate-function-elimination \
  --merge-similar-functions --dce --vacuum -o "$out/printer.wasm"
node sdks/wasm/scripts/compact.mjs "$out/printer.wasm" "$out" "$out/packs/patterns.wasm" "$out/packs"
node sdks/wasm/scripts/split-printer.mjs "$out"
PRESSJET_PACK_ENGINE=gzip PRESSJET_SPLIT=1 ZOPFLI=zopfli \
  node sdks/wasm/scripts/pack-browser.mjs "$out" "$out/editor.wasm"
app=$(mktemp -d)
trap 'rm -rf "$app"' EXIT
archive="pressjet-wasm-browser-$(node -p 'require("./sdks/wasm/package.json").version').tgz"
npm install --prefix "$app" --no-audit --no-fund --ignore-scripts "$PWD/$out/$archive"
pkg="$app/node_modules/@pressjet/wasm-browser"
node sdks/wasm/tests/browser-package.mjs "$pkg" "$out/full.wasm" "$out/assets" "$out/editor.wasm"
node sdks/wasm/tests/compact-memory.mjs "$pkg"
cp "$out/$archive" target/wasm-package/
(cd target/wasm-package && sha256sum ./*.tgz > SHA256SUMS)
