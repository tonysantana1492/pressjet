#!/bin/sh
# Print only the verified CLI path on stdout. Run from the user's project root.
set -eu

case "$#:${1-}" in
  0:|1:--allow-download|2:--allow-download) ;;
  *) echo "Usage: sh resolve-cli.sh [--allow-download [version]]" >&2; exit 2 ;;
esac

verify() {
  if ! version_output=$("$1" --version); then
    echo "Cannot run $1 --version. Check the existing PressJet installation." >&2
    exit 1
  fi
  case "$version_output" in
    "pressjet "*) ;;
    *) echo "Unexpected PressJet version output from $1" >&2; exit 1 ;;
  esac
  if [ "$#" -eq 2 ] && [ "$version_output" != "pressjet $2" ]; then
    echo "Expected pressjet $2, got $version_output" >&2
    exit 1
  fi
  printf '%s\n' "$1"
  exit 0
}

if [ -n "${PRESSJET_BINARY:-}" ]; then
  # The npm launcher delegates to PRESSJET_BINARY. Pointing it at itself would recurse.
  binary=$(command -v "$PRESSJET_BINARY" || printf '%s' "$PRESSJET_BINARY")
  if command -v node >/dev/null && [ -f "$binary" ]; then
    target=$(node -p 'require("node:fs").realpathSync(process.argv[1])' -- "$binary")
    case "$target" in
      */pressjet.mjs)
        echo "Set PRESSJET_BINARY to the native executable or unset it to use the npm CLI." >&2
        exit 1 ;;
    esac
  fi
  verify "$binary"
fi
if [ -x ./node_modules/.bin/pressjet ]; then
  verify ./node_modules/.bin/pressjet
fi
if cli=$(command -v pressjet); then
  verify "$cli"
fi

if ! command -v npx >/dev/null || ! command -v node >/dev/null ||
   ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) >= 22 &&
     ["linux", "darwin"].includes(process.platform) &&
     ["x64", "arm64"].includes(process.arch) ? 0 : 1)'; then
  echo "Provide the PressJet CLI or MCP, or use Node 22+ with npx on Linux or macOS (x64 or arm64)." >&2
  exit 1
fi

# Keep the fallback on a published build even while the next release is being prepared.
version=${2-0.1.0-beta.11}
if [ "$#" -eq 0 ]; then
  echo "PressJet is missing. Ask before downloading pressjet@$version into the npm cache." >&2
  exit 3
fi
if ! node -e 'process.exit(/^[0-9]+[.][0-9]+[.][0-9]+(-beta[.][0-9]+)?$/.test(process.argv[1]) ? 0 : 1)' -- "$version"; then
  echo "Use an exact PressJet release version." >&2
  exit 2
fi

# Resolve the binary once. Keep document paths and render arguments out of npm.
if ! cli=$(npx --yes --ignore-scripts --include=optional --package="pressjet@$version" -c 'command -v pressjet'); then
  echo "Could not fetch pressjet@$version. Check npm access or provide a local CLI." >&2
  exit 1
fi
verify "$cli" "$version"
