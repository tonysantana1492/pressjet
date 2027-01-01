#!/usr/bin/env bash
# Reproduce the exact Linux Chromium build used to measure the RGB limits.
# Do not install the package or run any npm lifecycle scripts.
set -euo pipefail
out=${1:?expected a temporary directory}
mkdir -p "$out"
cd "$out"
curl --fail --silent --show-error --retry 3 \
  https://registry.npmjs.org/@sparticuz/chromium/-/chromium-158.0.0.tgz -o chrome.tgz
echo "216d1badc4df6595fd12a5fc4553f78e041a5c24eee313a251d35b63a1737ed4  chrome.tgz" | sha256sum -c -
tar -xOf chrome.tgz package/bin/chromium.br |
  node -e "process.stdin.pipe(require('node:zlib').createBrotliDecompress()).pipe(process.stdout)" >chromium
echo "1f698044a68e18c1ce0cce74be25413f176806f19f15a44de5bb02cd578996af  chromium" | sha256sum -c -
chmod 755 chromium
