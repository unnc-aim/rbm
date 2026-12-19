#!/usr/bin/env bash
# Build the .deb, .rpm, .apk and Arch Linux packages from a staged dist/ tree.
#
#   scripts/release-package.sh
#
# Requires release-stage.sh for every Linux architecture and nfpm on PATH.
set -euo pipefail

VERSION="${RBM_RELEASE_VERSION:-$(sed -n '/^\[package\]/,/^\[/p' Cargo.toml |
  sed -n 's/^version *= *"\(.*\)"/\1/p')}"
command -v nfpm >/dev/null 2>&1 || {
  echo "Error: nfpm is required (see https://nfpm.goreleaser.com)" >&2
  exit 1
}

mkdir -p dist/packages
# staged platform : Debian architecture name (also used by rpm, apk and pacman)
for pair in linux-x64:amd64 linux-arm64:arm64; do
  platform="${pair%%:*}"
  package_arch="${pair##*:}"
  if [[ ! -f "dist/$platform/rbm" ]]; then
    echo "Error: dist/$platform/rbm is missing; run scripts/release-stage.sh for it first" >&2
    exit 1
  fi
  for packager in deb rpm apk archlinux; do
    ARCH="$package_arch" RBM_BIN="dist/$platform/rbm" VERSION="$VERSION" \
      nfpm package --config packaging/nfpm.yaml \
        --packager "$packager" --target dist/packages
  done
done
