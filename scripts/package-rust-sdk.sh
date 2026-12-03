#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 || ( $# == 3 && "$3" != --publish ) ]]; then
  echo 'Usage: scripts/package-rust-sdk.sh VERSION OUTPUT [--publish]' >&2
  exit 2
fi
version=$1
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$ ]]; then
  echo 'Provide a Cargo version such as 0.1.0-beta.8.' >&2
  exit 2
fi

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
commit=$(git -C "$root" rev-parse HEAD)
mkdir -p "$2"
output=$(cd "$2" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# Use the committed sources and keep the server and workspace private.
git -C "$root" archive "$commit" Cargo.toml Cargo.lock LICENSE.md README.md crates | tar -x -C "$stage"
cd "$stage"
previous=$(sed -n 's/^version = "\([0-9A-Za-z.-]*\)"$/\1/p' Cargo.toml)
test -n "$previous"
sed -i -e "s/^version = \"$previous\"$/version = \"$version\"/" \
  -e "/^pressjet-\(engine\|html\|pades\) = /s/version = \"$previous\"/version = \"$version\"/" Cargo.toml
# In dependency order: the engine depends on pressjet-pades.
crates=(pressjet-pades pressjet-engine pressjet-html pressjet)
package_args=()
for package in "${crates[@]}"; do
  package_args+=(-p "$package")
  sed -i 's/^publish\.workspace = true$/publish = ["crates-io"]/' "crates/$package/Cargo.toml"
done

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$stage/target}"
# Keep external dependencies locked when the official release version is supplied.
(
  unset CARGO_REGISTRY_TOKEN CARGO_REGISTRIES_CRATES_IO_TOKEN
  cargo update --workspace
  cargo package --locked "${package_args[@]}"
)
for package in "${crates[@]}"; do
  archive="$package-$version.crate"
  cp "$CARGO_TARGET_DIR/package/$archive" "$output/"
  if [[ -n ${PRESSJET_EXPECTED_CRATES:-} ]] && ! cmp -s "$output/$archive" "$PRESSJET_EXPECTED_CRATES/$archive"; then
    echo "The rebuilt $archive differs from the verified release archive." >&2
    exit 1
  fi
done
printf '%s\n' "$commit" > "$output/SOURCE_COMMIT"
(cd "$output" && sha256sum "${crates[@]/%/-$version.crate}" > SHA256SUMS)

if [[ ${3-} == --publish ]]; then
  registry_checksum() {
    local crate=$1 status
    # Every crate name here uses the same path prefix in the sparse index.
    status=$(curl --silent --show-error --location --retry 2 --max-time 15 --header 'Cache-Control: no-cache' \
      --output "$stage/crate-index" --write-out '%{http_code}' "https://index.crates.io/pr/es/$crate")
    case "$status" in
      404) return 0 ;;
      200) jq -rs --arg version "$version" '
        map(select(.vers == $version)) |
        if length == 0 then empty
        elif length == 1 and (.[0].yanked | not) then .[0].cksum
        else error("The registry version is yanked or ambiguous") end
      ' "$stage/crate-index" ;;
      *) echo "Cannot read the crates.io index for $crate (HTTP $status)." >&2; return 1 ;;
    esac
  }

  # Whether crates.io has any version of a crate. Trusted publishing (OIDC) is configured per
  # existing crate, so a crate's first version needs a token.
  registry_has_crate() {
    local status
    status=$(curl --silent --show-error --location --retry 2 --max-time 15 --header 'Cache-Control: no-cache' \
      --output /dev/null --write-out '%{http_code}' "https://index.crates.io/pr/es/$1")
    case "$status" in
      200) return 0 ;;
      404) return 1 ;;
      *) echo "Cannot read the crates.io index for $1 (HTTP $status)." >&2; exit 1 ;;
    esac
  }

  pending=()
  new=()
  new_names=()
  for package in "${crates[@]}"; do
    checksum=$(registry_checksum "$package")
    if [[ -z "$checksum" ]] && ! registry_has_crate "$package"; then
      new+=(-p "$package")
      new_names+=("$package")
    elif [[ -z "$checksum" ]]; then
      pending+=(-p "$package")
    elif [[ "$checksum" != "$(sha256sum "$output/$package-$version.crate" | cut -d ' ' -f 1)" ]]; then
      echo "crates.io already has a different archive for $package@$version." >&2
      exit 1
    else
      echo "$package@$version is already published with the expected checksum."
    fi
  done
  # Checked before anything is published, so a release never stops halfway for want of it.
  if (( ${#new[@]} )) && [[ -z "${CRATES_IO_BOOTSTRAP_TOKEN:-}" ]]; then
    echo "crates.io has no version yet of: ${new_names[*]}." >&2
    echo "Its first version needs CRATES_IO_BOOTSTRAP_TOKEN; see "Creating a release" in CONTRIBUTING.md." >&2
    exit 1
  fi
  if (( ${#new[@]} )); then
    # New crates go first: the others may depend on them, and new ones depend only on crates
    # already published. The token publishes these crates only, once.
    CARGO_REGISTRY_TOKEN="$CRATES_IO_BOOTSTRAP_TOKEN" \
      cargo publish --registry crates-io --locked --no-verify "${new[@]}"
  fi
  if (( ${#pending[@]} )); then
    # Cargo publishes in dependency order. The preceding package step verified the archives.
    cargo publish --registry crates-io --locked --no-verify "${pending[@]}"
    for package in "${crates[@]}"; do
      expected=$(sha256sum "$output/$package-$version.crate" | cut -d ' ' -f 1)
      for attempt in {1..12}; do
        checksum=$(registry_checksum "$package")
        if [[ "$checksum" == "$expected" ]]; then
          break
        fi
        if [[ -n "$checksum" || $attempt == 12 ]]; then
          echo "crates.io did not return the expected checksum for $package@$version." >&2
          exit 1
        fi
        sleep 5
      done
      echo "Verified $package@$version in the crates.io index."
    done
  fi
fi
