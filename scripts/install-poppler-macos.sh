#!/bin/sh
# Installs the Poppler tools the checks use (pdftotext, pdfinfo, pdfsig) on a macOS CI runner.
# Homebrew has no prebuilt packages for Intel Macs any more and compiling Poppler takes far
# longer than the checks, so Intel takes conda-forge's build through a pinned micromamba.
set -eu

if [ "$(uname -m)" != x86_64 ]; then
  exec brew install --quiet poppler
fi

version=2.10.0-0
sha256=8421462a1ef1df9f7acd114f9e2a24c1332ce4f4e29f44465b4acb44e2755172
root="$RUNNER_TEMP/poppler"
mkdir -p "$root/bin"

curl -fsSL --retry 3 -o "$root/micromamba" \
  "https://github.com/mamba-org/micromamba-releases/releases/download/$version/micromamba-osx-64"
echo "$sha256  $root/micromamba" | shasum -a 256 -c -
chmod +x "$root/micromamba"
"$root/micromamba" create --yes --quiet --no-rc --root-prefix "$root/mamba" --prefix "$root/env" \
  --override-channels --channel conda-forge poppler=26.12.0

# Only these tools go on the PATH, not the libraries' own commands beside them.
for tool in pdftotext pdfinfo pdfsig; do
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$root/env/bin/$tool" > "$root/bin/$tool"
  chmod +x "$root/bin/$tool"
done
"$root/bin/pdfsig" -v
echo "$root/bin" >> "$GITHUB_PATH"
