#!/usr/bin/env bash
# With an assets directory, use only local packages. Otherwise install from the public registry.
set -euo pipefail
source_kind=${1:?npm or pip}
tag=${2:?release tag}
assets=${3:-}
version=${tag#v}
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
unset PRESSJET_BINARY

case "$source_kind" in
  npm)
    if [[ -n "$assets" ]]; then
      renderer=$(node -p 'process.platform + "-" + process.arch')
      npm install --offline --no-audit --no-fund --cache "$work/cache" \
        "$assets/pressjet-$version.tgz" "$assets/pressjet-$renderer-$version.tgz"
      python3 "$root/scripts/check-skills.py" --installed node_modules/pressjet/dist/skills
    else
      npm install --no-audit --no-fund --cache "$work/cache" --registry https://registry.npmjs.org \
        "pressjet@$version"
    fi
    cli=./node_modules/.bin/pressjet
    printf '%s\n' '{"pages":[{"label":"Beta export"}]}' > data.json
    ./node_modules/.bin/pressjet-template render dispatch-slips data.json template.pdf
    pdftotext template.pdf - | grep -q 'Beta export'
    ;;
  pip)
    py_version=${version/-beta./b}
    python3 -m venv venv
    if [[ -n "$assets" ]]; then
      ./venv/bin/python -m pip install --isolated --no-cache-dir --no-index --only-binary=:all: \
        --find-links "$assets" "pressjet==$py_version"
    else
      ./venv/bin/python -m pip install --isolated --no-cache-dir --only-binary=:all: \
        --index-url https://pypi.org/simple "pressjet==$py_version"
    fi
    ./venv/bin/python -c 'import sys, pressjet; assert pressjet.__version__ == sys.argv[1]' "$py_version"
    cli=./venv/bin/pressjet
    ;;
  *) echo "Expected npm or pip" >&2; exit 2 ;;
esac

python3 "$root/scripts/check-installed-cli.py" "$cli" "$version"

python3 "$root/scripts/check-mcp-stdio.py" "$cli"
python3 "$root/scripts/check-mcp-http.py" "$cli"
