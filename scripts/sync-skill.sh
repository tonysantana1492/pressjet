#!/bin/sh
# Rewrites the body of the Agent Skill from the short guide the binary carries, keeping the
# skill's front matter. Run it after editing crates/pressjet-server/src/skill.md.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
skill="$root/skills/pressjet-pdf/SKILL.md"
guide="$root/crates/pressjet-server/src/skill.md"
front=$(awk 'NR == 1 && /^---$/ { inside = 1; print; next } inside { print } inside && /^---$/ { exit }' "$skill")

{ printf '%s\n\n' "$front"; cat "$guide"; } > "$skill.new"
mv "$skill.new" "$skill"
cp "$skill" "$root/plugins/claude-code/skills/pressjet-pdf/SKILL.md"
echo "$skill"
