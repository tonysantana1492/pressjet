#!/usr/bin/env bash
# Run at the tagged checkout with the six release binary archives in binaries/: x86_64 and aarch64,
# each as a glibc build (*-unknown-linux-gnu), a static build (*-unknown-linux-musl) and a macOS
# build (*-apple-darwin).
set -euo pipefail
tag=${1:?release tag}
binaries=${2:?absolute binary archive directory}
assets=${3:?absolute output directory}
python3 scripts/check-release.py "$tag"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$assets"
python3 scripts/check-skills.py --output "$assets"
python3 -m build --outdir "$assets" sdks/python
version=${tag#v}
py_version=${version/-beta./b}
universal="$assets/pressjet-$py_version-py3-none-any.whl"
renderers=()
for arch in x64 arm64; do
  target=x86_64
  if [[ $arch == arm64 ]]; then target=aarch64; fi
  for libc in gnu musl darwin; do
    name="pressjet-$tag-$target-unknown-linux-$libc"
    if [[ $libc == darwin ]]; then name="pressjet-$tag-$target-apple-darwin"; fi
    (cd "$binaries" && sha256sum --check "$name.tar.gz.sha256")
    tar xzf "$binaries/$name.tar.gz" -C "$work"
    node sdks/typescript/scripts/stage-renderer.mjs "$arch" "$libc" "$version" "$work/$name/pressjet" "$work/$arch-$libc"
    (cd "$work/$arch-$libc" && npm pack --ignore-scripts --pack-destination "$assets")
    renderers+=("optionalDependencies.$(node -p 'require(process.argv[1]).name' "$work/$arch-$libc/package.json")=$version")
    python3 scripts/package-python-wheel.py "$universal" "$target" "$libc" "$work/$name/pressjet" "$assets"
  done
done
(cd sdks/typescript && pnpm install --frozen-lockfile && pnpm build)
# Stage the publish manifest in a temporary directory, leaving the workspace lockfile intact.
mkdir "$work/sdk"
(cd sdks/typescript && npm pack --ignore-scripts --pack-destination "$work/sdk")
tar xzf "$work/sdk/"*.tgz -C "$work/sdk"
(cd "$work/sdk/package" && npm pkg set "${renderers[@]}" && npm pack --ignore-scripts --pack-destination "$assets")
git archive -o "$assets/pressjet-go-$tag.zip" "HEAD:sdks/go"
git archive -o "$assets/pressjet-php-$tag.zip" "HEAD:sdks/php"
