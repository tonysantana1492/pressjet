#!/usr/bin/env bash
# Runs a fidelity tool inside the pinned image.
#   bench/fidelity/run.sh <tool.py> [args...]     (paths are relative to /repo)
#   bench/fidelity/run.sh -c 'import subprocess; ...'
# The repository is mounted read-only at /repo; $FIDELITY_OUT (default target/fidelity) is
# mounted read-write at /out and exported to the tool as FIDELITY_OUT=/out. Only
# bench/fidelity/golden.json and bench/fidelity/chromium-baseline.json are writable inside the
# repository, and the host's current commit is
# exported as FIDELITY_COMMIT (golden.py accept-visual records it) with FIDELITY_DIRTY=1 when the
# tree has uncommitted changes other than golden.json (accept-visual then refuses).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
image="${FIDELITY_IMAGE:-pressjet-fidelity}"
out="${FIDELITY_OUT:-$repo/target/fidelity}"
case "$out" in /*) ;; *) out="$repo/$out" ;; esac
mkdir -p "$out"
golden="$here/golden.json"
[ -e "$golden" ] || printf '{}\n' > "$golden"
chromium_baseline="$here/chromium-baseline.json"
[ -e "$chromium_baseline" ] || printf '{}\n' > "$chromium_baseline"
commit="$(git -C "$repo" rev-parse --short=7 HEAD 2>/dev/null || true)"
dirty=1
if status="$(git -C "$repo" status --porcelain -- . ':!bench/fidelity/golden.json' 2>/dev/null)" \
  && [ -z "$status" ]; then
  dirty=0
fi

if ! docker image inspect "$image" >/dev/null 2>&1; then
  docker build -q -t "$image" "$here" >&2
fi

exec docker run --rm \
  --user "$(id -u):$(id -g)" \
  -v "$repo:/repo:ro" \
  -v "$golden:/repo/bench/fidelity/golden.json" \
  -v "$chromium_baseline:/repo/bench/fidelity/chromium-baseline.json" \
  -v "$out:/out" \
  -e FIDELITY_OUT=/out \
  -e FIDELITY_COMMIT="$commit" \
  -e FIDELITY_DIRTY="$dirty" \
  --entrypoint python3 \
  "$image" "$@"
