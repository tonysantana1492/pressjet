#!/usr/bin/env bash
# Lints and renders the Helm chart with every values set in deploy/helm/pressjet/ci, and checks that
# it refuses the combinations the server or the cluster would refuse later. Needs helm on PATH.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
chart="$root/deploy/helm/pressjet"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

helm version --short

# The chart deploys the release the Kubernetes example names, so both move together.
image=$(grep -oE 'ghcr.io/tonysantana1492/pressjet:[^[:space:]]+' "$root/deploy/kubernetes.yaml")
app_version=$(sed -nE 's/^appVersion: "?([^"]+)"?$/\1/p' "$chart/Chart.yaml")
if [[ "${image##*:}" != "$app_version" ]]; then
  echo "Chart appVersion $app_version differs from deploy/kubernetes.yaml (${image##*:})" >&2
  exit 1
fi

# The test pod must not carry the selector labels of the Service, network policy and disruption
# budget, or the Service routes to it and the policy blocks its request.
test_pod=$(helm template check "$chart" --set auth.apiKey.value=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa \
  --show-only templates/tests/test-health.yaml)
if grep -q 'app.kubernetes.io/name:' <<<"$test_pod"; then
  echo "The Helm test pod carries the server's selector labels" >&2
  exit 1
fi

for values in "$chart"/ci/*.yaml; do
  name=$(basename "$values" .yaml)
  helm lint --strict "$chart" -f "$values" >/dev/null
  helm template check "$chart" -f "$values" >"$work/$name.yaml"
  echo "ok: $name"
done

key=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
refuses() {
  local expected=$1
  shift
  if helm template check "$chart" "$@" >/dev/null 2>"$work/error"; then
    echo "Rendered, but should refuse ($expected): $*" >&2
    exit 1
  fi
  if ! grep -qF -- "$expected" "$work/error"; then
    echo "Refused $*, but not with '$expected':" >&2
    cat "$work/error" >&2
    exit 1
  fi
  echo "refuses: $expected"
}

refuses "set auth.keysFile (recommended) or auth.apiKey"
refuses "at least 32 characters" --set auth.apiKey.value=short
refuses "not both" --set auth.apiKey.value=$key --set auth.keysFile.content={}
refuses "set it through auth.apiKey" --set auth.apiKey.value=$key --set config.PRESSJET_API_KEY=x
refuses "only PRESSJET_* variables" --set auth.apiKey.value=$key --set config.OTHER=x
refuses "set replicaCount=1" --set auth.apiKey.value=$key --set jobs.enabled=true \
  --set jobs.password.value=abc
refuses "set jobs.external.proxy" --set auth.apiKey.value=$key --set jobs.enabled=true \
  --set jobs.password.value=abc --set jobs.mode=external
refuses "need API keys" --set auth.disabled=true --set jobs.enabled=true \
  --set jobs.password.value=abc --set replicaCount=1
refuses "it goes into a connection string" --set auth.apiKey.value=$key --set jobs.enabled=true \
  --set 'jobs.password.value=a b' --set replicaCount=1
refuses "name it <id>.template.json" --set auth.apiKey.value=$key --set templates.enabled=true \
  --set 'templates.files.Invoice\.json=x'
refuses "need API keys; with auth.disabled" --set auth.disabled=true --set tickets.keys.value=$(printf '%032d' 0 | base64)
refuses "key 2 is not 32 bytes" --set auth.apiKey.value=$key \
  --set "tickets.keys.value=$(printf '%032d' 0 | base64)\,c2hvcnQ="
refuses "set metrics.token" --set auth.apiKey.value=$key --set metrics.enabled=true
refuses "list the files in templates.fileNames" --set auth.apiKey.value=$key \
  --set templates.enabled=true --set templates.volume.configMap.name=mine
