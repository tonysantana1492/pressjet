#!/bin/sh
# Runs the PKCS#11 provider test against a fresh SoftHSM2 token. Needs softhsm2 installed.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/tokens"
printf 'directories.tokendir = %s/tokens\nobjectstore.backend = file\n' "$work" > "$work/softhsm2.conf"
export SOFTHSM2_CONF="$work/softhsm2.conf"
softhsm2-util --init-token --free --label pressjet-test --so-pin 87654321 --pin 12345678 >/dev/null
module=$(find /usr/lib /usr/local/lib -name libsofthsm2.so 2>/dev/null | head -n 1)
[ -n "$module" ] || { echo "libsofthsm2.so not found" >&2; exit 1; }
cd "$root"
PRESSJET_PKCS11_MODULE="$module" PRESSJET_PKCS11_TOKEN=pressjet-test PRESSJET_PKCS11_PIN=12345678 \
  cargo test --locked -p pressjet-pades --features testkit,pkcs11 --test pkcs11 -- --nocapture
