#!/usr/bin/env bash
# Run at the tagged checkout with the two release binary archives in binaries/.
set -euo pipefail
tag=${1:?release tag}
binaries=${2:?absolute binary archive directory}
assets=${3:?absolute output directory}
python3 scripts/check-release.py "$tag"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$assets"
python3 -m build --outdir "$assets" sdks/python
version=${tag#v}
py_version=${version/-beta./b}
universal="$assets/pressjet-$py_version-py3-none-any.whl"
for arch in x64 arm64; do
  target=x86_64
  if [[ $arch == arm64 ]]; then target=aarch64; fi
  name="pressjet-$tag-$target-unknown-linux-musl"
  (cd "$binaries" && sha256sum --check "$name.tar.gz.sha256")
  tar xzf "$binaries/$name.tar.gz" -C "$work"
  node sdks/typescript/scripts/stage-renderer.mjs "$arch" "$version" "$work/$name/pressjet" "$work/$arch"
  (cd "$work/$arch" && npm pack --ignore-scripts --pack-destination "$assets")
  python3 scripts/package-python-wheel.py "$universal" "$target" "$work/$name/pressjet" "$assets"
done
(cd sdks/typescript && pnpm install --frozen-lockfile && pnpm build)
# Stage the publish manifest in a temporary directory, leaving the workspace lockfile intact.
mkdir "$work/sdk"
(cd sdks/typescript && npm pack --ignore-scripts --pack-destination "$work/sdk")
tar xzf "$work/sdk/"*.tgz -C "$work/sdk"
(cd "$work/sdk/package" && npm pkg set "optionalDependencies.pressjet-linux-x64=$version" \
  "optionalDependencies.pressjet-linux-arm64=$version" && npm pack --ignore-scripts --pack-destination "$assets")
git archive -o "$assets/pressjet-go-$tag.zip" "HEAD:sdks/go"
git archive -o "$assets/pressjet-php-$tag.zip" "HEAD:sdks/php"
