#!/usr/bin/env bash
# Bump the project version in Cargo.toml and Cargo.lock.
#
#   scripts/bump-version.sh <version>
#
# Prints the normalized version, the only line on stdout, and exits 1 when the
# version is invalid; what it changed goes to stderr.
set -euo pipefail

raw="${1:?usage: bump-version.sh <version>}"
version="${raw#[vV]}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "Invalid version: $raw. Expect a semantic version like 0.1.0" >&2
  exit 1
fi
printf '%s\n' "$version"

cd "$(dirname -- "$0")/.."
current="$(sed -n '/^\[package\]/,/^\[/p' Cargo.toml | sed -n 's/^version *= *"\(.*\)"/\1/p')"
if [[ "$current" == "$version" ]]; then
  echo "already at version $version" >&2
  exit 0
fi

sed -i "0,/^version = \"$current\"/s//version = \"$version\"/" Cargo.toml
# --locked builds refuse a lock file that still names the old version.
cargo update -p rbm
echo "updated Cargo.toml and Cargo.lock: $current -> $version" >&2
