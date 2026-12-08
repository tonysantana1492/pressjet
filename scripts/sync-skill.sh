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
assets="$root/skills/pressjet-pdf/assets"
mkdir -p "$assets"
cp "$root"/docs/agents/examples/invoice.template.json "$root"/docs/agents/examples/invoice.data.json "$assets/"
for source in "$root"/skills/*/SKILL.md; do
  directory=${source%/SKILL.md}
  plugin="$root/plugins/claude-code/skills/${directory##*/}"
  # The plugin tree is generated. Replace it so renamed references disappear.
  mkdir -p "$root/plugins/claude-code/skills"
  rm -rf "$plugin"
  cp -R "$directory" "$plugin"
done
echo "$skill"
