#!/bin/sh
# Installs the pressjet command and connects it to the coding agents on this machine.
#
#   curl -fsSL https://pressjet.dev/install.sh | sh
#
# What it does, all inside your home directory and without sudo:
#   1. Downloads the pressjet release for this system (Linux or macOS, x86-64 or ARM64) from
#      GitHub and checks its SHA-256.
#   2. Unpacks it in ~/.local/share/pressjet/<version> and links ~/.local/bin/pressjet.
#   3. For each agent it finds (Claude Code, Codex, Cursor), adds the PressJet MCP server
#      and the pressjet-pdf Agent Skill.
#
# Settings, as environment variables:
#   PRESSJET_VERSION    release tag to install (default v0.1.0-beta.11)
#   PRESSJET_BIN_DIR    where the pressjet link goes (default ~/.local/bin)
#   PRESSJET_NO_AGENTS  set to 1 to skip step 3
set -eu

version=${PRESSJET_VERSION:-v0.1.0-beta.11}
repo=tonysantana1492/pressjet
bin_dir=${PRESSJET_BIN_DIR:-$HOME/.local/bin}
share_dir=$HOME/.local/share/pressjet

say() { printf '%s\n' "$*"; }
fail() { printf 'pressjet install: %s\n' "$*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

# ---------------------------------------------------------------- 1. Download
case $(uname -s) in
  Linux) platform=unknown-linux-musl ;;
  Darwin) platform=apple-darwin ;;
  *) fail "PressJet ships binaries for Linux and macOS. On Windows, run this installer inside
WSL 2, or run the Docker image:
  docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY ghcr.io/$repo:${version#v}
Guide: https://pressjet.dev/docs/beta/" ;;
esac

case $(uname -m) in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) fail "no PressJet binary for $(uname -m); PressJet ships for x86_64 and aarch64." ;;
esac

has curl || fail "curl is required."
has tar || fail "tar is required."
if has sha256sum; then sha() { sha256sum "$1"; }
elif has shasum; then sha() { shasum -a 256 "$1"; }
else fail "sha256sum or shasum is required to check the download."
fi

name="pressjet-$version-$arch-$platform"
url="https://github.com/$repo/releases/download/$version/$name.tar.gz"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

say "Downloading $name"
if ! curl -fsSL "$url" -o "$work/$name.tar.gz"; then
  [ "$platform" != apple-darwin ] || fail "release $version has no macOS build; macOS binaries start with v0.1.0-beta.9.
Meanwhile run the Docker image: docker run --rm -p 127.0.0.1:8080:8080 -e PRESSJET_API_KEY ghcr.io/$repo:${version#v}"
  fail "could not download $url"
fi
curl -fsSL "$url.sha256" -o "$work/$name.tar.gz.sha256" || fail "could not download $url.sha256"
expected=$(cut -d ' ' -f 1 "$work/$name.tar.gz.sha256")
actual=$(sha "$work/$name.tar.gz" | cut -d ' ' -f 1)
[ -n "$expected" ] && [ "$expected" = "$actual" ] || fail "SHA-256 mismatch for $name.tar.gz; nothing was installed."
say "Checked SHA-256 $actual"

# ---------------------------------------------------------------- 2. Install
tar -xzf "$work/$name.tar.gz" -C "$work"
[ -x "$work/$name/pressjet" ] || fail "the archive has no pressjet executable."
mkdir -p "$share_dir" "$bin_dir"
rm -rf "$share_dir/${version#v}"
mv "$work/$name" "$share_dir/${version#v}"
pressjet="$share_dir/${version#v}/pressjet"
ln -sf "$pressjet" "$bin_dir/pressjet"
installed=$("$bin_dir/pressjet" --version </dev/null 2>/dev/null) || fail "the installed pressjet does not run on this machine."
say "Installed $installed at $bin_dir/pressjet"

case ":$PATH:" in
  *":$bin_dir:"*) path_note="" ;;
  *) path_note="Add $bin_dir to your PATH: echo 'export PATH=\"$bin_dir:\$PATH\"' >> ~/.profile" ;;
esac

# ---------------------------------------------------------------- 3. Agents
agents=""
skill_root="$share_dir/${version#v}/skills"

add_skills() { # $1 = agent skills folder
  if [ ! -d "$skill_root" ]; then
    # Releases through Beta 11 only have a single guide in Git.
    mkdir -p "$work/skills/pressjet-pdf"
    skill_url="https://raw.githubusercontent.com/$repo/$version/skills/pressjet-pdf/SKILL.md"
    if ! curl -fsSL "$skill_url" -o "$work/skills/pressjet-pdf/SKILL.md"; then
      say "  skill: not added, could not download $skill_url"
      return
    fi
    skill_root="$work/skills"
  fi
  for file in "$skill_root"/*/SKILL.md; do
    [ -f "$file" ] || continue
    add_skill "$1" "${file%/SKILL.md}"
  done
}

add_skill() { # $1 = agent skills folder, $2 = packaged skill
  destination="$1/${2##*/}"
  if [ -L "$destination" ]; then
    say "  skill: keeping existing link at $destination"
    return
  fi
  mkdir -p "$1"
  stage=$(mktemp -d "$1/.pressjet-XXXXXXXX")
  # Preserve files added by the user. Never write through links in an existing skill.
  if [ -d "$destination" ]; then
    if [ -n "$(find "$destination" -type l -print)" ]; then
      rmdir "$stage"
      say "  skill: keeping existing links in $destination"
      return
    fi
    cp -R "$destination/." "$stage/"
  fi
  cp -R "$2/." "$stage/"
  if [ -d "$destination" ]; then
    mv "$destination" "$stage.previous"
  fi
  if ! mv "$stage" "$destination"; then
    if [ -d "$stage.previous" ]; then mv "$stage.previous" "$destination"; fi
    fail "could not install skill at $destination"
  fi
  rm -rf "$stage.previous"
  say "  skill: $destination"
}

if [ "${PRESSJET_NO_AGENTS:-0}" != 1 ]; then
  if has claude; then
    say "Claude Code"
    if claude mcp get pressjet </dev/null >/dev/null 2>&1; then
      say "  mcp: pressjet was already configured"
    elif claude mcp add --scope user pressjet -- "$pressjet" mcp </dev/null >/dev/null 2>&1; then
      say "  mcp: added pressjet for every project"
    else
      say "  mcp: not added; run  claude mcp add --scope user pressjet -- $pressjet mcp"
    fi
    add_skills "$HOME/.claude/skills"
    agents="$agents Claude Code,"
  fi

  if has codex; then
    say "Codex"
    if codex mcp get pressjet </dev/null >/dev/null 2>&1; then
      say "  mcp: pressjet was already configured"
    elif codex mcp add pressjet -- "$pressjet" mcp </dev/null >/dev/null 2>&1; then
      say "  mcp: added pressjet"
    else
      say "  mcp: not added; run  codex mcp add pressjet -- $pressjet mcp"
    fi
    add_skills "$HOME/.codex/skills"
    agents="$agents Codex,"
  fi

  if [ -d "$HOME/.cursor" ]; then
    say "Cursor"
    config="$HOME/.cursor/mcp.json"
    if [ ! -s "$config" ]; then
      printf '{\n  "mcpServers": {\n    "pressjet": { "command": "%s", "args": ["mcp"] }\n  }\n}\n' "$pressjet" > "$config"
      say "  mcp: added pressjet to $config"
    elif grep -q '"pressjet"' "$config"; then
      say "  mcp: pressjet was already in $config"
    elif has python3 && python3 - "$config" "$pressjet" <<'PY'
import json, sys
path, command = sys.argv[1], sys.argv[2]
with open(path) as f:
    config = json.load(f)
config.setdefault("mcpServers", {})["pressjet"] = {"command": command, "args": ["mcp"]}
with open(path, "w") as f:
    json.dump(config, f, indent=2)
    f.write("\n")
PY
    then
      say "  mcp: added pressjet to $config"
    else
      say "  mcp: not added; add this server to $config:"
      say "    \"pressjet\": { \"command\": \"$pressjet\", \"args\": [\"mcp\"] }"
    fi
    add_skills "$HOME/.cursor/skills"
    agents="$agents Cursor,"
  fi
fi

# ---------------------------------------------------------------- Report
agents=${agents%,}
say ""
say "■ PressJet is ready"
say "  CLI      $installed"
if [ "${PRESSJET_NO_AGENTS:-0}" = 1 ]; then
  say "  Agents   skipped (PRESSJET_NO_AGENTS=1)"
elif [ -n "$agents" ]; then
  say "  Agents  $agents"
  say "  Next     restart your agent, then ask it for a PDF"
else
  say "  Agents   none found; https://pressjet.dev/docs/agents/ shows how to connect one"
fi
[ -z "$path_note" ] || say "  PATH     $path_note"
say "  Try      pressjet guide"
