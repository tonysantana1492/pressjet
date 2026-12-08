#!/usr/bin/env bash
# Run in the disposable project with the packed SDK and its platform renderer installed.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
export DISABLE_TELEMETRY=1
skill=.agents/skills/pressjet-pdf
cli=./node_modules/.bin/pressjet
python3 "$root/scripts/check-skills.py" --installed node_modules/pressjet/dist/skills
sync_skill() {
  npx --yes skills@1.10.1 sync --no-remote --include 'pressjet#pressjet-pdf' \
    --no-frozen-lockfile -a codex claude-code cursor -y
}
# Check repository discovery separately so a Git installation cannot mask npm sync.
(
  mkdir from-repo
  cd from-repo
  npx --yes skills@1.10.1 add "$root" --skill pressjet-pdf -a codex claude-code cursor -y
  diff -r "$root/skills/pressjet-pdf" "$skill"
)
sync_skill
diff -r "$root/skills/pressjet-pdf" "$skill"
diff -r "$skill" .claude/skills/pressjet-pdf
# Simulate a package update. The default link must follow the installed version.
printf '\nUpdated guide\n' >> node_modules/pressjet/dist/skills/pressjet-pdf/SKILL.md
grep -q 'Updated guide' "$skill/SKILL.md"
npm ci --offline --no-audit --no-fund
sync_skill
diff -r "$root/skills/pressjet-pdf" "$skill"

resolver="$skill/scripts/resolve-cli.sh"
test "$(sh "$resolver")" = "$cli"
# A launcher configured as its own native binary would recursively start Node.
printf '#!/bin/sh\nexit 1\n' > pressjet.mjs
chmod +x pressjet.mjs
ln -s pressjet.mjs launcher
if PRESSJET_BINARY="$PWD/launcher" sh "$resolver" 2> launcher-error; then
  exit 1
fi
grep -q 'native executable' launcher-error
# Isolate discovery from the runner's PATH. Stand in for the registry with the packed CLI.
(
  export TEST_CLI="$PWD/$cli"
  mkdir -p first-run/bin
  ln -s "$(command -v node)" first-run/bin/node
  cat > first-run/bin/npx <<'SH'
#!/bin/sh
set -eu
echo "$@" > called
printf '%s\n' "$TEST_CLI"
SH
  chmod +x first-run/bin/npx
  cd first-run
  export PATH="$PWD/bin"
  unset PRESSJET_BINARY
  status=0
  /bin/sh "../$resolver" > probe || status=$?
  test "$status" -eq 3
  test ! -s probe
  test ! -e called
  status=0
  /bin/sh "../$resolver" --allow-download latest || status=$?
  test "$status" -eq 2
  test ! -e called
  version=$("$TEST_CLI" --version)
  resolved=$(/bin/sh "../$resolver" --allow-download "${version#pressjet }")
  test "$resolved" = "$TEST_CLI"
  [[ $(<called) == *"--package=pressjet@${version#pressjet } "* ]]
)

for topic in styles pagination document structure report; do
  "$cli" guide "$topic" >/dev/null
done
inputs=("$skill/assets/invoice.template.json" "$skill/assets/invoice.data.json")
"$cli" template check "${inputs[@]}" > skill-check.json
node <<'JS'
const report = require("./skill-check.json");
const assert = require("node:assert/strict");
assert.deepEqual([report.ok, report.pageCount, report.diagnostics], [true, 2, []]);
JS
"$cli" template render "${inputs[@]}" skill-invoice.pdf
test "$(head -c 5 skill-invoice.pdf)" = "%PDF-"
python3 "$root/scripts/check-analytics.py" "$skill" "$cli"
