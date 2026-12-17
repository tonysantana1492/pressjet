#!/bin/sh
# Installs Ubuntu packages on a CI runner: scripts/install-apt.sh [apt-get options] package...
# GitHub's runners also list repositories PressJet does not use. When one of them is down,
# `apt-get update` fails although Ubuntu's own lists were refreshed, so only the install decides.
set -eu

if [ "$#" -eq 0 ]; then
  echo "usage: $0 [apt-get options] package..." >&2
  exit 2
fi

apt() {
  sudo apt-get -o Acquire::Retries=3 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 "$@"
}

for wait in 5 15 30 0; do
  apt update || echo "::warning::apt-get update failed; installing from the lists that did load" >&2
  if apt install -y "$@"; then
    exit 0
  fi
  sleep "$wait"
done

echo "::error::Could not install: $*" >&2
exit 1
